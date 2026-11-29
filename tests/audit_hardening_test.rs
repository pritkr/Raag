//! Regression and hardening verification suite covering:
//! - Encrypted-at-rest `FileAuthStore` (`RAAGV1` envelope, legacy plaintext read, tamper rejection)
//!   and `EncryptedSecretFile` round-trip.
//! - `LoopbackProxy` HTTP 403 recovery invoking `MusicProvider::invalidate_stream_cache`.
//! - `PlaybackController` serialized `play_tracks` + `AudioBackend::set_active_generation` sync.
//! - Safe Android DSP handle registry (`create_dsp_handle` / `get_dsp_handle` / `destroy_dsp_handle`)
//!   with idempotent double-destroy and zero raw-pointer UAF.
//! - `SettingsV1` / `SettingsSlice` round-trip persistence of appearance, startup screen, and lyrics
//!   fields + `SleepTimerController::sync_from_authoritative`.
//! - `EventBus` capacity floor and `LocalMediaStore::add_root` rejection of raw `content://` URIs.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use
)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use async_trait::async_trait;
use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::header::{ACCEPT_RANGES, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, RANGE};
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use resonance::platform::android::{create_dsp_handle, destroy_dsp_handle, get_dsp_handle};
use resonance::store::playback_slice::PlaybackSlice;
use resonance::store::settings_slice::{AppearancePreset, SettingsSlice};
use resonance::store::ui_slice::{SleepTimerController, SleepTimerMode};
use resonance_contract::{
    AppEvent, AudioBackend, AudioCodec, AuthSession, AuthStore, CoreResult, EventBus, HomeSection,
    LyricsDocument, LyricsProvider, MediaCommand, MusicProvider, NowPlayingMetadata, Playlist,
    SearchResults, SleepTimerState, SponsorBlockProvider, SponsorSegment, StreamInfo, Track,
};
use resonance_core::cache::{CHUNK_SIZE, ChunkCache, SqliteCacheStore};
use resonance_core::fixture::fixture_tracks;
use resonance_core::innertube::auth::{EncryptedSecretFile, FileAuthStore};
use resonance_core::local_media::LocalMediaStore;
use resonance_core::playback::PlaybackController;
use resonance_core::proxy::LoopbackProxy;
use tempfile::tempdir;
use tokio::net::TcpListener;
use tokio::sync::{Mutex, oneshot};

#[test]
fn file_auth_store_encrypts_at_rest_and_rejects_tampering() {
    let dir = tempdir().unwrap();
    let store = FileAuthStore::new(dir.path());
    let session = AuthSession {
        cookie_header: "SAPISID=super_secret_cookie_value_12345; SID=abc".to_owned(),
        auth_user: 0,
        page_id: Some("1029384756".to_owned()),
        visitor_data: Some("CgtURVNU".to_owned()),
        account_name: Some("Test Listener".to_owned()),
        is_premium: true,
    };

    store.save_session(&session).unwrap();

    let raw_bytes = std::fs::read(dir.path().join("keystore_session.json")).unwrap();
    assert!(
        raw_bytes.starts_with(b"RAAGV1\x00\x01"),
        "stored session must use RAAGV1 encrypted envelope"
    );
    let raw_lossy = String::from_utf8_lossy(&raw_bytes);
    assert!(
        !raw_lossy.contains("super_secret_cookie_value_12345"),
        "ciphertext must not leak plaintext SAPISID cookie"
    );

    let loaded = store.load_session().unwrap().expect("session loads");
    assert_eq!(loaded, session);

    // Flip a byte in the ciphertext/tag region and ensure MAC verification rejects it.
    let mut tampered = raw_bytes.clone();
    let mid = tampered.len() / 2;
    tampered[mid] ^= 0xFF;
    std::fs::write(dir.path().join("keystore_session.json"), &tampered).unwrap();
    assert!(
        store.load_session().is_err(),
        "tampered encrypted session must fail integrity check"
    );

    // Legacy plaintext migration path remains readable.
    let legacy_json = serde_json::to_vec(&session).unwrap();
    std::fs::write(dir.path().join("keystore_session.json"), &legacy_json).unwrap();
    let migrated = store.load_session().unwrap().expect("legacy JSON readable");
    assert_eq!(migrated, session);

    store.clear_session().unwrap();
    assert!(store.load_session().unwrap().is_none());
}

#[test]
fn encrypted_secret_file_round_trips_and_detects_tampering() {
    let dir = tempdir().unwrap();
    let file = EncryptedSecretFile::new(dir.path(), "tv_oauth.vault", ".tv_oauth.key");
    assert!(file.load_bytes().unwrap().is_none());

    let secret =
        br#"{"refresh_token":"1//very_secret_refresh_token","access_token":"ya29.secret"}"#;
    file.save_bytes(secret).unwrap();

    let on_disk = std::fs::read(dir.path().join("tv_oauth.vault")).unwrap();
    assert!(on_disk.starts_with(b"RAAGV1\x00\x01"));
    assert!(!String::from_utf8_lossy(&on_disk).contains("very_secret_refresh_token"));

    let restored = file.load_bytes().unwrap().expect("secret loads");
    assert_eq!(restored, secret);

    let mut bad = on_disk;
    let last = bad.len() - 1;
    bad[last] ^= 0x01;
    std::fs::write(dir.path().join("tv_oauth.vault"), &bad).unwrap();
    assert!(file.load_bytes().is_err());

    file.clear().unwrap();
    assert!(file.load_bytes().unwrap().is_none());
}

#[test]
fn android_dsp_handle_registry_is_idempotent_and_safe() {
    let id = create_dsp_handle(48_000, 2);
    assert!(id > 0);
    let handle = get_dsp_handle(id).expect("handle exists");

    let mut out = vec![0u8; 64];
    let input = vec![0u8; 64];
    let _ = handle.process_pcm_bytes(&input, &mut out, false);

    assert!(destroy_dsp_handle(id));
    assert!(
        !destroy_dsp_handle(id),
        "second destroy must be an idempotent no-op"
    );
    assert!(
        get_dsp_handle(id).is_none(),
        "stale handle lookup must return None"
    );
    assert!(get_dsp_handle(0).is_none());
    assert!(get_dsp_handle(-42).is_none());
    assert!(!destroy_dsp_handle(0));
}

#[test]
fn settings_slice_round_trips_all_persisted_preferences() {
    let mut slice = SettingsSlice::new(false);
    let playback = PlaybackSlice::new(false, Vec::new(), |id| format!("http://127.0.0.1/{id}"));
    slice.appearance_preset = AppearancePreset::AppleMusic;
    slice.startup_screen = "library".to_owned();
    slice.lyrics_romanization = true;
    slice.lyrics_translation = true;
    slice.lyrics_target_lang = "ja".to_owned();
    slice.lyrics_style = "Synced".to_owned();
    slice.lyrics_text_size_pct = 120;
    slice.lyrics_line_weight = "Bold".to_owned();
    slice.lyrics_blur_inactive = false;

    let persisted = slice.to_persisted_settings(&playback);
    let json = serde_json::to_string(&persisted).unwrap();
    let decoded: resonance_contract::SettingsV1 = serde_json::from_str(&json).unwrap();

    let mut restored = SettingsSlice::new(false);
    let mut restored_playback =
        PlaybackSlice::new(false, Vec::new(), |id| format!("http://127.0.0.1/{id}"));
    restored.apply_persisted_settings(&decoded, &mut restored_playback);

    assert_eq!(restored.appearance_preset, AppearancePreset::AppleMusic);
    assert_eq!(restored.startup_screen, "library");
    assert!(restored.lyrics_romanization);
    assert!(restored.lyrics_translation);
    assert_eq!(restored.lyrics_target_lang, "ja");
    assert_eq!(restored.lyrics_style, "Synced");
    assert_eq!(restored.lyrics_text_size_pct, 120);
    assert_eq!(restored.lyrics_line_weight, "Bold");
    assert!(!restored.lyrics_blur_inactive);
}

#[test]
fn sleep_timer_sync_from_authoritative_preserves_display_and_clears() {
    let mut timer = SleepTimerController::default();
    timer.sync_from_authoritative(
        SleepTimerState::Countdown {
            remaining_secs: 900,
        },
        10_000,
    );
    assert_eq!(timer.badge_label(10_000).as_deref(), Some("15:00"));
    assert!(matches!(timer.mode, SleepTimerMode::Countdown { .. }));

    timer.sync_from_authoritative(SleepTimerState::EndOfTrack, 11_000);
    assert_eq!(timer.badge_label(11_000).as_deref(), Some("End of track"));

    timer.sync_from_authoritative(SleepTimerState::Off, 12_000);
    assert_eq!(timer.badge_label(12_000), None);
    assert_eq!(timer.mode, SleepTimerMode::Off);
}

#[test]
fn event_bus_enforces_capacity_floor_and_local_media_rejects_raw_content_uri() {
    let bus = EventBus::new(16);
    let mut rx = bus.subscribe();
    for i in 0..200 {
        bus.publish(AppEvent::Toast {
            message: format!("msg-{i}"),
            is_error: false,
        });
    }
    let mut received = 0usize;
    while rx.try_recv().is_ok() {
        received += 1;
    }
    assert_eq!(received, 200, "EventBus floor (>=256) must not drop burst");

    let dir = tempdir().unwrap();
    let store = LocalMediaStore::open(&dir.path().join("local_media.sqlite")).unwrap();
    let err = store
        .add_root(
            Path::new("content://com.android.externalstorage.documents/tree/primary%3AMusic"),
            1_700_000_000,
        )
        .unwrap_err();
    assert!(
        err.to_string().contains("content://"),
        "expected explicit content:// error, got: {err}"
    );
}

struct InvalidationTrackingProvider {
    url_v1: String,
    url_v2: String,
    total_bytes: u64,
    invalidated_count: Arc<AtomicUsize>,
    resolve_count: Arc<AtomicUsize>,
}

#[async_trait]
impl MusicProvider for InvalidationTrackingProvider {
    async fn home(&self) -> CoreResult<Vec<HomeSection>> {
        Ok(vec![])
    }
    async fn search(&self, query: &str) -> CoreResult<SearchResults> {
        Ok(SearchResults {
            query: query.to_owned(),
            tracks: Vec::new(),
            albums: Vec::new(),
            continuation: None,
        })
    }
    async fn liked_songs(&self) -> CoreResult<Vec<Track>> {
        Ok(vec![])
    }
    async fn browse_collection(&self, playlist_id: &str) -> CoreResult<Playlist> {
        Ok(Playlist {
            id: playlist_id.to_owned(),
            title: "Empty".to_owned(),
            subtitle: None,
            artwork_url: None,
            tracks: Vec::new(),
        })
    }
    async fn autoplay_next(&self, _video_id: &str) -> CoreResult<Vec<Track>> {
        Ok(vec![])
    }
    async fn resolve_stream(&self, video_id: &str) -> CoreResult<StreamInfo> {
        let idx = self.resolve_count.fetch_add(1, Ordering::SeqCst);
        let url = if self.invalidated_count.load(Ordering::SeqCst) > 0 || idx > 0 {
            self.url_v2.clone()
        } else {
            self.url_v1.clone()
        };
        Ok(StreamInfo {
            video_id: video_id.to_owned(),
            url,
            mime_type: "audio/webm".to_owned(),
            itag: 251,
            codec: AudioCodec::Opus,
            bitrate_kbps: 160,
            content_length: self.total_bytes,
            duration_ms: 180_000,
            loudness_db: None,
            expires_at_unix_secs: u64::MAX,
            resolved_by_client: "TEST".to_owned(),
        })
    }
    fn invalidate_stream_cache(&self, _video_id: &str) {
        self.invalidated_count.fetch_add(1, Ordering::SeqCst);
    }
    async fn ytm_lyrics(&self, _video_id: &str) -> CoreResult<Option<LyricsDocument>> {
        Ok(None)
    }
}

#[tokio::test]
async fn proxy_403_recovery_invalidates_provider_stream_cache() {
    let payload: Arc<Vec<u8>> = Arc::new(
        (0..(CHUNK_SIZE as usize + 8192))
            .map(|i| (i % 251) as u8)
            .collect(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, mut rx) = oneshot::channel();
    let data = payload.clone();

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut rx => break,
                Ok((stream, _)) = listener.accept() => {
                    let io = TokioIo::new(stream);
                    let data = data.clone();
                    tokio::spawn(async move {
                        let svc = service_fn(move |req: Request<Incoming>| {
                            let data = data.clone();
                            async move {
                                if req.uri().path() == "/expired" {
                                    return Ok::<_, hyper::Error>(
                                        Response::builder()
                                            .status(StatusCode::FORBIDDEN)
                                            .body(Full::new(Bytes::from_static(b"expired")))
                                            .unwrap(),
                                    );
                                }
                                let total = data.len() as u64;
                                let range = req
                                    .headers()
                                    .get(RANGE)
                                    .and_then(|v| v.to_str().ok())
                                    .and_then(|h| h.strip_prefix("bytes="))
                                    .and_then(|r| r.split_once('-'))
                                    .and_then(|(s, e)| {
                                        let start: u64 = s.parse().ok()?;
                                        let end: u64 = if e.is_empty() {
                                            total - 1
                                        } else {
                                            e.parse::<u64>().ok()?.min(total - 1)
                                        };
                                        Some((start, end))
                                    });
                                if let Some((s, e)) = range {
                                    let slice = data[s as usize..=e as usize].to_vec();
                                    Ok(Response::builder()
                                        .status(StatusCode::PARTIAL_CONTENT)
                                        .header(CONTENT_TYPE, "audio/webm")
                                        .header(ACCEPT_RANGES, "bytes")
                                        .header(CONTENT_LENGTH, slice.len().to_string())
                                        .header(CONTENT_RANGE, format!("bytes {s}-{e}/{total}"))
                                        .body(Full::new(Bytes::from(slice)))
                                        .unwrap())
                                } else {
                                    Ok(Response::builder()
                                        .status(StatusCode::OK)
                                        .header(CONTENT_TYPE, "audio/webm")
                                        .header(ACCEPT_RANGES, "bytes")
                                        .header(CONTENT_LENGTH, total.to_string())
                                        .body(Full::new(Bytes::from(data.as_ref().clone())))
                                        .unwrap())
                                }
                            }
                        });
                        let _ = hyper::server::conn::http1::Builder::new()
                            .serve_connection(io, svc)
                            .await;
                    });
                }
            }
        }
    });

    let dir = tempdir().unwrap();
    let db = Arc::new(SqliteCacheStore::open(&dir.path().join("proxy.db")).unwrap());
    let chunks =
        Arc::new(ChunkCache::new(&dir.path().join("chunks"), db, 64 * 1024 * 1024).unwrap());
    let invalidated = Arc::new(AtomicUsize::new(0));
    let resolves = Arc::new(AtomicUsize::new(0));
    let provider: Arc<dyn MusicProvider> = Arc::new(InvalidationTrackingProvider {
        url_v1: format!("http://{addr}/expired"),
        url_v2: format!("http://{addr}/fresh"),
        total_bytes: payload.len() as u64,
        invalidated_count: invalidated.clone(),
        resolve_count: resolves.clone(),
    });

    let proxy = LoopbackProxy::start(provider, chunks).await.unwrap();
    let resp = reqwest::Client::new()
        .get(proxy.stream_url("vid_403_test", 251))
        .header(RANGE, "bytes=0-1023")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    let body = resp.bytes().await.unwrap();
    assert_eq!(body.as_ref(), &payload[0..1024]);
    assert!(
        invalidated.load(Ordering::SeqCst) >= 1,
        "proxy must invalidate provider stream cache on HTTP 403"
    );

    let _ = tx.send(());
}

struct GenerationCheckingAudio {
    active_generation: AtomicU64,
    loads: Mutex<Vec<(u64, String)>>,
    playing: AtomicBool,
}

impl GenerationCheckingAudio {
    fn new() -> Self {
        Self {
            active_generation: AtomicU64::new(0),
            loads: Mutex::new(Vec::new()),
            playing: AtomicBool::new(false),
        }
    }
}

#[async_trait]
impl AudioBackend for GenerationCheckingAudio {
    fn set_active_generation(&self, generation: u64) {
        self.active_generation.store(generation, Ordering::SeqCst);
    }

    async fn load_and_play(&self, url: &str, _meta: NowPlayingMetadata) -> CoreResult<()> {
        let generation = self.active_generation.load(Ordering::SeqCst);
        self.loads.lock().await.push((generation, url.to_owned()));
        self.playing.store(true, Ordering::SeqCst);
        Ok(())
    }

    async fn play(&self) -> CoreResult<()> {
        self.playing.store(true, Ordering::SeqCst);
        Ok(())
    }
    async fn pause(&self) -> CoreResult<()> {
        self.playing.store(false, Ordering::SeqCst);
        Ok(())
    }
    async fn stop(&self) -> CoreResult<()> {
        self.playing.store(false, Ordering::SeqCst);
        Ok(())
    }
    async fn seek_ms(&self, _position_ms: u64) -> CoreResult<()> {
        Ok(())
    }
    async fn set_volume(&self, _volume: f32) -> CoreResult<()> {
        Ok(())
    }
    async fn position_ms(&self) -> u64 {
        0
    }
    async fn update_now_playing(
        &self,
        _meta: NowPlayingMetadata,
        _is_playing: bool,
        _position_ms: u64,
    ) {
    }
    fn take_command_receiver(&self) -> Option<tokio::sync::mpsc::UnboundedReceiver<MediaCommand>> {
        None
    }
}

struct NullSponsorBlock;
#[async_trait]
impl SponsorBlockProvider for NullSponsorBlock {
    async fn fetch_segments(&self, _video_id: &str) -> CoreResult<Vec<SponsorSegment>> {
        Ok(vec![])
    }
}

struct NullLyrics;
#[async_trait]
impl LyricsProvider for NullLyrics {
    async fn fetch_lyrics(&self, _track: &Track) -> CoreResult<Option<LyricsDocument>> {
        Ok(None)
    }
}

#[tokio::test]
async fn playback_controller_synchronizes_generation_monotonicity_with_audio_backend() {
    let dir = tempdir().unwrap();
    let cache = Arc::new(SqliteCacheStore::open(&dir.path().join("cache.sqlite")).unwrap());
    let chunks = Arc::new(
        ChunkCache::new(&dir.path().join("chunks"), cache.clone(), 16 * 1024 * 1024).unwrap(),
    );
    let provider: Arc<dyn MusicProvider> = Arc::new(InvalidationTrackingProvider {
        url_v1: "http://127.0.0.1:1/v1".to_owned(),
        url_v2: "http://127.0.0.1:1/v2".to_owned(),
        total_bytes: 1024,
        invalidated_count: Arc::new(AtomicUsize::new(0)),
        resolve_count: Arc::new(AtomicUsize::new(0)),
    });
    let proxy = LoopbackProxy::start(provider.clone(), chunks)
        .await
        .unwrap();
    let audio = Arc::new(GenerationCheckingAudio::new());
    let events = EventBus::new(256);

    let controller = Arc::new(PlaybackController::new(
        provider,
        audio.clone(),
        cache,
        Arc::new(proxy),
        Arc::new(NullLyrics),
        Arc::new(NullSponsorBlock),
        events,
    ));

    let tracks = fixture_tracks();
    let c1 = controller.clone();
    let c2 = controller.clone();
    let t1 = tracks.clone();
    let t2 = tracks.clone();

    let (r1, r2) = tokio::join!(c1.play_tracks(t1, 0), c2.play_tracks(t2, 1));
    assert!(r1.is_ok());
    assert!(r2.is_ok());

    let loads = audio.loads.lock().await;
    assert!(!loads.is_empty());
    // Every load call passed to AudioBackend must have a strictly monotonic generation
    // matching active_generation at the time of load.
    for pair in loads.windows(2) {
        assert!(
            pair[1].0 > pair[0].0,
            "AudioBackend loads must receive strictly increasing generations: {:?}",
            *loads
        );
    }
    assert_eq!(
        audio.active_generation.load(Ordering::SeqCst),
        loads.last().unwrap().0
    );
}
