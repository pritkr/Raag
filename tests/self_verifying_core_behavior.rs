//! Self-verifying deterministic core behavior test suite (zero live network calls).
//!
//! Locks down observable behavior across:
//! 1. Playback transitions (`PlayerState`, `PlaybackFsm`, `PlaybackController`, telemetry,
//!    generation fencing, pause-during-load, audio focus, sleep timer, end-of-track watchdog)
//! 2. Queue state (`QueueManager`, `ShuffleDeck`, repeat modes, radio diversification,
//!    cold-restart persistence)
//! 3. Offline cache (`ChunkCache` SHA-256 self-heal & LRU, `ArtworkCache` L1/L2, SQLite SWR,
//!    `OfflineVault` isolation/ref-count cleanup/integrity audit, `LoopbackProxy` offline replay)
//! 4. Network & auth failure recovery (HTTP 401 revocation + epoch fencing, cookie rotation,
//!    client auth isolation, HTTP 429, `MutationWorker` 5xx retry & 401 drain,
//!    `HybridMusicProvider` circuit breaker + SWR stale fallback + playback failover,
//!    `LoopbackProxy` mid-stream 403 re-resolution, PO-token failover/degraded state,
//!    TV OAuth single-flight refresh & secret redaction)
//! 5. Self-verifying Cargo/Clippy workspace lint & offline-test-default invariants.

use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::{
    ACCEPT_RANGES, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, RANGE, RETRY_AFTER, SET_COOKIE,
};
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use resonance_contract::{
    AppEvent, ArtistRef, AudioBackend, AudioCodec, AudioTelemetry, AuthError, AuthSession,
    AuthStore, CacheStore, CoreError, CoreResult, DownloadRecord, DownloadStatus, EventBus,
    HomeItem, HomeSection, LikeAction, LyricsDocument, LyricsProvider, MediaCommand, MusicProvider,
    MutationCommand, NowPlayingMetadata, OfflineStore, PlaybackError, PlayerState, Playlist,
    PoTokenHealthStatus, PoTokenProvider, PoTokenRequest, PoTokenScope, ProviderError, QueueState,
    RepeatMode, SearchResults, ShuffleDeck, SleepTimerState, SponsorBlockProvider, SponsorSegment,
    StreamInfo, Track, WatchtimeReport,
};
use resonance_core::auth_flows::{
    TvOAuthClient, TvOAuthConfig, TvOAuthTokenManager, TvOAuthTokens, redact_oauth_secrets,
};
use resonance_core::cache::{ArtworkCache, CHUNK_SIZE, ChunkCache, SqliteCacheStore};
use resonance_core::innertube::auth::{apply_cookie_rotation, build_auth_headers, redact_secrets};
use resonance_core::innertube::clients::{AuthMode, ClientConfig, ClientKind};
use resonance_core::innertube::provider_adapter::{BrowseDelegate, PlaybackResolver};
use resonance_core::innertube::{FileAuthStore, InnerTubeClient, MutationWorker};
use resonance_core::offline::{DownloadManager, OfflineVault, PinnedCollectionKind};
use resonance_core::playback::fsm::{PlaybackFsm, SleepTimerTickEffect};
use resonance_core::playback::{PlaybackController, QueueManager};
use resonance_core::potoken::{
    ChainedPoTokenProvider, NoopPoTokenProvider, QuickJsVmAttestationBridge,
};
use resonance_core::providers::HybridMusicProvider;
use resonance_core::proxy::LoopbackProxy;
use resonance_core::solver::QuickJsSolver;
use resonance_core::unix_secs;
use serde_json::json;
use sha2::{Digest, Sha256};
use tempfile::tempdir;
use tokio::net::TcpListener;
use tokio::sync::{Mutex, Notify, oneshot};

// ============================================================================
// Deterministic Test Doubles (Zero External Network)
// ============================================================================

fn mk_track(id: &str, title: &str, artist: &str, duration_ms: u64) -> Track {
    Track {
        id: id.to_owned(),
        title: title.to_owned(),
        artists: vec![ArtistRef {
            id: None,
            name: artist.to_owned(),
        }],
        album: None,
        duration_ms,
        artwork_url: None,
        is_explicit: false,
        is_liked: false,
        is_video: false,
    }
}

fn mk_stream(video_id: &str, url: &str, content_length: u64, client: &str) -> StreamInfo {
    StreamInfo {
        video_id: video_id.to_owned(),
        url: url.to_owned(),
        itag: 251,
        mime_type: "audio/webm".to_owned(),
        codec: AudioCodec::Opus,
        bitrate_kbps: 160,
        content_length,
        duration_ms: 180_000,
        loudness_db: None,
        resolved_by_client: client.to_owned(),
        expires_at_unix_secs: u64::MAX,
    }
}

struct NoopLyrics;
#[async_trait]
impl LyricsProvider for NoopLyrics {
    async fn fetch_lyrics(&self, _track: &Track) -> CoreResult<Option<LyricsDocument>> {
        Ok(None)
    }
}

struct NoopSponsorBlock;
#[async_trait]
impl SponsorBlockProvider for NoopSponsorBlock {
    async fn fetch_segments(&self, _video_id: &str) -> CoreResult<Vec<SponsorSegment>> {
        Ok(Vec::new())
    }
}

struct DeterministicAudio {
    playing: Mutex<bool>,
    position_ms: Mutex<u64>,
    volume: Mutex<f32>,
    loaded_urls: Mutex<Vec<String>>,
    stop_count: AtomicUsize,
    fail_next_load: AtomicBool,
    fail_loads_remaining: AtomicUsize,
}

impl DeterministicAudio {
    fn new() -> Self {
        Self {
            playing: Mutex::new(false),
            position_ms: Mutex::new(0),
            volume: Mutex::new(1.0),
            loaded_urls: Mutex::new(Vec::new()),
            stop_count: AtomicUsize::new(0),
            fail_next_load: AtomicBool::new(false),
            fail_loads_remaining: AtomicUsize::new(0),
        }
    }
}

#[async_trait]
impl AudioBackend for DeterministicAudio {
    async fn load_and_play(&self, url: &str, _meta: NowPlayingMetadata) -> CoreResult<()> {
        let fail_once = self.fail_next_load.swap(false, Ordering::SeqCst);
        let fail_forced = self
            .fail_loads_remaining
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok();
        if fail_once || fail_forced {
            return Err(CoreError::Playback(PlaybackError::Decode(
                "injected decode failure".to_owned(),
            )));
        }
        self.loaded_urls.lock().await.push(url.to_owned());
        *self.playing.lock().await = true;
        Ok(())
    }
    async fn play(&self) -> CoreResult<()> {
        *self.playing.lock().await = true;
        Ok(())
    }
    async fn pause(&self) -> CoreResult<()> {
        *self.playing.lock().await = false;
        Ok(())
    }
    async fn seek_ms(&self, position_ms: u64) -> CoreResult<()> {
        *self.position_ms.lock().await = position_ms;
        Ok(())
    }
    async fn set_volume(&self, volume: f32) -> CoreResult<()> {
        *self.volume.lock().await = volume;
        Ok(())
    }
    async fn stop(&self) -> CoreResult<()> {
        *self.playing.lock().await = false;
        self.stop_count.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    async fn position_ms(&self) -> u64 {
        *self.position_ms.lock().await
    }
    async fn update_now_playing(&self, _meta: NowPlayingMetadata, _playing: bool, _pos: u64) {}
    fn take_command_receiver(&self) -> Option<tokio::sync::mpsc::UnboundedReceiver<MediaCommand>> {
        None
    }
}

struct ControlledProvider {
    resolve_calls: AtomicUsize,
    fail_mode: Mutex<Option<CoreError>>,
    gate_started: Option<Arc<Notify>>,
    gate_release: Option<Arc<Notify>>,
    radio_tracks: Mutex<Vec<Track>>,
    stream_url: String,
    content_length: u64,
}

impl ControlledProvider {
    fn ok(stream_url: &str, content_length: u64) -> Self {
        Self {
            resolve_calls: AtomicUsize::new(0),
            fail_mode: Mutex::new(None),
            gate_started: None,
            gate_release: None,
            radio_tracks: Mutex::new(Vec::new()),
            stream_url: stream_url.to_owned(),
            content_length,
        }
    }

    fn gated(
        stream_url: &str,
        content_length: u64,
        gate_started: Arc<Notify>,
        gate_release: Arc<Notify>,
    ) -> Self {
        Self {
            resolve_calls: AtomicUsize::new(0),
            fail_mode: Mutex::new(None),
            gate_started: Some(gate_started),
            gate_release: Some(gate_release),
            radio_tracks: Mutex::new(Vec::new()),
            stream_url: stream_url.to_owned(),
            content_length,
        }
    }
}

#[async_trait]
impl MusicProvider for ControlledProvider {
    async fn search(&self, query: &str) -> CoreResult<SearchResults> {
        Ok(SearchResults {
            query: query.to_owned(),
            tracks: Vec::new(),
            albums: Vec::new(),
            continuation: None,
        })
    }
    async fn home(&self) -> CoreResult<Vec<HomeSection>> {
        Ok(Vec::new())
    }
    async fn liked_songs(&self) -> CoreResult<Vec<Track>> {
        Ok(Vec::new())
    }
    async fn browse_collection(&self, playlist_id: &str) -> CoreResult<Playlist> {
        Ok(Playlist {
            id: playlist_id.to_owned(),
            title: "Mock".to_owned(),
            subtitle: None,
            artwork_url: None,
            tracks: Vec::new(),
        })
    }
    async fn autoplay_next(&self, _video_id: &str) -> CoreResult<Vec<Track>> {
        Ok(self.radio_tracks.lock().await.clone())
    }
    async fn resolve_stream(&self, video_id: &str) -> CoreResult<StreamInfo> {
        self.resolve_calls.fetch_add(1, Ordering::SeqCst);
        if let (Some(started), Some(release)) = (&self.gate_started, &self.gate_release) {
            started.notify_one();
            release.notified().await;
        }
        if let Some(err) = self.fail_mode.lock().await.clone() {
            return Err(err);
        }
        Ok(mk_stream(
            video_id,
            &self.stream_url,
            self.content_length,
            "MOCK_CLIENT",
        ))
    }
    async fn ytm_lyrics(&self, _video_id: &str) -> CoreResult<Option<LyricsDocument>> {
        Ok(None)
    }
}

struct ScriptedBrowseDelegate {
    calls: AtomicUsize,
    home_outcomes: Mutex<VecDeque<CoreResult<Vec<HomeSection>>>>,
    search_outcomes: Mutex<VecDeque<CoreResult<SearchResults>>>,
}

impl ScriptedBrowseDelegate {
    fn new(
        home_outcomes: Vec<CoreResult<Vec<HomeSection>>>,
        search_outcomes: Vec<CoreResult<SearchResults>>,
    ) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            home_outcomes: Mutex::new(home_outcomes.into()),
            search_outcomes: Mutex::new(search_outcomes.into()),
        }
    }
}

#[async_trait]
impl BrowseDelegate for ScriptedBrowseDelegate {
    async fn search(&self, query: &str) -> CoreResult<SearchResults> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.search_outcomes
            .lock()
            .await
            .pop_front()
            .unwrap_or_else(|| {
                Ok(SearchResults {
                    query: query.to_owned(),
                    tracks: vec![mk_track("fallback_t", "Fallback Song", "Fallback", 120_000)],
                    albums: Vec::new(),
                    continuation: None,
                })
            })
    }
    async fn home(&self) -> CoreResult<Vec<HomeSection>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.home_outcomes
            .lock()
            .await
            .pop_front()
            .unwrap_or_else(|| {
                Ok(vec![HomeSection {
                    id: "sec_default".to_owned(),
                    title: "Default Shelf".to_owned(),
                    items: vec![HomeItem::Track(mk_track(
                        "def_1",
                        "Default Track",
                        "Default Artist",
                        150_000,
                    ))],
                }])
            })
    }
    async fn browse_collection(&self, browse_id: &str) -> CoreResult<Playlist> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(Playlist {
            id: browse_id.to_owned(),
            title: "Collection".to_owned(),
            subtitle: None,
            artwork_url: None,
            tracks: Vec::new(),
        })
    }
    async fn liked_songs(&self) -> CoreResult<Vec<Track>> {
        Ok(Vec::new())
    }
    async fn autoplay_next(&self, _video_id: &str) -> CoreResult<Vec<Track>> {
        Ok(Vec::new())
    }
    async fn ytm_lyrics(&self, _video_id: &str) -> CoreResult<Option<LyricsDocument>> {
        Ok(None)
    }
}

struct ScriptedPlaybackResolver {
    calls: AtomicUsize,
    outcome: Mutex<CoreResult<StreamInfo>>,
}

#[async_trait]
impl PlaybackResolver for ScriptedPlaybackResolver {
    async fn resolve_stream(&self, _video_id: &str) -> CoreResult<StreamInfo> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.outcome.lock().await.clone()
    }
}

// ============================================================================
// 1. PLAYBACK TRANSITIONS
// ============================================================================

#[test]
fn playback_state_machine_enforces_exact_valid_and_invalid_transitions() {
    use PlayerState::*;

    // Legal happy path + recovery + error reset
    let mut s = Idle;
    assert!(s.transition(Loading).is_ok());
    assert!(s.transition(Buffering).is_ok());
    assert!(s.transition(Playing).is_ok());
    assert!(s.is_playing());
    assert!(s.transition(Paused).is_ok());
    assert!(!s.is_playing());
    assert!(s.transition(Recovering).is_ok());
    assert!(s.is_busy());
    assert!(s.transition(Playing).is_ok());
    assert!(s.transition(Error("boom".into())).is_ok());
    assert!(s.transition(Idle).is_ok());

    // Illegal jumps from Idle must return InvalidTransition and preserve state
    for forbidden in [Buffering, Playing, Paused, Recovering] {
        let mut st = Idle;
        let err = st.transition(forbidden.clone()).unwrap_err();
        assert!(
            matches!(err, CoreError::InvalidTransition { .. }),
            "expected InvalidTransition from Idle -> {forbidden:?}, got {err:?}"
        );
        assert_eq!(st, Idle, "failed transition must not mutate PlayerState");
    }

    // Illegal jumps from Error must be rejected; only Idle / Loading / Error allowed
    for forbidden in [Buffering, Playing, Paused, Recovering] {
        let mut st = Error("network down".into());
        let err = st.transition(forbidden.clone()).unwrap_err();
        assert!(matches!(err, CoreError::InvalidTransition { .. }));
        assert_eq!(st, Error("network down".into()));
    }
    let mut err_state = Error("network down".into());
    assert!(err_state.transition(Loading).is_ok());
    assert_eq!(err_state, Loading);
}

#[tokio::test]
async fn playback_controller_lifecycle_events_generation_fencing_and_error_recovery() {
    let dir = tempdir().unwrap();
    let cache = Arc::new(SqliteCacheStore::open(dir.path()).unwrap());
    let chunks = Arc::new(ChunkCache::new(dir.path(), cache.clone(), 4 * 1024 * 1024).unwrap());
    let provider = Arc::new(ControlledProvider::ok("http://127.0.0.1:9/unused", 512_000));
    let audio = Arc::new(DeterministicAudio::new());
    let proxy = Arc::new(
        LoopbackProxy::start(provider.clone(), chunks)
            .await
            .unwrap(),
    );
    let bus = EventBus::new(64);
    let mut rx = bus.subscribe();

    let ctrl = PlaybackController::new(
        provider.clone(),
        audio.clone(),
        cache.clone(),
        proxy,
        Arc::new(NoopLyrics),
        Arc::new(NoopSponsorBlock),
        bus,
    );

    // Empty queue play must fail cleanly with EmptyQueue
    let empty_err = ctrl.play_tracks(Vec::new(), 0).await.unwrap_err();
    assert!(matches!(
        empty_err,
        CoreError::Playback(PlaybackError::EmptyQueue)
    ));
    assert_eq!(ctrl.snapshot().await.state, PlayerState::Idle);

    // Play 2 tracks -> observes Loading -> Buffering -> Playing transitions
    let t1 = mk_track("trk_1", "First Track", "Alpha", 180_000);
    let t2 = mk_track("trk_2", "Second Track", "Beta", 200_000);
    ctrl.play_tracks(vec![t1.clone(), t2.clone()], 0)
        .await
        .unwrap();

    let mut observed_states = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        if let AppEvent::PlayerUpdated(snap) = ev {
            observed_states.push(snap.state);
        }
    }
    assert!(observed_states.contains(&PlayerState::Loading));
    assert!(observed_states.contains(&PlayerState::Buffering));
    assert_eq!(observed_states.last(), Some(&PlayerState::Playing));

    let gen1 = ctrl.current_generation();
    assert!(gen1 >= 1);
    assert_eq!(
        ctrl.snapshot()
            .await
            .current_track
            .as_ref()
            .map(|t| t.id.as_str()),
        Some("trk_1")
    );
    assert!(ctrl.codec_badge().await.is_some());

    // Seek clamps above track duration and persists resume position
    ctrl.seek_ms(999_999).await.unwrap();
    assert_eq!(ctrl.snapshot().await.position_ms, 180_000);
    assert_eq!(ctrl.snapshot().await.queue.resume_position_ms, 180_000);

    // Toggle play/pause transitions Playing -> Paused -> Playing
    ctrl.toggle_play_pause().await.unwrap();
    assert_eq!(ctrl.snapshot().await.state, PlayerState::Paused);
    ctrl.toggle_play_pause().await.unwrap();
    assert_eq!(ctrl.snapshot().await.state, PlayerState::Playing);

    // Advance to track 2 (bumps play_generation)
    ctrl.next().await.unwrap();
    let gen2 = ctrl.current_generation();
    assert!(gen2 > gen1);
    assert_eq!(
        ctrl.snapshot()
            .await
            .current_track
            .as_ref()
            .map(|t| t.id.as_str()),
        Some("trk_2")
    );

    // Stale telemetry from gen1 (Ended & Failed) MUST be ignored (no double-skip or false Error)
    ctrl.handle_audio_telemetry(AudioTelemetry::Ended { generation: gen1 })
        .await
        .unwrap();
    ctrl.handle_audio_telemetry(AudioTelemetry::Failed {
        generation: gen1,
        message: "stale decode error".to_owned(),
    })
    .await
    .unwrap();
    assert_eq!(ctrl.snapshot().await.state, PlayerState::Playing);
    assert_eq!(
        ctrl.snapshot()
            .await
            .current_track
            .as_ref()
            .map(|t| t.id.as_str()),
        Some("trk_2")
    );

    // A one-shot native load failure self-heals with a single transparent retry.
    audio.fail_next_load.store(true, Ordering::SeqCst);
    ctrl.play_track(t1.clone()).await.unwrap();
    assert_eq!(ctrl.snapshot().await.state, PlayerState::Playing);

    // Two consecutive failures (load + retry) surface an error, then recover on next play.
    audio.fail_loads_remaining.store(2, Ordering::SeqCst);
    let err = ctrl.play_track(t1.clone()).await.unwrap_err();
    assert!(matches!(err, CoreError::Playback(PlaybackError::Decode(_))));
    assert!(matches!(ctrl.snapshot().await.state, PlayerState::Error(_)));

    ctrl.play_track(t1).await.unwrap();
    assert_eq!(ctrl.snapshot().await.state, PlayerState::Playing);
}

#[tokio::test]
async fn playback_pause_during_inflight_load_settles_paused() {
    let dir = tempdir().unwrap();
    let cache = Arc::new(SqliteCacheStore::open(dir.path()).unwrap());
    let chunks = Arc::new(ChunkCache::new(dir.path(), cache.clone(), 4 * 1024 * 1024).unwrap());
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let provider = Arc::new(ControlledProvider::gated(
        "http://127.0.0.1:9/unused",
        256_000,
        started.clone(),
        release.clone(),
    ));
    let audio = Arc::new(DeterministicAudio::new());
    let proxy = Arc::new(
        LoopbackProxy::start(provider.clone(), chunks)
            .await
            .unwrap(),
    );
    let ctrl = Arc::new(PlaybackController::new(
        provider,
        audio.clone(),
        cache,
        proxy,
        Arc::new(NoopLyrics),
        Arc::new(NoopSponsorBlock),
        EventBus::new(32),
    ));

    let ctrl_play = ctrl.clone();
    let track = mk_track("race_1", "Slow Resolve", "Artist", 180_000);
    let handle = tokio::spawn(async move { ctrl_play.play_track(track).await });

    // Wait until resolve_stream is definitely in-flight, then pause and release
    started.notified().await;
    assert_eq!(ctrl.snapshot().await.state, PlayerState::Loading);
    ctrl.pause().await.unwrap();
    release.notify_one();
    handle.await.unwrap().unwrap();

    // Must settle in Paused, never start playing after user explicitly paused
    assert_eq!(ctrl.snapshot().await.state, PlayerState::Paused);
    assert!(!*audio.playing.lock().await);
    assert!(audio.loaded_urls.lock().await.is_empty());
}

#[tokio::test]
async fn playback_audio_focus_becoming_noisy_and_sleep_timer_semantics() {
    let dir = tempdir().unwrap();
    let cache = Arc::new(SqliteCacheStore::open(dir.path()).unwrap());
    let chunks = Arc::new(ChunkCache::new(dir.path(), cache.clone(), 4 * 1024 * 1024).unwrap());
    let provider = Arc::new(ControlledProvider::ok("http://127.0.0.1:9/unused", 256_000));
    let audio = Arc::new(DeterministicAudio::new());
    let proxy = Arc::new(
        LoopbackProxy::start(provider.clone(), chunks)
            .await
            .unwrap(),
    );
    let ctrl = PlaybackController::new(
        provider,
        audio.clone(),
        cache,
        proxy,
        Arc::new(NoopLyrics),
        Arc::new(NoopSponsorBlock),
        EventBus::new(32),
    );

    let t1 = mk_track("f1", "Track 1", "A", 180_000);
    let t2 = mk_track("f2", "Track 2", "B", 180_000);
    ctrl.play_tracks(vec![t1, t2], 0).await.unwrap();
    ctrl.set_volume(0.9).await.unwrap();

    // Transient focus loss pauses and auto-resumes on AudioFocusGained
    ctrl.handle_media_command(MediaCommand::AudioFocusLostTransient)
        .await
        .unwrap();
    assert_eq!(ctrl.snapshot().await.state, PlayerState::Paused);
    ctrl.handle_media_command(MediaCommand::AudioFocusGained)
        .await
        .unwrap();
    assert_eq!(ctrl.snapshot().await.state, PlayerState::Playing);

    // BecomingNoisy (headphones unplugged) pauses and MUST NOT auto-resume on AudioFocusGained
    ctrl.handle_media_command(MediaCommand::BecomingNoisy)
        .await
        .unwrap();
    assert_eq!(ctrl.snapshot().await.state, PlayerState::Paused);
    ctrl.handle_media_command(MediaCommand::AudioFocusGained)
        .await
        .unwrap();
    assert_eq!(ctrl.snapshot().await.state, PlayerState::Paused);

    // Resume and test SleepTimer Countdown fade-out (final 3s) -> ExpireAndPause restoring 0.9
    ctrl.resume().await.unwrap();
    ctrl.set_sleep_timer(SleepTimerState::Countdown { remaining_secs: 4 })
        .await;
    ctrl.tick_sleep_timer(1).await.unwrap(); // 3s remaining -> attenuate
    assert!((*audio.volume.lock().await - 0.9).abs() < 0.01);
    ctrl.tick_sleep_timer(1).await.unwrap(); // 2s remaining -> 2/3 of 0.9 = 0.6
    assert!((*audio.volume.lock().await - 0.6).abs() < 0.01);
    ctrl.tick_sleep_timer(1).await.unwrap(); // 1s remaining -> 1/3 of 0.9 = 0.3
    assert!((*audio.volume.lock().await - 0.3).abs() < 0.01);
    ctrl.tick_sleep_timer(1).await.unwrap(); // 0s -> pause & restore volume 0.9
    assert_eq!(ctrl.snapshot().await.state, PlayerState::Paused);
    assert_eq!(ctrl.sleep_timer().await, SleepTimerState::Off);
    assert!((*audio.volume.lock().await - 0.9).abs() < 0.01);

    // SleepTimer::EndOfTrack pauses on track end instead of advancing to Track 2
    ctrl.resume().await.unwrap();
    ctrl.set_sleep_timer(SleepTimerState::EndOfTrack).await;
    ctrl.on_track_ended().await.unwrap();
    assert_eq!(ctrl.snapshot().await.state, PlayerState::Paused);
    assert_eq!(ctrl.sleep_timer().await, SleepTimerState::Off);
    assert_eq!(
        ctrl.snapshot()
            .await
            .current_track
            .as_ref()
            .map(|t| t.id.as_str()),
        Some("f1")
    );
}

#[test]
fn playback_fsm_sleep_timer_and_sponsorblock_are_pure_and_deterministic() {
    let mut q = QueueState::default();
    QueueManager::replace(&mut q, vec![mk_track("sb1", "Song", "Art", 120_000)], 0).unwrap();
    let mut fsm = PlaybackFsm::from_restored_queue(q);
    fsm.begin_loading(0).unwrap();
    fsm.enter_buffering("http://127.0.0.1:9999/stream/sb1".into(), 120_000, false);
    fsm.enter_playing();
    fsm.sponsor_segments.push(SponsorSegment {
        start_secs: 20.0,
        end_secs: 35.0,
        video_duration_secs: 120.0,
    });

    // Inside SponsorBlock window triggers once; second tick in same window does not re-trigger
    let fx1 = fsm.tick_position(22_000);
    assert_eq!(fx1.sponsor_skip, Some(("sb1".to_owned(), 35_000)));
    let fx2 = fsm.tick_position(23_000);
    assert_eq!(fx2.sponsor_skip, None);

    // Pure sleep timer countdown
    fsm.snapshot.volume = 0.6;
    fsm.set_sleep_timer(SleepTimerState::Countdown { remaining_secs: 3 });
    let effect = fsm.tick_sleep_timer(1);
    if let SleepTimerTickEffect::AttenuateVolume(vol) = effect {
        assert!((vol - 0.4).abs() < 1e-5, "expected ~0.4 volume, got {vol}");
    } else {
        assert_eq!(effect, SleepTimerTickEffect::AttenuateVolume(0.4));
    }
    assert_eq!(
        fsm.tick_sleep_timer(2),
        SleepTimerTickEffect::ExpireAndPause {
            restore_volume: 0.6
        }
    );
    assert_eq!(fsm.sleep_timer, SleepTimerState::Off);
}

// ============================================================================
// 2. QUEUE STATE
// ============================================================================

#[test]
fn queue_manager_manipulations_repeat_modes_and_shuffle_deck_invariants() {
    let tracks = vec![
        mk_track("q0", "Zero", "A", 180_000),
        mk_track("q1", "One", "B", 180_000),
        mk_track("q2", "Two", "C", 180_000),
        mk_track("q3", "Three", "D", 180_000),
    ];

    let mut q = QueueState::default();
    QueueManager::replace(&mut q, tracks, 1).unwrap();
    assert_eq!(q.current_index, Some(1));

    // play_next inserts immediately after current_index (at index 2)
    QueueManager::play_next(&mut q, mk_track("qn", "Next", "E", 180_000));
    assert_eq!(q.items[2].id, "qn");
    assert_eq!(q.current_index, Some(1));

    // play_last appends to tail
    QueueManager::play_last(&mut q, mk_track("ql", "Last", "F", 180_000));
    assert_eq!(q.items.last().map(|t| t.id.as_str()), Some("ql"));

    // Reorder: move before->after current, after->before current, and current itself
    QueueManager::reorder(&mut q, 0, 3); // q0 moves past current(1) -> current shifts to 0
    assert_eq!(q.current_index, Some(0));
    assert_eq!(q.current_track().map(|t| t.id.as_str()), Some("q1"));
    QueueManager::reorder(&mut q, 0, 2); // move current itself to 2
    assert_eq!(q.current_index, Some(2));
    assert_eq!(q.current_track().map(|t| t.id.as_str()), Some("q1"));
    // Out-of-bounds reorder is a safe no-op
    QueueManager::reorder(&mut q, 99, 0);
    assert_eq!(q.current_index, Some(2));

    // clear_up_next strips tail after current without dropping current or earlier history
    let removed = QueueManager::clear_up_next(&mut q);
    assert_eq!(removed, 3);
    assert_eq!(q.items.len(), 3);
    assert_eq!(q.current_track().map(|t| t.id.as_str()), Some("q1"));

    // RepeatMode semantics at boundaries
    q.current_index = Some(2); // last item
    q.repeat = RepeatMode::None;
    assert_eq!(QueueManager::resolve_next_index(&q).unwrap(), None);
    assert_eq!(QueueManager::peek_upcoming_track_id(&q), None);

    q.repeat = RepeatMode::All;
    assert_eq!(QueueManager::resolve_next_index(&q).unwrap(), Some(0));
    assert_eq!(
        QueueManager::peek_upcoming_track_id(&q).as_deref(),
        Some(q.items[0].id.as_str())
    );
    q.current_index = Some(0);
    assert_eq!(QueueManager::resolve_previous_index(&q).unwrap(), 2);

    q.repeat = RepeatMode::One;
    assert_eq!(QueueManager::resolve_next_index(&q).unwrap(), Some(0));
    assert_eq!(QueueManager::peek_upcoming_track_id(&q), None);

    // clear_preserving_modes preserves shuffle/repeat/autoplay flags
    q.shuffle = true;
    q.autoplay_radio = true;
    QueueManager::clear_preserving_modes(&mut q);
    assert!(q.items.is_empty());
    assert_eq!(q.current_index, None);
    assert!(q.shuffle);
    assert_eq!(q.repeat, RepeatMode::One);
    assert!(q.autoplay_radio);

    // ShuffleDeck bijection + reshuffle-avoiding-last invariant
    let mut deck = ShuffleDeck::default();
    QueueManager::shuffle_deck_rebuild(&mut deck, 5, Some(3));
    assert_eq!(deck.order[0], 3);
    let set: HashSet<usize> = deck.order.iter().copied().collect();
    assert_eq!(set, (0..5).collect::<HashSet<_>>());

    // Advance to final element, then wrap under RepeatMode::All: must not immediately repeat last
    for _ in 0..4 {
        assert!(QueueManager::shuffle_deck_next(&mut deck, 5, RepeatMode::None, true).is_some());
    }
    assert_eq!(
        QueueManager::shuffle_deck_next(&mut deck, 5, RepeatMode::None, true),
        None
    );
    let last_played = deck.order[deck.cursor];
    let wrapped = QueueManager::shuffle_deck_next(&mut deck, 5, RepeatMode::All, true).unwrap();
    assert_ne!(
        wrapped, last_played,
        "RepeatMode::All reshuffle must avoid immediate back-to-back repeat"
    );

    // Prev floors at cursor 0
    deck.cursor = 0;
    assert_eq!(
        QueueManager::shuffle_deck_prev(&mut deck),
        Some(deck.order[0])
    );
}

#[tokio::test]
async fn queue_previous_threshold_repeat_one_and_cold_restart_persistence() {
    let dir = tempdir().unwrap();
    let cache = Arc::new(SqliteCacheStore::open(dir.path()).unwrap());
    let chunks = Arc::new(ChunkCache::new(dir.path(), cache.clone(), 4 * 1024 * 1024).unwrap());
    let provider = Arc::new(ControlledProvider::ok("http://127.0.0.1:9/unused", 256_000));
    let audio = Arc::new(DeterministicAudio::new());
    let proxy = Arc::new(
        LoopbackProxy::start(provider.clone(), chunks.clone())
            .await
            .unwrap(),
    );

    let t1 = mk_track("p1", "One", "A", 180_000);
    let t2 = mk_track("p2", "Two", "B", 200_000);
    {
        let ctrl = PlaybackController::new(
            provider.clone(),
            audio.clone(),
            cache.clone(),
            proxy.clone(),
            Arc::new(NoopLyrics),
            Arc::new(NoopSponsorBlock),
            EventBus::new(32),
        );
        ctrl.play_tracks(vec![t1.clone(), t2.clone()], 1)
            .await
            .unwrap();

        // Past 3s threshold: previous() restarts current track to 0ms instead of jumping back
        ctrl.seek_ms(12_000).await.unwrap();
        ctrl.previous().await.unwrap();
        assert_eq!(ctrl.snapshot().await.position_ms, 0);
        assert_eq!(
            ctrl.snapshot()
                .await
                .current_track
                .as_ref()
                .map(|t| t.id.as_str()),
            Some("p2")
        );

        // At <= 3s: previous() navigates to index 0 (p1)
        ctrl.previous().await.unwrap();
        assert_eq!(
            ctrl.snapshot()
                .await
                .current_track
                .as_ref()
                .map(|t| t.id.as_str()),
            Some("p1")
        );

        // Seek to 47_500ms, enable RepeatMode::All, pause -> persisted to SQLite
        ctrl.set_repeat_mode(RepeatMode::All).await;
        ctrl.seek_ms(47_500).await.unwrap();
        ctrl.pause().await.unwrap();
    }

    // Cold restart: new PlaybackController restores exact queue, index, repeat mode, & resume_ms
    let audio2 = Arc::new(DeterministicAudio::new());
    let ctrl2 = PlaybackController::new(
        provider,
        audio2.clone(),
        cache,
        proxy,
        Arc::new(NoopLyrics),
        Arc::new(NoopSponsorBlock),
        EventBus::new(32),
    );
    let restored = ctrl2.snapshot().await;
    assert_eq!(restored.state, PlayerState::Paused);
    assert_eq!(restored.queue.items.len(), 2);
    assert_eq!(restored.queue.current_index, Some(0));
    assert_eq!(restored.queue.repeat, RepeatMode::All);
    assert_eq!(restored.position_ms, 47_500);

    // Cold resume loads stream and seeks audio backend to restored 47_500ms
    ctrl2.resume().await.unwrap();
    assert_eq!(ctrl2.snapshot().await.state, PlayerState::Playing);
    assert_eq!(*audio2.position_ms.lock().await, 47_500);
}

// ============================================================================
// 3. OFFLINE CACHE & VAULT ISOLATION
// ============================================================================

#[test]
fn chunk_cache_self_heals_corruption_truncation_missing_files_and_enforces_lru() {
    let dir = tempdir().unwrap();
    let db = Arc::new(SqliteCacheStore::open(dir.path()).unwrap());
    // Budget fits exactly 2 chunks (each 100 bytes)
    let chunks = ChunkCache::new(dir.path(), db.clone(), 200).unwrap();

    let payload_a = vec![0xAA; 100];
    let payload_b = vec![0xBB; 100];
    let payload_c = vec![0xCC; 100];

    chunks
        .write_chunk("vid_a", 251, 0, &payload_a, 100)
        .unwrap();
    // Corrupt 1 byte on disk -> read_chunk must self-heal (delete file + DB row -> Ok(None))
    let path_a = chunks.chunk_path("vid_a", 251, 0);
    let mut bad = fs::read(&path_a).unwrap();
    bad[10] ^= 0xFF;
    fs::write(&path_a, &bad).unwrap();
    assert_eq!(chunks.read_chunk("vid_a", 251, 0).unwrap(), None);
    assert!(!path_a.exists(), "corrupt chunk file must be removed");

    // Re-write, then truncate on disk -> must also self-heal
    chunks
        .write_chunk("vid_a", 251, 0, &payload_a, 100)
        .unwrap();
    fs::write(&path_a, &payload_a[..42]).unwrap();
    assert_eq!(chunks.read_chunk("vid_a", 251, 0).unwrap(), None);
    assert!(!path_a.exists());

    // Re-write, then delete file behind DB's back -> must self-heal DB row
    chunks
        .write_chunk("vid_a", 251, 0, &payload_a, 100)
        .unwrap();
    fs::remove_file(&path_a).unwrap();
    assert_eq!(chunks.read_chunk("vid_a", 251, 0).unwrap(), None);

    // LRU eviction: budget 200 bytes -> writing 3 x 100B chunks evicts oldest so total <= 200B
    chunks
        .write_chunk("vid_1", 251, 0, &payload_a, 100)
        .unwrap();
    chunks
        .write_chunk("vid_2", 251, 0, &payload_b, 100)
        .unwrap();
    chunks
        .write_chunk("vid_3", 251, 0, &payload_c, 100)
        .unwrap();
    let stats = db.stats().unwrap();
    assert!(
        stats.audio_chunk_bytes <= 200,
        "LRU must enforce max_bytes cap (got {})",
        stats.audio_chunk_bytes
    );
    assert_eq!(
        chunks.read_chunk("vid_3", 251, 0).unwrap(),
        Some((payload_c, 100))
    );
}

#[test]
fn artwork_cache_and_swr_metadata_roundtrip_self_heal_and_evict() {
    let dir = tempdir().unwrap();
    let art = ArtworkCache::new(dir.path(), 16, 250).unwrap();
    art.put("https://img.local/a", 256, vec![1u8; 120]).unwrap();
    art.put("https://img.local/b", 256, vec![2u8; 120]).unwrap();
    assert_eq!(
        art.get("https://img.local/a", 256).as_deref(),
        Some(&[1u8; 120][..])
    );

    // Third entry exceeds 250B disk cap -> evicts disk down to <= 250B
    art.put("https://img.local/c", 256, vec![3u8; 120]).unwrap();
    assert!(art.disk_usage_bytes() <= 250);

    // Corrupt 0-byte disk entry self-heals on fresh cache instance
    let key = ArtworkCache::cache_key("https://img.local/empty", 256);
    let corrupt_path = dir.path().join("artwork").join(format!("{key}.img"));
    fs::write(&corrupt_path, b"").unwrap();
    let art2 = ArtworkCache::new(dir.path(), 16, 250).unwrap();
    assert_eq!(art2.get("https://img.local/empty", 256), None);
    assert!(!corrupt_path.exists());

    // SQLite SWR freshness vs staleness
    let db = SqliteCacheStore::open(dir.path()).unwrap();
    db.put_metadata("k_swr", r#"{"v":1}"#, 60, 1_000).unwrap();
    assert_eq!(
        db.get_metadata("k_swr", 1_030).unwrap(),
        Some((r#"{"v":1}"#.to_owned(), false))
    );
    assert_eq!(
        db.get_metadata("k_swr", 1_060).unwrap(),
        Some((r#"{"v":1}"#.to_owned(), false))
    );
    assert_eq!(
        db.get_metadata("k_swr", 1_061).unwrap(),
        Some((r#"{"v":1}"#.to_owned(), true))
    );
    db.evict_metadata("k_swr").unwrap();
    assert_eq!(db.get_metadata("k_swr", 1_000).unwrap(), None);
}

#[tokio::test]
async fn offline_vault_isolation_refcount_cleanup_audit_and_offline_playback_fast_path() {
    let dir = tempdir().unwrap();
    let db = Arc::new(SqliteCacheStore::open(dir.path()).unwrap());
    let chunks = Arc::new(ChunkCache::new(dir.path(), db.clone(), 4 * 1024 * 1024).unwrap());
    let artwork = Arc::new(ArtworkCache::new(dir.path(), 16, 4 * 1024 * 1024).unwrap());
    let provider = Arc::new(ControlledProvider::ok("http://127.0.0.1:9/unused", 256_000));
    let bus = EventBus::new(32);

    let dl_mgr = Arc::new(
        DownloadManager::new(
            provider.clone(),
            db.clone(),
            chunks.clone(),
            artwork.clone(),
            Arc::new(NoopLyrics),
            bus.clone(),
        )
        .unwrap(),
    );
    let vault = OfflineVault::new(db.clone(), dl_mgr);

    // Seed two committed vault files on disk (shared + unique)
    let dl_root = db.downloads_root();
    fs::create_dir_all(&dl_root).unwrap();
    let shared_bytes = vec![0x42u8; 4096];
    let unique_bytes = vec![0x24u8; 2048];
    let shared_sha = hex::encode(Sha256::digest(&shared_bytes));
    let unique_sha = hex::encode(Sha256::digest(&unique_bytes));
    fs::write(dl_root.join("shared_v1_251.webm"), &shared_bytes).unwrap();
    fs::write(dl_root.join("unique_v2_251.webm"), &unique_bytes).unwrap();

    let t_shared = mk_track("shared_v1", "Shared Track", "Artist", 180_000);
    let t_unique = mk_track("unique_v2", "Unique Track", "Artist", 180_000);
    let now = unix_secs();
    for (track, rel, bytes, sha) in [
        (&t_shared, "shared_v1_251.webm", &shared_bytes, &shared_sha),
        (&t_unique, "unique_v2_251.webm", &unique_bytes, &unique_sha),
    ] {
        db.upsert_download(&DownloadRecord {
            video_id: track.id.clone(),
            track: track.clone(),
            status: DownloadStatus::Completed,
            itag: 251,
            codec: AudioCodec::Opus,
            mime_type: "audio/webm".to_owned(),
            relative_path: Some(rel.to_owned()),
            bytes_downloaded: bytes.len() as u64,
            total_bytes: bytes.len() as u64,
            sha256_hex: Some(sha.clone()),
            tags_embedded: true,
            created_at_unix_secs: now,
            updated_at_unix_secs: now,
            completed_at_unix_secs: Some(now),
            error_message: None,
        })
        .unwrap();
    }

    // Pin two collections that share `shared_v1`
    vault
        .pin_collection(
            "col_a",
            PinnedCollectionKind::Album,
            "Album A",
            None,
            None,
            &[t_shared.clone(), t_unique.clone()],
        )
        .await
        .unwrap();
    vault
        .pin_collection(
            "col_b",
            PinnedCollectionKind::Playlist,
            "Playlist B",
            None,
            None,
            std::slice::from_ref(&t_shared),
        )
        .await
        .unwrap();

    // Clearing transient caches MUST NEVER delete pinned collections or vault files
    chunks
        .write_chunk("transient_x", 251, 0, &[9u8; 512], 512)
        .unwrap();
    db.put_metadata("transient_meta", "{}", 60, now).unwrap();
    chunks.clear_all().unwrap();
    db.clear_all_caches().unwrap();
    assert_eq!(vault.list_pinned_collections().unwrap().len(), 2);
    assert!(dl_root.join("shared_v1_251.webm").is_file());
    assert!(dl_root.join("unique_v2_251.webm").is_file());
    assert_eq!(db.get_metadata("transient_meta", now).unwrap(), None);

    // Unpinning col_a removes orphan `unique_v2` while preserving shared `shared_v1`
    let report = vault.unpin_collection_with_cleanup("col_a").await.unwrap();
    assert!(report.unpinned);
    assert_eq!(report.deleted_orphans, 1);
    assert_eq!(report.preserved_shared, 1);
    assert!(!dl_root.join("unique_v2_251.webm").exists());
    assert!(dl_root.join("shared_v1_251.webm").is_file());

    // PlaybackController plays completed OfflineVault track with ZERO provider resolve calls
    let proxy = Arc::new(
        LoopbackProxy::start_with_offline(provider.clone(), chunks.clone(), Some(db.clone()))
            .await
            .unwrap(),
    );
    let audio = Arc::new(DeterministicAudio::new());
    let ctrl = PlaybackController::new(
        provider.clone(),
        audio.clone(),
        db.clone(),
        proxy.clone(),
        Arc::new(NoopLyrics),
        Arc::new(NoopSponsorBlock),
        bus,
    )
    .with_offline_store(db.clone());

    ctrl.play_track(t_shared.clone()).await.unwrap();
    assert_eq!(
        provider.resolve_calls.load(Ordering::SeqCst),
        0,
        "completed Offline Vault track must bypass network provider"
    );
    assert!(ctrl.snapshot().await.offline_mode);
    assert_eq!(
        ctrl.codec_badge().await.map(|b| b.source_label),
        Some("Offline Vault".to_owned())
    );

    // Offline HTTP 206 replay from ChunkCache works with zero upstream network and rejects stale ?gen= with 409
    let cached_payload: Vec<u8> = (0..(CHUNK_SIZE as usize + 1024))
        .map(|i| (i % 251) as u8)
        .collect();
    chunks
        .write_chunk(
            "cached_only",
            251,
            0,
            &cached_payload[..CHUNK_SIZE as usize],
            cached_payload.len() as u64,
        )
        .unwrap();
    chunks
        .write_chunk(
            "cached_only",
            251,
            1,
            &cached_payload[CHUNK_SIZE as usize..],
            cached_payload.len() as u64,
        )
        .unwrap();
    let cur_gen = proxy.advance_generation();
    let http = reqwest::Client::new();
    let t0 = Instant::now();
    let resp = http
        .get(proxy.stream_url_with_gen("cached_only", 251, cur_gen))
        .header("Range", "bytes=100-4095")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    let body = resp.bytes().await.unwrap();
    assert!(t0.elapsed() < Duration::from_millis(250));
    assert_eq!(&body[..], &cached_payload[100..=4095]);

    // Stale generation returns 409 Conflict
    let stale_resp = http
        .get(proxy.stream_url_with_gen("cached_only", 251, cur_gen - 1))
        .header("Range", "bytes=0-63")
        .send()
        .await
        .unwrap();
    assert_eq!(stale_resp.status(), StatusCode::CONFLICT);

    // Provider offline error falls back cleanly to ChunkCache (`offline_mode = true`)
    *provider.fail_mode.lock().await = Some(CoreError::Offline("airplane mode".to_owned()));
    ctrl.play_track(mk_track("cached_only", "Cached", "Art", 120_000))
        .await
        .unwrap();
    assert_eq!(ctrl.snapshot().await.state, PlayerState::Playing);
    assert!(ctrl.snapshot().await.offline_mode);

    // Vault integrity audit catches tampered disk file and marks status Failed
    let mut tampered = fs::read(dl_root.join("shared_v1_251.webm")).unwrap();
    tampered[0] ^= 0xAA;
    fs::write(dl_root.join("shared_v1_251.webm"), tampered).unwrap();
    let audit = vault.audit_all_tracks().unwrap();
    assert_eq!(audit.corrupted_video_ids, vec!["shared_v1".to_owned()]);
    assert_eq!(
        vault.track_state("shared_v1").unwrap(),
        Some(DownloadStatus::Failed)
    );
}

// ============================================================================
// 4. NETWORK & AUTH FAILURE RECOVERY
// ============================================================================

#[tokio::test]
async fn auth_401_revocation_epoch_fencing_cookie_rotation_and_429_recovery() {
    let dir = tempdir().unwrap();
    let cache = Arc::new(SqliteCacheStore::open(dir.path()).unwrap());
    let auth_store = Arc::new(FileAuthStore::new(dir.path()));
    let solver = Arc::new(QuickJsSolver::new(dir.path()));

    // Local loopback InnerTube server with scripted responses
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    type ScriptedHttpQueue =
        Arc<Mutex<VecDeque<(StatusCode, Vec<(&'static str, String)>, String)>>>;
    let scripted: ScriptedHttpQueue = Arc::new(Mutex::new(VecDeque::new()));
    let hold_next_401 = Arc::new(AtomicBool::new(false));
    let req_entered = Arc::new(Notify::new());
    let req_release = Arc::new(Notify::new());
    let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

    {
        let scripted = scripted.clone();
        let hold_next_401 = hold_next_401.clone();
        let req_entered = req_entered.clone();
        let req_release = req_release.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    Ok((stream, _)) = listener.accept() => {
                        let io = TokioIo::new(stream);
                        let scripted = scripted.clone();
                        let hold = hold_next_401.clone();
                        let entered = req_entered.clone();
                        let release = req_release.clone();
                        tokio::spawn(async move {
                            let svc = service_fn(move |req: Request<Incoming>| {
                                let scripted = scripted.clone();
                                let hold = hold.clone();
                                let entered = entered.clone();
                                let release = release.clone();
                                async move {
                                    if let Err(err) = req.into_body().collect().await {
                                        eprintln!("mock innertube request body error: {err}");
                                    }
                                    if hold.swap(false, Ordering::SeqCst) {
                                        entered.notify_one();
                                        release.notified().await;
                                    }
                                    let (status, headers, body) = scripted
                                        .lock()
                                        .await
                                        .pop_front()
                                        .unwrap_or((StatusCode::OK, Vec::new(), r#"{"status":"OK"}"#.to_owned()));
                                    let mut b = Response::builder()
                                        .status(status)
                                        .header(CONTENT_TYPE, "application/json");
                                    for (k, v) in headers {
                                        b = b.header(k, v);
                                    }
                                    Ok::<_, hyper::Error>(b.body(Full::new(Bytes::from(body))).unwrap())
                                }
                            });
                            if let Err(err) = hyper::server::conn::http1::Builder::new()
                                .serve_connection(io, svc)
                                .await
                            {
                                eprintln!("mock innertube connection ended: {err}");
                            }
                        });
                    }
                }
            }
        });
    }

    let client = Arc::new(InnerTubeClient::new(cache, auth_store.clone(), solver).unwrap());
    client.set_api_base_override(Some(format!("http://{addr}")));

    let sess1 = AuthSession {
        cookie_header: "SID=old_sid; SAPISID=s1_secret".to_owned(),
        auth_user: 0,
        page_id: None,
        visitor_data: None,
        account_name: Some("User 1".to_owned()),
        is_premium: false,
    };
    client.sign_in(sess1.clone()).unwrap();

    // 1. Set-Cookie rotation updates stored session while ignoring Max-Age=0 deletion cookies
    let rotated = apply_cookie_rotation(
        &sess1,
        [
            "SID=fresh_sid; Path=/; Secure",
            "SAPISID=deleted; Max-Age=0",
        ],
    )
    .unwrap();
    assert!(rotated.cookie_header.contains("SID=fresh_sid"));
    assert!(rotated.cookie_header.contains("SAPISID=s1_secret"));

    // 2. HTTP 429 surfaces RateLimited with parsed Retry-After header (and keeps session intact)
    scripted.lock().await.push_back((
        StatusCode::TOO_MANY_REQUESTS,
        vec![(RETRY_AFTER.as_str(), "17".to_owned())],
        "slow down".to_owned(),
    ));
    let err_429 = client.search("jazz").await.unwrap_err();
    assert!(matches!(
        err_429,
        CoreError::Provider(ProviderError::RateLimited {
            retry_after_secs: Some(17)
        })
    ));
    assert!(client.current_session().is_some());

    // 3. HTTP 401 revokes active session in memory AND on disk
    scripted.lock().await.push_back((
        StatusCode::UNAUTHORIZED,
        Vec::new(),
        "invalid auth".to_owned(),
    ));
    let err_401 = client.search("jazz").await.unwrap_err();
    assert!(matches!(err_401, CoreError::Auth(AuthError::Revoked)));
    assert!(client.current_session().is_none());
    assert!(auth_store.load_session().unwrap().is_none());

    // 4. Epoch fencing: re-sign in with sess2 while an older sess1 request is in flight ->
    //    late 401 + Set-Cookie from epoch1 MUST NOT wipe or overwrite sess2!
    client.sign_in(sess1).unwrap();
    scripted.lock().await.push_back((
        StatusCode::UNAUTHORIZED,
        vec![(SET_COOKIE.as_str(), "SID=stale_rotated; Path=/".to_owned())],
        "old session revoked".to_owned(),
    ));
    hold_next_401.store(true, Ordering::SeqCst);

    let client_bg = client.clone();
    let inflight = tokio::spawn(async move { client_bg.search("fenced").await });
    req_entered.notified().await;

    let sess2 = AuthSession {
        cookie_header: "SID=new_sid_2; SAPISID=s2_secret".to_owned(),
        auth_user: 0,
        page_id: None,
        visitor_data: None,
        account_name: Some("User 2".to_owned()),
        is_premium: true,
    };
    client.sign_in(sess2.clone()).unwrap();
    req_release.notify_one();
    assert!(inflight.await.unwrap().is_err());

    // New session must survive untouched
    assert_eq!(client.current_session(), Some(sess2.clone()));
    assert_eq!(auth_store.load_session().unwrap(), Some(sess2));

    // 5. Strict client auth isolation
    let vr_err = build_auth_headers(
        ClientConfig::for_kind(ClientKind::AndroidVr),
        &client.current_session().unwrap(),
        1_700_000_000,
    )
    .unwrap_err();
    assert!(matches!(vr_err, AuthError::IsolationViolation(_)));

    if shutdown_tx.send(()).is_err() {
        // Mock server already stopped.
    }
}

#[tokio::test]
async fn mutation_worker_retries_5xx_and_drains_queue_on_401_revocation() {
    let dir = tempdir().unwrap();
    let cache = Arc::new(SqliteCacheStore::open(dir.path()).unwrap());
    let auth_store = Arc::new(FileAuthStore::new(dir.path()));
    let solver = Arc::new(QuickJsSolver::new(dir.path()));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let responses: Arc<Mutex<VecDeque<StatusCode>>> = Arc::new(Mutex::new(VecDeque::from([
        StatusCode::SERVICE_UNAVAILABLE, // attempt 1 -> retry
        StatusCode::OK,                  // attempt 2 -> succeed
        StatusCode::UNAUTHORIZED,        // next command -> revoke & drain remaining!
    ])));
    let hit_count = Arc::new(AtomicUsize::new(0));
    let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

    {
        let responses = responses.clone();
        let hit_count = hit_count.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    Ok((stream, _)) = listener.accept() => {
                        let io = TokioIo::new(stream);
                        let responses = responses.clone();
                        let hit_count = hit_count.clone();
                        tokio::spawn(async move {
                            let svc = service_fn(move |req: Request<Incoming>| {
                                let responses = responses.clone();
                                let hit_count = hit_count.clone();
                                async move {
                                    if let Err(err) = req.into_body().collect().await {
                                        eprintln!("mock mutation body error: {err}");
                                    }
                                    hit_count.fetch_add(1, Ordering::SeqCst);
                                    let status = responses
                                        .lock()
                                        .await
                                        .pop_front()
                                        .unwrap_or(StatusCode::OK);
                                    Ok::<_, hyper::Error>(
                                        Response::builder()
                                            .status(status)
                                            .header(CONTENT_TYPE, "application/json")
                                            .body(Full::new(Bytes::from(
                                                r#"{"status":"STATUS_SUCCEEDED"}"#,
                                            )))
                                            .unwrap(),
                                    )
                                }
                            });
                            if let Err(err) = hyper::server::conn::http1::Builder::new()
                                .serve_connection(io, svc)
                                .await
                            {
                                eprintln!("mock mutation connection ended: {err}");
                            }
                        });
                    }
                }
            }
        });
    }

    let client = Arc::new(InnerTubeClient::new(cache, auth_store, solver).unwrap());
    client.set_api_base_override(Some(format!("http://{addr}")));
    client
        .sign_in(AuthSession {
            cookie_header: "SAPISID=worker_secret".to_owned(),
            auth_user: 0,
            page_id: None,
            visitor_data: None,
            account_name: None,
            is_premium: false,
        })
        .unwrap();

    let bus = EventBus::new(32);
    let mut rx = bus.subscribe();
    let worker = MutationWorker::spawn(client.clone(), bus);

    // First command hits 503 then succeeds on retry
    worker
        .enqueue(MutationCommand::SetLike {
            video_id: "vid_retry_ok".to_owned(),
            action: LikeAction::Like,
        })
        .unwrap();

    let ev1 = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev1, AppEvent::MutationCompleted(_)));
    assert_eq!(hit_count.load(Ordering::SeqCst), 2);

    // Queue 2 likes + 1 ATR ping; first like receives 401 -> revokes session & drains remaining
    // without issuing extra HTTP calls for the drained commands
    worker
        .enqueue(MutationCommand::SetLike {
            video_id: "vid_401_a".to_owned(),
            action: LikeAction::Like,
        })
        .unwrap();
    worker
        .enqueue(MutationCommand::SetLike {
            video_id: "vid_401_b".to_owned(),
            action: LikeAction::Dislike,
        })
        .unwrap();
    worker
        .enqueue(MutationCommand::ReportAtr(WatchtimeReport {
            video_id: "vid_401_a".to_owned(),
            cpn: "0123456789abcdef".to_owned(),
            start_secs: 0,
            end_secs: 30,
            duration_secs: 180,
            is_final: false,
        }))
        .unwrap();

    let mut saw_signed_out = false;
    let mut failed_ids = Vec::new();
    for _ in 0..3 {
        let ev = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        match ev {
            AppEvent::AuthStateChanged { signed_in, .. } => {
                assert!(!signed_in);
                saw_signed_out = true;
            }
            AppEvent::MutationFailed {
                command: MutationCommand::SetLike { video_id, .. },
                ..
            } => failed_ids.push(video_id),
            _ => {}
        }
    }
    assert!(saw_signed_out);
    assert!(failed_ids.contains(&"vid_401_a".to_owned()));
    assert!(failed_ids.contains(&"vid_401_b".to_owned()));
    assert!(client.current_session().is_none());
    // Total HTTP hits must be 3 (2 for retry + 1 for the 401; drained items never hit network)
    assert_eq!(hit_count.load(Ordering::SeqCst), 3);

    if shutdown_tx.send(()).is_err() {
        // Mock server already stopped.
    }
}

#[tokio::test]
async fn hybrid_provider_circuit_breaker_auth_immunity_stale_swr_and_playback_failover() {
    let dir = tempdir().unwrap();
    let cache = Arc::new(SqliteCacheStore::open(dir.path()).unwrap());
    let auth_store = Arc::new(FileAuthStore::new(dir.path()));
    let solver = Arc::new(QuickJsSolver::new(dir.path()));
    let inner = Arc::new(InnerTubeClient::new(cache.clone(), auth_store, solver).unwrap());
    // Point inner at an unreachable loopback port so inner fails deterministically without internet
    inner.set_api_base_override(Some("http://127.0.0.1:1".to_owned()));

    // 1. Auth errors must NEVER trip the primary browse circuit breaker
    let auth_err_primary = Arc::new(ScriptedBrowseDelegate::new(
        Vec::new(),
        vec![
            Err(CoreError::Auth(AuthError::Revoked)),
            Err(CoreError::Auth(AuthError::Revoked)),
            Err(CoreError::Auth(AuthError::Revoked)),
            Err(CoreError::Auth(AuthError::Revoked)),
        ],
    ));
    let secondary_ok = Arc::new(ScriptedBrowseDelegate::new(Vec::new(), Vec::new()));
    let primary_pb = Arc::new(ScriptedPlaybackResolver {
        calls: AtomicUsize::new(0),
        outcome: Mutex::new(Err(CoreError::Provider(ProviderError::NoStream {
            video_id: "v1".to_owned(),
        }))),
    });
    let secondary_pb = Arc::new(ScriptedPlaybackResolver {
        calls: AtomicUsize::new(0),
        outcome: Mutex::new(Ok(mk_stream(
            "v1",
            "http://127.0.0.1:9/ok",
            128_000,
            "SECONDARY",
        ))),
    });

    let hybrid = HybridMusicProvider::with_delegates(
        inner.clone(),
        cache.clone(),
        Some(auth_err_primary.clone()),
        Some(secondary_ok.clone()),
        Some(primary_pb.clone()),
        Some(secondary_pb.clone()),
    );

    for i in 0..4 {
        let res = hybrid.search(&format!("auth_q_{i}")).await.unwrap();
        assert_eq!(res.tracks[0].id, "fallback_t");
    }
    assert!(
        !hybrid.is_primary_circuit_open(),
        "Auth errors must never trip the browse circuit breaker"
    );
    assert_eq!(auth_err_primary.calls.load(Ordering::SeqCst), 4);

    // 2. Playback failover: primary fails -> secondary succeeds
    let stream = hybrid.resolve_stream("v1").await.unwrap();
    assert_eq!(stream.resolved_by_client, "SECONDARY");
    assert_eq!(primary_pb.calls.load(Ordering::SeqCst), 1);
    assert_eq!(secondary_pb.calls.load(Ordering::SeqCst), 1);

    // 3. Three consecutive non-auth failures trip primary breaker -> 4th call skips primary entirely
    let failing_primary = Arc::new(ScriptedBrowseDelegate::new(
        Vec::new(),
        vec![
            Err(CoreError::Provider(ProviderError::Network("e1".into()))),
            Err(CoreError::Provider(ProviderError::Network("e2".into()))),
            Err(CoreError::Provider(ProviderError::Network("e3".into()))),
        ],
    ));
    let hybrid_cb = HybridMusicProvider::with_delegates(
        inner.clone(),
        cache.clone(),
        Some(failing_primary.clone()),
        Some(secondary_ok.clone()),
        None,
        None,
    );
    for i in 0..3 {
        let _ = hybrid_cb.search(&format!("trip_{i}")).await.unwrap();
    }
    assert!(hybrid_cb.is_primary_circuit_open());
    assert_eq!(failing_primary.calls.load(Ordering::SeqCst), 3);

    // 4th call bypasses tripped primary completely
    let _ = hybrid_cb.search("trip_4").await.unwrap();
    assert_eq!(
        failing_primary.calls.load(Ordering::SeqCst),
        3,
        "open circuit breaker must bypass failing primary"
    );

    // 4. Stale SWR cache recovery when ALL live providers fail
    let stale_sections = vec![HomeSection {
        id: "stale_s1".to_owned(),
        title: "Cached Offline Shelf".to_owned(),
        items: vec![HomeItem::Track(mk_track(
            "stale_t",
            "Stale Track",
            "Art",
            100_000,
        ))],
    }];
    cache
        .put_metadata(
            "hybrid:home:v1",
            &serde_json::to_string(&stale_sections).unwrap(),
            1, // already expired at unix_secs()
            1,
        )
        .unwrap();

    let dead_primary = Arc::new(ScriptedBrowseDelegate::new(
        vec![Err(CoreError::Provider(ProviderError::Network(
            "offline".into(),
        )))],
        Vec::new(),
    ));
    let dead_secondary = Arc::new(ScriptedBrowseDelegate::new(
        vec![Err(CoreError::Provider(ProviderError::Network(
            "offline".into(),
        )))],
        Vec::new(),
    ));
    let hybrid_stale = HybridMusicProvider::with_delegates(
        inner,
        cache,
        Some(dead_primary),
        Some(dead_secondary),
        None,
        None,
    );
    let recovered = hybrid_stale.home().await.unwrap();
    assert_eq!(recovered, stale_sections);
}

#[tokio::test]
async fn proxy_recovers_mid_stream_403_via_provider_reresolution() {
    let payload: Arc<Vec<u8>> = Arc::new((0..65_536).map(|i| ((i * 19 + 7) % 251) as u8).collect());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let v1_403_count = Arc::new(AtomicUsize::new(0));
    let v2_ok_count = Arc::new(AtomicUsize::new(0));
    let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

    {
        let payload = payload.clone();
        let v1_403 = v1_403_count.clone();
        let v2_ok = v2_ok_count.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    Ok((stream, _)) = listener.accept() => {
                        let io = TokioIo::new(stream);
                        let payload = payload.clone();
                        let v1_403 = v1_403.clone();
                        let v2_ok = v2_ok.clone();
                        tokio::spawn(async move {
                            let svc = service_fn(move |req: Request<Incoming>| {
                                let payload = payload.clone();
                                let v1_403 = v1_403.clone();
                                let v2_ok = v2_ok.clone();
                                async move {
                                    if req.uri().path() == "/expired" {
                                        v1_403.fetch_add(1, Ordering::SeqCst);
                                        return Ok::<_, hyper::Error>(
                                            Response::builder()
                                                .status(StatusCode::FORBIDDEN)
                                                .body(Full::new(Bytes::from_static(b"expired")))
                                                .unwrap(),
                                        );
                                    }
                                    v2_ok.fetch_add(1, Ordering::SeqCst);
                                    let total = payload.len() as u64;
                                    let (s, e) = req
                                        .headers()
                                        .get(RANGE)
                                        .and_then(|v| v.to_str().ok())
                                        .and_then(|h| h.strip_prefix("bytes="))
                                        .and_then(|r| r.split_once('-'))
                                        .and_then(|(s, e)| {
                                            Some((
                                                s.parse::<u64>().ok()?,
                                                e.parse::<u64>().ok()?.min(total - 1),
                                            ))
                                        })
                                        .unwrap_or((0, total - 1));
                                    let slice = payload[s as usize..=e as usize].to_vec();
                                    Ok(Response::builder()
                                        .status(StatusCode::PARTIAL_CONTENT)
                                        .header(CONTENT_TYPE, "audio/webm")
                                        .header(ACCEPT_RANGES, "bytes")
                                        .header(CONTENT_LENGTH, slice.len().to_string())
                                        .header(CONTENT_RANGE, format!("bytes {s}-{e}/{total}"))
                                        .body(Full::new(Bytes::from(slice)))
                                        .unwrap())
                                }
                            });
                            if let Err(err) = hyper::server::conn::http1::Builder::new()
                                .serve_connection(io, svc)
                                .await
                            {
                                eprintln!("mock stream origin connection ended: {err}");
                            }
                        });
                    }
                }
            }
        });
    }

    let dir = tempdir().unwrap();
    let db = Arc::new(SqliteCacheStore::open(dir.path()).unwrap());
    let chunks = Arc::new(ChunkCache::new(dir.path(), db, 4 * 1024 * 1024).unwrap());
    // Provider resolves to `/fresh` on re-resolution
    let provider = Arc::new(ControlledProvider::ok(
        &format!("http://{addr}/fresh"),
        payload.len() as u64,
    ));
    let proxy = LoopbackProxy::start(provider.clone(), chunks)
        .await
        .unwrap();
    // Register expired stream URL initially
    proxy.register_stream(mk_stream(
        "vid_403",
        &format!("http://{addr}/expired"),
        payload.len() as u64,
        "VISIONOS",
    ));

    let resp = reqwest::Client::new()
        .get(proxy.stream_url("vid_403", 251))
        .header("Range", "bytes=0-4095")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    let bytes = resp.bytes().await.unwrap();
    assert_eq!(&bytes[..], &payload[0..=4095]);
    assert!(v1_403_count.load(Ordering::SeqCst) >= 1);
    assert!(v2_ok_count.load(Ordering::SeqCst) >= 1);
    assert!(provider.resolve_calls.load(Ordering::SeqCst) >= 1);

    if shutdown_tx.send(()).is_err() {
        // Mock server already stopped.
    }
}

#[tokio::test]
async fn potoken_failover_isolation_tv_oauth_single_flight_and_secret_redaction() {
    // 1. PO-token chain fails over & enforces AnonymousOnly isolation
    let vm = Arc::new(QuickJsVmAttestationBridge::new(
        "function mintPoToken(b, s) { return 'minted_' + s + '_' + b; }",
    ));
    let chain = ChainedPoTokenProvider::new(vec![Arc::new(NoopPoTokenProvider), vm]);
    let req = PoTokenRequest::new(
        "WEB_REMIX",
        PoTokenScope::Gvs,
        "v99",
        Some("vd_test".into()),
        false,
    );

    // AnonymousOnly clients (ANDROID_VR / IOS) NEVER get a Web PO token
    assert_eq!(
        chain
            .resolve_for_client("ANDROID_VR", AuthMode::AnonymousOnly, &req)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        chain
            .resolve_for_client("IOS", AuthMode::CookiesOrAnonymous, &req)
            .await
            .unwrap(),
        None
    );

    let tok = chain
        .resolve_for_client("WEB_REMIX", AuthMode::CookiesOrAnonymous, &req)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tok.value, "minted_gvs_vd_test");
    assert_eq!(chain.diagnostics().status, PoTokenHealthStatus::Healthy);

    // All providers failing -> DegradedColdStart
    let degraded = ChainedPoTokenProvider::new(vec![Arc::new(NoopPoTokenProvider)]);
    assert!(degraded.mint_token(&req).await.is_err());
    assert!(degraded.is_degraded());
    assert_eq!(
        degraded.diagnostics().status,
        PoTokenHealthStatus::DegradedColdStart
    );

    // 2. TV OAuth single-flight refresh & revoked refresh failure handling
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let refresh_hits = Arc::new(AtomicUsize::new(0));
    let fail_refresh = Arc::new(AtomicBool::new(false));
    let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

    {
        let refresh_hits = refresh_hits.clone();
        let fail_refresh = fail_refresh.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    Ok((stream, _)) = listener.accept() => {
                        let io = TokioIo::new(stream);
                        let hits = refresh_hits.clone();
                        let fail = fail_refresh.clone();
                        tokio::spawn(async move {
                            let svc = service_fn(move |req: Request<Incoming>| {
                                let hits = hits.clone();
                                let fail = fail.clone();
                                async move {
                                    if let Err(err) = req.into_body().collect().await {
                                        eprintln!("mock oauth body error: {err}");
                                    }
                                    let n = hits.fetch_add(1, Ordering::SeqCst) + 1;
                                    tokio::time::sleep(Duration::from_millis(25)).await;
                                    if fail.load(Ordering::SeqCst) {
                                        return Ok::<_, hyper::Error>(
                                            Response::builder()
                                                .status(StatusCode::BAD_REQUEST)
                                                .body(Full::new(Bytes::from(
                                                    r#"{"error":"invalid_grant"}"#,
                                                )))
                                                .unwrap(),
                                        );
                                    }
                                    let body = json!({
                                        "access_token": format!("ya29.fresh_{n}"),
                                        "expires_in": 3600,
                                        "token_type": "Bearer"
                                    })
                                    .to_string();
                                    Ok(Response::builder()
                                        .status(StatusCode::OK)
                                        .header(CONTENT_TYPE, "application/json")
                                        .body(Full::new(Bytes::from(body)))
                                        .unwrap())
                                }
                            });
                            if let Err(err) = hyper::server::conn::http1::Builder::new()
                                .serve_connection(io, svc)
                                .await
                            {
                                eprintln!("mock oauth connection ended: {err}");
                            }
                        });
                    }
                }
            }
        });
    }

    let oauth_client = TvOAuthClient::new(TvOAuthConfig {
        client_id: "test_cid".to_owned(),
        client_secret: None,
        device_code_url: format!("http://{addr}/device"),
        token_url: format!("http://{addr}/token"),
        scope: "youtube".to_owned(),
    })
    .unwrap();
    let mgr = Arc::new(TvOAuthTokenManager::new(
        oauth_client.clone(),
        TvOAuthTokens {
            access_token: "ya29.expiring".to_owned(),
            refresh_token: "1//refresh_secret".to_owned(),
            expires_at_unix_secs: unix_secs(), // needs immediate refresh
            token_type: "Bearer".to_owned(),
        },
    ));

    // 5 concurrent callers share a single refresh HTTP request
    let mut handles = Vec::new();
    for _ in 0..5 {
        let m = mgr.clone();
        handles.push(tokio::spawn(async move {
            m.get_valid_access_token().await.unwrap()
        }));
    }
    for h in handles {
        assert_eq!(h.await.unwrap(), "ya29.fresh_1");
    }
    assert_eq!(
        refresh_hits.load(Ordering::SeqCst),
        1,
        "single-flight refresh must coalesce concurrent callers"
    );

    // Revoked refresh token surfaces AuthError::Revoked cleanly
    fail_refresh.store(true, Ordering::SeqCst);
    let rev_err = oauth_client
        .refresh_access_token("1//revoked")
        .await
        .unwrap_err();
    assert!(matches!(rev_err, CoreError::Auth(AuthError::Revoked)));

    // 3. Secret redaction scrubs cookies, SAPISIDHASH, PO tokens, OAuth tokens, and signed URLs
    let sensitive = [
        "safe status line",
        "Cookie: SAPISID=top_secret_cookie",
        "Authorization: SAPISIDHASH 1700_deadbeef",
        "https://rr1.googlevideo.com/videoplayback?expire=999&pot=secret_pot",
        "access_token=ya29.secret_oauth_token",
        "refresh_token=1//secret_refresh",
    ]
    .join("\n");
    let scrubbed = redact_oauth_secrets(&redact_secrets(&sensitive));
    assert!(scrubbed.contains("safe status line"));
    for leak in [
        "top_secret_cookie",
        "deadbeef",
        "secret_pot",
        "secret_oauth_token",
        "secret_refresh",
    ] {
        assert!(
            !scrubbed.contains(leak),
            "secret `{leak}` leaked into redacted output: {scrubbed}"
        );
    }

    if shutdown_tx.send(()).is_err() {
        // Mock server already stopped.
    }
}

// ============================================================================
// 5. SELF-VERIFYING WORKSPACE LINT & OFFLINE-DEFAULT GATE
// ============================================================================

/// Reads a repo file with line endings normalized to LF. A Windows checkout
/// may use CRLF (Git for Windows' default `core.autocrlf=true`), and the
/// assertions below match multi-line fragments.
fn read_repo_file(path: &Path) -> String {
    fs::read_to_string(path).unwrap().replace("\r\n", "\n")
}

#[test]
fn workspace_lints_ci_and_offline_test_defaults_are_self_enforced() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));

    // Root Cargo.toml enforces workspace-wide Rust + Clippy lints
    let root_toml = read_repo_file(&root.join("Cargo.toml"));
    for required in [
        "[workspace.lints.rust]",
        "dead_code = \"deny\"",
        "unused_must_use = \"deny\"",
        "[workspace.lints.clippy]",
        "let_underscore_must_use = \"deny\"",
        "let_underscore_future = \"deny\"",
        "await_holding_lock = \"deny\"",
        "unwrap_used = \"deny\"",
        "expect_used = \"deny\"",
        "panic = \"deny\"",
        "[lints]\nworkspace = true",
    ] {
        assert!(
            root_toml.contains(required),
            "root Cargo.toml missing required lint config: {required}"
        );
    }

    // All workspace member crates inherit [lints] workspace = true
    for member in [
        "crates/contract/Cargo.toml",
        "crates/core/Cargo.toml",
        "crates/room-relay/Cargo.toml",
    ] {
        let content = read_repo_file(&root.join(member));
        assert!(
            content.contains("[lints]\nworkspace = true"),
            "{member} must inherit workspace lints"
        );
    }

    // clippy.toml exists with test-only allowances
    let clippy_toml = read_repo_file(&root.join("clippy.toml"));
    assert!(clippy_toml.contains("allow-unwrap-in-tests = true"));
    assert!(clippy_toml.contains("allow-expect-in-tests = true"));

    // CI enforces cargo clippy --workspace --all-targets -- -D warnings
    let ci = read_repo_file(&root.join(".github/workflows/ci.yml"));
    assert!(ci.contains("cargo clippy --workspace --all-targets -- -D warnings"));
    assert!(
        ci.contains("cargo nextest run --workspace") || ci.contains("cargo test --workspace"),
        "CI must run the whole workspace test suite"
    );

    // Every test in live_smoke.rs must be #[ignore]d so the CI suite makes 0 live calls
    let live_smoke = read_repo_file(&root.join("tests/live_smoke.rs"));
    let test_attrs = live_smoke
        .lines()
        .filter(|l| {
            let t = l.trim();
            t == "#[test]" || t == "#[tokio::test]"
        })
        .count();
    let ignore_attrs = live_smoke
        .lines()
        .filter(|l| l.trim() == "#[ignore]")
        .count();
    assert!(
        test_attrs > 0 && ignore_attrs >= test_attrs,
        "every live_smoke.rs test ({test_attrs}) must have #[ignore] (found {ignore_attrs})"
    );
}
