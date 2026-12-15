//! Deterministic, offline playback-flow stability harness.
//!
//! Millisecond-scale regression coverage for the failure modes that make
//! playback gap, skip, or stop:
//! - prefetched streams are promoted without a second provider round-trip
//! - duplicate end-of-track signals advance the queue exactly once
//! - transient native failures self-heal; persistent ones surface an error
//! - music and video playback never overlap
//!
//! Everything runs in-process against the real PlaybackController,
//! PlaybackFsm, and LoopbackProxy with zero network access.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use resonance_contract::{
    ArtistRef, AudioBackend, AudioCodec, CoreError, CoreResult, EventBus, HomeSection,
    LyricsDocument, LyricsProvider, MediaCommand, MusicProvider, NowPlayingMetadata, PlaybackError,
    PlayerState, Playlist, RepeatMode, SearchResults, SleepTimerState, SponsorBlockProvider,
    SponsorSegment, StreamInfo, Track,
};
use resonance_core::cache::{ChunkCache, SqliteCacheStore};
use resonance_core::playback::{AudioTelemetry, PlaybackController};
use resonance_core::proxy::LoopbackProxy;
use tempfile::tempdir;

fn mk_track(id: &str, duration_ms: u64) -> Track {
    Track {
        id: id.to_owned(),
        title: format!("Track {id}"),
        artists: vec![ArtistRef {
            id: None,
            name: "Stability Artist".to_owned(),
        }],
        album: None,
        duration_ms,
        artwork_url: None,
        is_explicit: false,
        is_liked: false,
        is_video: false,
    }
}

struct ProbeProvider {
    resolve_calls: AtomicUsize,
    next_expiry_unix_secs: AtomicU64,
    radio: Mutex<Vec<Track>>,
}

impl ProbeProvider {
    fn new() -> Self {
        Self {
            resolve_calls: AtomicUsize::new(0),
            next_expiry_unix_secs: AtomicU64::new(u64::MAX),
            radio: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl MusicProvider for ProbeProvider {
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

    async fn browse_collection(&self, browse_id: &str) -> CoreResult<Playlist> {
        Ok(Playlist {
            id: browse_id.to_owned(),
            title: "Stability".to_owned(),
            subtitle: None,
            artwork_url: None,
            tracks: Vec::new(),
        })
    }

    async fn liked_songs(&self) -> CoreResult<Vec<Track>> {
        Ok(Vec::new())
    }

    async fn autoplay_next(&self, _video_id: &str) -> CoreResult<Vec<Track>> {
        Ok(self.radio.lock().unwrap().clone())
    }

    async fn resolve_stream(&self, video_id: &str) -> CoreResult<StreamInfo> {
        self.resolve_calls.fetch_add(1, Ordering::SeqCst);
        Ok(StreamInfo {
            video_id: video_id.to_owned(),
            url: format!("http://127.0.0.1:1/upstream/{video_id}"),
            mime_type: "audio/webm".into(),
            itag: 251,
            codec: AudioCodec::Opus,
            bitrate_kbps: 160,
            content_length: 1_048_576,
            duration_ms: 100_000,
            loudness_db: None,
            expires_at_unix_secs: self.next_expiry_unix_secs.load(Ordering::SeqCst),
            resolved_by_client: "STABILITY_STUB".into(),
        })
    }

    async fn ytm_lyrics(&self, _video_id: &str) -> CoreResult<Option<LyricsDocument>> {
        Ok(None)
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

struct ProbeAudio {
    loaded_urls: Mutex<Vec<String>>,
    playing: AtomicBool,
    position_ms: AtomicU64,
    last_seek_ms: AtomicU64,
    load_attempts: AtomicUsize,
    fail_loads_remaining: AtomicUsize,
    block_next_load: AtomicBool,
    load_started: AtomicBool,
    load_gate: tokio::sync::Notify,
}

impl ProbeAudio {
    fn arc() -> Arc<Self> {
        Arc::new(Self {
            loaded_urls: Mutex::new(Vec::new()),
            playing: AtomicBool::new(false),
            position_ms: AtomicU64::new(0),
            last_seek_ms: AtomicU64::new(0),
            load_attempts: AtomicUsize::new(0),
            fail_loads_remaining: AtomicUsize::new(0),
            block_next_load: AtomicBool::new(false),
            load_started: AtomicBool::new(false),
            load_gate: tokio::sync::Notify::new(),
        })
    }
}

#[async_trait]
impl AudioBackend for ProbeAudio {
    async fn load_and_play(&self, url: &str, _meta: NowPlayingMetadata) -> CoreResult<()> {
        self.load_attempts.fetch_add(1, Ordering::SeqCst);
        if self.block_next_load.swap(false, Ordering::SeqCst) {
            self.load_started.store(true, Ordering::SeqCst);
            self.load_gate.notified().await;
        }
        let fail = self
            .fail_loads_remaining
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok();
        if fail {
            return Err(CoreError::Playback(PlaybackError::Decode(
                "injected decode failure".to_owned(),
            )));
        }
        self.loaded_urls.lock().unwrap().push(url.to_owned());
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

    async fn seek_ms(&self, position_ms: u64) -> CoreResult<()> {
        self.position_ms.store(position_ms, Ordering::SeqCst);
        self.last_seek_ms.store(position_ms, Ordering::SeqCst);
        Ok(())
    }

    async fn set_volume(&self, _volume: f32) -> CoreResult<()> {
        Ok(())
    }

    async fn position_ms(&self) -> u64 {
        self.position_ms.load(Ordering::SeqCst)
    }

    async fn update_now_playing(&self, _meta: NowPlayingMetadata, _playing: bool, _pos: u64) {}

    fn take_command_receiver(&self) -> Option<tokio::sync::mpsc::UnboundedReceiver<MediaCommand>> {
        None
    }
}

async fn make_controller(
    audio: Arc<ProbeAudio>,
) -> (
    tempfile::TempDir,
    Arc<ProbeProvider>,
    Arc<LoopbackProxy>,
    PlaybackController,
) {
    let dir = tempdir().unwrap();
    let cache = Arc::new(SqliteCacheStore::open(&dir.path().join("stability.db")).unwrap());
    let chunks = Arc::new(
        ChunkCache::new(&dir.path().join("chunks"), cache.clone(), 16 * 1024 * 1024).unwrap(),
    );
    let provider = Arc::new(ProbeProvider::new());
    let proxy = Arc::new(
        LoopbackProxy::start(provider.clone(), chunks)
            .await
            .unwrap(),
    );
    let controller = PlaybackController::new(
        provider.clone(),
        audio,
        cache,
        proxy.clone(),
        Arc::new(NoopLyrics),
        Arc::new(NoopSponsorBlock),
        EventBus::new(64),
    );
    (dir, provider, proxy, controller)
}

async fn current_id(controller: &PlaybackController) -> Option<String> {
    controller
        .snapshot()
        .await
        .current_track
        .map(|track| track.id)
}

async fn wait_until(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while !condition() {
        assert!(Instant::now() < deadline, "condition not met within 2s");
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

#[tokio::test]
async fn prefetched_stream_is_promoted_without_a_second_resolve() {
    let audio = ProbeAudio::arc();
    let (_dir, provider, proxy, controller) = make_controller(audio).await;

    let tracks = vec![
        mk_track("flow-1", 100_000),
        mk_track("flow-2", 100_000),
        mk_track("flow-3", 100_000),
    ];
    controller.play_tracks(tracks, 0).await.unwrap();
    assert_eq!(controller.current_generation(), 1);
    assert_eq!(provider.resolve_calls.load(Ordering::SeqCst), 1);

    // 50% on the first track resolves the next stream into the proxy slot.
    controller
        .handle_audio_telemetry(AudioTelemetry::Progress {
            generation: 1,
            position_ms: 50_000,
            duration_ms: Some(100_000),
        })
        .await
        .unwrap();
    wait_until(|| proxy.registered_stream("flow-2").is_some()).await;
    assert_eq!(provider.resolve_calls.load(Ordering::SeqCst), 2);

    // Track change promotes that stream instead of resolving it again.
    controller.on_track_ended_for_generation(1).await.unwrap();
    assert_eq!(controller.current_generation(), 2);
    assert_eq!(current_id(&controller).await.as_deref(), Some("flow-2"));
    assert_eq!(provider.resolve_calls.load(Ordering::SeqCst), 2);

    // 50% on track two resolves flow-3 once...
    controller
        .handle_audio_telemetry(AudioTelemetry::Progress {
            generation: 2,
            position_ms: 50_000,
            duration_ms: Some(100_000),
        })
        .await
        .unwrap();
    wait_until(|| proxy.registered_stream("flow-3").is_some()).await;
    assert_eq!(provider.resolve_calls.load(Ordering::SeqCst), 3);

    // ...and the 75% warm-up reuses it instead of resolving a fourth time.
    controller
        .handle_audio_telemetry(AudioTelemetry::Progress {
            generation: 2,
            position_ms: 75_000,
            duration_ms: Some(100_000),
        })
        .await
        .unwrap();
    assert_eq!(
        controller.prewarmed_next_video_id().await.as_deref(),
        Some("flow-3")
    );
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(provider.resolve_calls.load(Ordering::SeqCst), 3);

    // The warmed next track still promotes without another resolve.
    controller.on_track_ended_for_generation(2).await.unwrap();
    assert_eq!(current_id(&controller).await.as_deref(), Some("flow-3"));
    assert_eq!(provider.resolve_calls.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn duplicate_end_signals_advance_exactly_once() {
    let audio = ProbeAudio::arc();
    let (_dir, _provider, _proxy, controller) = make_controller(audio).await;
    let tracks = vec![
        mk_track("end-1", 100_000),
        mk_track("end-2", 100_000),
        mk_track("end-3", 100_000),
    ];
    controller.play_tracks(tracks, 0).await.unwrap();

    let first_generation = controller.current_generation();
    controller
        .on_track_ended_for_generation(first_generation)
        .await
        .unwrap();
    let second_generation = controller.current_generation();
    assert!(second_generation > first_generation);
    assert_eq!(current_id(&controller).await.as_deref(), Some("end-2"));

    // A second delivery of the same completion must be a no-op.
    controller
        .on_track_ended_for_generation(first_generation)
        .await
        .unwrap();
    assert_eq!(controller.current_generation(), second_generation);
    assert_eq!(current_id(&controller).await.as_deref(), Some("end-2"));

    // Watchdog completion followed by stale Ended telemetry: still one advance.
    // The FSM watchdog fires one second past the duration as a safety margin.
    controller
        .handle_audio_telemetry(AudioTelemetry::Progress {
            generation: second_generation,
            position_ms: 101_000,
            duration_ms: Some(100_000),
        })
        .await
        .unwrap();
    let third_generation = controller.current_generation();
    assert_eq!(current_id(&controller).await.as_deref(), Some("end-3"));
    controller
        .handle_audio_telemetry(AudioTelemetry::Ended {
            generation: second_generation,
        })
        .await
        .unwrap();
    assert_eq!(controller.current_generation(), third_generation);
    assert_eq!(current_id(&controller).await.as_deref(), Some("end-3"));
}

#[tokio::test]
async fn stale_end_of_track_cannot_skip_the_new_track() {
    let audio = ProbeAudio::arc();
    let (_dir, _provider, _proxy, controller) = make_controller(audio).await;
    let tracks = vec![
        mk_track("stale-1", 100_000),
        mk_track("stale-2", 100_000),
        mk_track("stale-3", 100_000),
    ];
    controller.play_tracks(tracks, 0).await.unwrap();

    let skipped_generation = controller.current_generation();
    controller.next().await.unwrap();
    let active_generation = controller.current_generation();
    assert!(active_generation > skipped_generation);
    assert_eq!(current_id(&controller).await.as_deref(), Some("stale-2"));

    // The skipped track's completion arrives late and was never claimed.
    controller
        .on_track_ended_for_generation(skipped_generation)
        .await
        .unwrap();
    assert_eq!(controller.current_generation(), active_generation);
    assert_eq!(current_id(&controller).await.as_deref(), Some("stale-2"));
}

#[tokio::test]
async fn transient_failures_self_heal_and_persistent_failures_surface() {
    let audio = ProbeAudio::arc();
    let (_dir, _provider, _proxy, controller) = make_controller(audio.clone()).await;
    let track = mk_track("recover-1", 100_000);

    // A one-shot native load failure is retried transparently.
    audio.fail_loads_remaining.store(1, Ordering::SeqCst);
    controller.play_track(track.clone()).await.unwrap();
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
    assert_eq!(audio.load_attempts.load(Ordering::SeqCst), 2);

    // Load + retry failing surfaces an error instead of pretending to play.
    audio.fail_loads_remaining.store(2, Ordering::SeqCst);
    let err = controller.play_track(track.clone()).await.unwrap_err();
    assert!(matches!(err, CoreError::Playback(PlaybackError::Decode(_))));
    assert!(matches!(
        controller.snapshot().await.state,
        PlayerState::Error(_)
    ));
    controller.play_track(track.clone()).await.unwrap();
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);

    // A mid-playback decoder failure reloads at the last known position.
    let generation = controller.current_generation();
    controller
        .handle_audio_telemetry(AudioTelemetry::Progress {
            generation,
            position_ms: 42_000,
            duration_ms: Some(100_000),
        })
        .await
        .unwrap();
    audio.last_seek_ms.store(0, Ordering::SeqCst);
    controller
        .handle_audio_telemetry(AudioTelemetry::Failed {
            generation,
            message: "native decoder stall".to_owned(),
        })
        .await
        .unwrap();
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
    assert_eq!(audio.last_seek_ms.load(Ordering::SeqCst), 42_000);
    let recovered_generation = controller.current_generation();
    assert!(recovered_generation > generation);

    // Two more consecutive failures exhaust the recovery budget.
    controller
        .handle_audio_telemetry(AudioTelemetry::Failed {
            generation: recovered_generation,
            message: "native decoder stall".to_owned(),
        })
        .await
        .unwrap();
    let last_generation = controller.current_generation();
    controller
        .handle_audio_telemetry(AudioTelemetry::Failed {
            generation: last_generation,
            message: "native decoder stall".to_owned(),
        })
        .await
        .unwrap();
    assert!(matches!(
        controller.snapshot().await.state,
        PlayerState::Error(_)
    ));
}

#[tokio::test]
async fn play_after_persistent_failure_reloads_instead_of_going_silent() {
    let audio = ProbeAudio::arc();
    let (_dir, _provider, _proxy, controller) = make_controller(audio.clone()).await;
    let track = mk_track("resume-error", 100_000);

    audio.fail_loads_remaining.store(2, Ordering::SeqCst);
    assert!(controller.play_track(track).await.is_err());
    assert!(matches!(
        controller.snapshot().await.state,
        PlayerState::Error(_)
    ));

    // Pressing play must rebuild the stream, not resume a dead surface.
    controller
        .handle_media_command(MediaCommand::Play)
        .await
        .unwrap();
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
    assert!(audio.playing.load(Ordering::SeqCst));
    assert_eq!(audio.load_attempts.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn failure_reported_while_paused_does_not_resume_audio() {
    let audio = ProbeAudio::arc();
    let (_dir, _provider, _proxy, controller) = make_controller(audio.clone()).await;
    controller
        .play_track(mk_track("paused-failure", 100_000))
        .await
        .unwrap();
    let generation = controller.current_generation();
    controller
        .handle_audio_telemetry(AudioTelemetry::Progress {
            generation,
            position_ms: 30_000,
            duration_ms: Some(100_000),
        })
        .await
        .unwrap();
    controller.pause().await.unwrap();
    let attempts = audio.load_attempts.load(Ordering::SeqCst);

    controller
        .handle_audio_telemetry(AudioTelemetry::Failed {
            generation,
            message: "decoder stall while paused".to_owned(),
        })
        .await
        .unwrap();

    assert_eq!(controller.snapshot().await.state, PlayerState::Paused);
    assert_eq!(audio.load_attempts.load(Ordering::SeqCst), attempts);
    assert!(!audio.playing.load(Ordering::SeqCst));
}

#[tokio::test]
async fn rapid_transport_storm_never_corrupts_playback_state() {
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            self.0 >> 33
        }
    }

    let audio = ProbeAudio::arc();
    let (_dir, _provider, _proxy, controller) = make_controller(audio.clone()).await;
    let seed: Vec<Track> = (0..5)
        .map(|i| mk_track(&format!("storm-{i}"), 100_000))
        .collect();
    controller.play_tracks(seed.clone(), 0).await.unwrap();

    let mut rng = Lcg(0x5EED_5EED);
    for step in 0..300 {
        let queue_len = controller.snapshot().await.queue.items.len();
        match rng.next() % 15 {
            0 => {
                let start = (rng.next() as usize) % seed.len();
                controller.play_tracks(seed.clone(), start).await.unwrap();
            }
            1 if queue_len > 0 => controller.next().await.unwrap(),
            2 if queue_len > 0 => controller.previous().await.unwrap(),
            3 => controller.toggle_play_pause().await.unwrap(),
            4 => controller.pause().await.unwrap(),
            5 => controller.resume().await.unwrap(),
            6 => controller.seek_ms(rng.next() % 150_000).await.unwrap(),
            7 => controller.cycle_repeat().await,
            8 => controller.toggle_shuffle().await,
            9 if queue_len > 0 => {
                let index = (rng.next() as usize) % queue_len;
                controller.jump_to_queue_index(index).await.unwrap();
            }
            10 if queue_len > 0 => {
                let index = (rng.next() as usize) % queue_len;
                controller.remove_from_queue(index).await.unwrap();
            }
            11 if queue_len > 1 => {
                let from = (rng.next() as usize) % queue_len;
                let to = (rng.next() as usize) % queue_len;
                controller.reorder_queue(from, to).await.unwrap();
            }
            12 => {
                let generation = controller.current_generation();
                controller
                    .handle_audio_telemetry(AudioTelemetry::Ended { generation })
                    .await
                    .unwrap();
            }
            13 => {
                let generation = controller.current_generation();
                controller
                    .handle_audio_telemetry(AudioTelemetry::Progress {
                        generation,
                        position_ms: rng.next() % 150_000,
                        duration_ms: Some(100_000),
                    })
                    .await
                    .unwrap();
            }
            14 => {
                let generation = controller.current_generation();
                if generation > 1 {
                    controller
                        .handle_audio_telemetry(AudioTelemetry::Ended {
                            generation: generation - 1,
                        })
                        .await
                        .unwrap();
                }
            }
            _ => {}
        }

        let snapshot = controller.snapshot().await;
        assert!(
            !matches!(&snapshot.state, PlayerState::Error(_)),
            "step {step}: transport action surfaced an error: {:?}",
            snapshot.state
        );
        match &snapshot.state {
            PlayerState::Playing => assert!(
                audio.playing.load(Ordering::SeqCst),
                "step {step}: state is Playing but the native backend is paused"
            ),
            PlayerState::Paused | PlayerState::Idle => assert!(
                !audio.playing.load(Ordering::SeqCst),
                "step {step}: state is {:?} but the native backend is playing",
                snapshot.state
            ),
            _ => {}
        }
        if let (Some(track), Some(index)) = (&snapshot.current_track, snapshot.queue.current_index)
        {
            assert_eq!(
                snapshot.queue.items[index].id, track.id,
                "step {step}: current track diverged from queue cursor"
            );
        }
    }
}
#[tokio::test]
async fn ended_signal_while_paused_does_not_start_the_next_track() {
    let audio = ProbeAudio::arc();
    let (_dir, _provider, _proxy, controller) = make_controller(audio.clone()).await;
    let tracks = vec![
        mk_track("pause-end-1", 100_000),
        mk_track("pause-end-2", 100_000),
    ];
    controller.play_tracks(tracks, 0).await.unwrap();
    let generation = controller.current_generation();
    controller
        .handle_audio_telemetry(AudioTelemetry::Progress {
            generation,
            position_ms: 99_500,
            duration_ms: Some(100_000),
        })
        .await
        .unwrap();
    controller.pause().await.unwrap();

    // The decoder can finish the buffer just after the user pauses. That must
    // not auto-advance and start the next track.
    controller
        .handle_audio_telemetry(AudioTelemetry::Ended { generation })
        .await
        .unwrap();

    assert_eq!(controller.snapshot().await.state, PlayerState::Paused);
    assert_eq!(
        current_id(&controller).await.as_deref(),
        Some("pause-end-1")
    );
    assert!(!audio.playing.load(Ordering::SeqCst));
}

#[tokio::test]
async fn pausing_during_a_failing_load_stays_paused() {
    let audio = ProbeAudio::arc();
    let (_dir, _provider, _proxy, controller) = make_controller(audio.clone()).await;
    let controller = Arc::new(controller);

    audio.block_next_load.store(true, Ordering::SeqCst);
    audio.fail_loads_remaining.store(1, Ordering::SeqCst);
    let playing = {
        let controller = Arc::clone(&controller);
        tokio::spawn(async move { controller.play_track(mk_track("slow-fail", 100_000)).await })
    };
    wait_until(|| audio.load_started.load(Ordering::SeqCst)).await;

    controller.pause().await.unwrap();
    audio.load_gate.notify_one();

    let result = playing.await.unwrap();
    assert!(
        result.is_ok(),
        "a user pause must not surface the load failure as an error"
    );
    assert_eq!(controller.snapshot().await.state, PlayerState::Paused);
    assert!(!audio.playing.load(Ordering::SeqCst));
}

#[tokio::test]
async fn concurrent_end_signals_advance_exactly_once() {
    let audio = ProbeAudio::arc();
    let (_dir, _provider, _proxy, controller) = make_controller(audio).await;
    let tracks = vec![
        mk_track("conc-1", 100_000),
        mk_track("conc-2", 100_000),
        mk_track("conc-3", 100_000),
    ];
    controller.play_tracks(tracks, 0).await.unwrap();
    let generation = controller.current_generation();

    let (first, second) = tokio::join!(
        controller.on_track_ended_for_generation(generation),
        controller.on_track_ended_for_generation(generation),
    );
    first.unwrap();
    second.unwrap();

    assert_eq!(controller.current_generation(), generation + 1);
    assert_eq!(current_id(&controller).await.as_deref(), Some("conc-2"));
}

#[tokio::test]
async fn expiring_prefetch_is_resolved_again_instead_of_promoted() {
    let audio = ProbeAudio::arc();
    let (_dir, provider, _proxy, controller) = make_controller(audio).await;
    let tracks = vec![mk_track("exp-1", 100_000), mk_track("exp-2", 100_000)];
    controller.play_tracks(tracks, 0).await.unwrap();
    assert_eq!(provider.resolve_calls.load(Ordering::SeqCst), 1);

    // The prefetched next stream expires within the promotion safety margin.
    let soon = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 10;
    provider.next_expiry_unix_secs.store(soon, Ordering::SeqCst);
    controller
        .handle_audio_telemetry(AudioTelemetry::Progress {
            generation: 1,
            position_ms: 50_000,
            duration_ms: Some(100_000),
        })
        .await
        .unwrap();
    wait_until(|| provider.resolve_calls.load(Ordering::SeqCst) == 2).await;

    controller.on_track_ended_for_generation(1).await.unwrap();
    assert_eq!(current_id(&controller).await.as_deref(), Some("exp-2"));
    assert_eq!(provider.resolve_calls.load(Ordering::SeqCst), 3);
}
#[tokio::test]
async fn end_of_track_sleep_timer_pauses_without_advancing() {
    let audio = ProbeAudio::arc();
    let (_dir, _provider, _proxy, controller) = make_controller(audio.clone()).await;
    let tracks = vec![mk_track("sleep-1", 100_000), mk_track("sleep-2", 100_000)];
    controller.play_tracks(tracks, 0).await.unwrap();
    controller
        .set_sleep_timer(SleepTimerState::EndOfTrack)
        .await;
    let generation = controller.current_generation();

    controller
        .on_track_ended_for_generation(generation)
        .await
        .unwrap();

    assert_eq!(controller.snapshot().await.state, PlayerState::Paused);
    assert_eq!(current_id(&controller).await.as_deref(), Some("sleep-1"));
    assert_eq!(controller.current_generation(), generation);
    assert_eq!(controller.sleep_timer().await, SleepTimerState::Off);
    assert!(!audio.playing.load(Ordering::SeqCst));
}

#[tokio::test]
async fn repeat_one_replays_the_same_track_and_keeps_playing() {
    let audio = ProbeAudio::arc();
    let (_dir, _provider, _proxy, controller) = make_controller(audio.clone()).await;
    let tracks = vec![mk_track("one-1", 100_000), mk_track("one-2", 100_000)];
    controller.play_tracks(tracks, 0).await.unwrap();
    controller.set_repeat_mode(RepeatMode::One).await;
    let generation = controller.current_generation();

    controller
        .on_track_ended_for_generation(generation)
        .await
        .unwrap();

    assert_eq!(current_id(&controller).await.as_deref(), Some("one-1"));
    assert!(controller.current_generation() > generation);
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
    assert!(audio.playing.load(Ordering::SeqCst));
}

#[tokio::test]
async fn autoplay_radio_extends_the_queue_instead_of_stopping() {
    let audio = ProbeAudio::arc();
    let (_dir, provider, _proxy, controller) = make_controller(audio.clone()).await;
    controller
        .play_track(mk_track("radio-seed", 100_000))
        .await
        .unwrap();
    controller.set_autoplay_radio(true).await;
    *provider.radio.lock().unwrap() =
        vec![mk_track("radio-a", 100_000), mk_track("radio-b", 100_000)];

    controller.on_track_ended().await.unwrap();

    assert_eq!(current_id(&controller).await.as_deref(), Some("radio-a"));
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
    assert_eq!(controller.snapshot().await.queue.items.len(), 3);
    assert!(audio.playing.load(Ordering::SeqCst));
}

#[tokio::test]
async fn transient_focus_loss_during_load_pauses_and_resumes_after_gain() {
    let audio = ProbeAudio::arc();
    let (_dir, _provider, _proxy, controller) = make_controller(audio.clone()).await;
    let controller = Arc::new(controller);

    audio.block_next_load.store(true, Ordering::SeqCst);
    let playing = {
        let controller = Arc::clone(&controller);
        tokio::spawn(async move { controller.play_track(mk_track("focus-load", 100_000)).await })
    };
    wait_until(|| audio.load_started.load(Ordering::SeqCst)).await;

    // The OS takes audio focus while the track is still loading. The load must
    // not start playing when it completes.
    controller
        .handle_media_command(MediaCommand::AudioFocusLostTransient)
        .await
        .unwrap();
    assert!(controller.will_resume_on_audio_focus_gain().await);
    assert_eq!(controller.snapshot().await.state, PlayerState::Paused);

    audio.load_gate.notify_one();
    playing.await.unwrap().unwrap();
    assert_eq!(controller.snapshot().await.state, PlayerState::Paused);
    assert!(!audio.playing.load(Ordering::SeqCst));

    // Regaining focus resumes and rebuilds the aborted surface.
    controller
        .handle_media_command(MediaCommand::AudioFocusGained)
        .await
        .unwrap();
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
    assert!(audio.playing.load(Ordering::SeqCst));
    // The completed load was kept paused, so regaining focus just plays it.
    assert_eq!(audio.load_attempts.load(Ordering::SeqCst), 1);
}

#[test]
fn opening_a_video_pauses_music() -> Result<(), String> {
    use nsh_engine::{EngineConfig, Points, Root, Size};
    use nsh_testing::Headless;

    resonance::store::enable_fixture_mode(true);
    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(390.0), Points(844.0)),
        ..EngineConfig::new(Root::of::<resonance::App>())
    })
    .expect("headless engine starts cleanly");

    app.wait_for("Listen again")?;
    app.press("Nocturne Telemetry")?;
    app.wait_for("Play")?;
    app.press("Play")?;
    // Music is playing: its transport now offers Pause.
    app.wait_for("label:Pause")?;

    // Switch to Video mode and open the first video card.
    app.press("id:mode-switch-video")?;
    app.wait_for("id:mode-switch-music")?;
    let video_title = {
        app.screen()
            .texts()
            .into_iter()
            .find(|text| text.contains("Inside Embedded libmpv"))
            .map(str::to_owned)
    }
    .ok_or_else(|| "video home did not render the fixture video".to_owned())?;
    app.press(&format!("{video_title} >> nth=0"))?;
    app.wait_for("id:screen-video-watch")?;

    // Back in music, the transport must offer Play (video opening paused it).
    app.press("id:mode-switch-music")?;
    app.press("id:mini-player-open")?;
    app.wait_for("label:Play")?;
    Ok(())
}
