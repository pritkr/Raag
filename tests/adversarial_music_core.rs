//! Adversarial QA for the music playback core (PlaybackController,
//! QueueManager, PlaybackFsm). Offline, deterministic, in-process probes.
//! Failing tests here are confirmed bugs (see target/adversarial/music_core.md).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use resonance_contract::{
    ArtistRef, AudioBackend, AudioCodec, CoreError, CoreResult, EventBus, HomeSection,
    LyricsDocument, LyricsProvider, MusicProvider, NowPlayingMetadata, PlayerState, Playlist,
    RepeatMode, SearchResults, SleepTimerState, SponsorBlockProvider, SponsorSegment, StreamInfo,
    Track,
};
use resonance_core::cache::{ChunkCache, SqliteCacheStore};
use resonance_core::playback::{
    AudioTelemetry as TelemetryAlias, PlaybackController, QueueManager,
};
use resonance_core::proxy::LoopbackProxy;
use tempfile::tempdir;

fn mk_track(id: &str, duration_ms: u64) -> Track {
    Track {
        id: id.to_owned(),
        title: format!("Track {id}"),
        artists: vec![ArtistRef {
            id: None,
            name: "Adv Artist".to_owned(),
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
    radio: Mutex<Vec<Track>>,
    block_next_radio: AtomicBool,
    radio_started: AtomicBool,
    radio_gate: tokio::sync::Notify,
}

impl ProbeProvider {
    fn new() -> Self {
        Self {
            resolve_calls: AtomicUsize::new(0),
            radio: Mutex::new(Vec::new()),
            block_next_radio: AtomicBool::new(false),
            radio_started: AtomicBool::new(false),
            radio_gate: tokio::sync::Notify::new(),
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
            title: "Adv".to_owned(),
            subtitle: None,
            artwork_url: None,
            tracks: Vec::new(),
        })
    }
    async fn liked_songs(&self) -> CoreResult<Vec<Track>> {
        Ok(Vec::new())
    }
    async fn autoplay_next(&self, _video_id: &str) -> CoreResult<Vec<Track>> {
        if self.block_next_radio.swap(false, Ordering::SeqCst) {
            self.radio_started.store(true, Ordering::SeqCst);
            self.radio_gate.notified().await;
        }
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
            expires_at_unix_secs: u64::MAX,
            resolved_by_client: "ADV_STUB".into(),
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

struct ProbeSponsor {
    segments: Mutex<Vec<SponsorSegment>>,
}
#[async_trait]
impl SponsorBlockProvider for ProbeSponsor {
    async fn fetch_segments(&self, _video_id: &str) -> CoreResult<Vec<SponsorSegment>> {
        Ok(self.segments.lock().unwrap().clone())
    }
}

struct ProbeAudio {
    loaded_urls: Mutex<Vec<String>>,
    playing: AtomicBool,
    position_ms: AtomicU64,
    last_seek_ms: AtomicU64,
    seek_calls: AtomicUsize,
    load_attempts: AtomicUsize,
    fail_loads_remaining: AtomicUsize,
    block_next_load: AtomicBool,
    load_started: AtomicBool,
    load_gate: tokio::sync::Notify,
    volume: Mutex<f32>,
}

impl ProbeAudio {
    fn arc() -> Arc<Self> {
        Arc::new(Self {
            loaded_urls: Mutex::new(Vec::new()),
            playing: AtomicBool::new(false),
            position_ms: AtomicU64::new(0),
            last_seek_ms: AtomicU64::new(0),
            seek_calls: AtomicUsize::new(0),
            load_attempts: AtomicUsize::new(0),
            fail_loads_remaining: AtomicUsize::new(0),
            block_next_load: AtomicBool::new(false),
            load_started: AtomicBool::new(false),
            load_gate: tokio::sync::Notify::new(),
            volume: Mutex::new(1.0),
        })
    }
    fn volume(&self) -> f32 {
        *self.volume.lock().unwrap()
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
            return Err(CoreError::Playback(
                resonance_contract::PlaybackError::Decode("injected decode failure".to_owned()),
            ));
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
        self.seek_calls.fetch_add(1, Ordering::SeqCst);
        self.position_ms.store(position_ms, Ordering::SeqCst);
        self.last_seek_ms.store(position_ms, Ordering::SeqCst);
        Ok(())
    }
    async fn set_volume(&self, volume: f32) -> CoreResult<()> {
        *self.volume.lock().unwrap() = volume;
        Ok(())
    }
    async fn position_ms(&self) -> u64 {
        self.position_ms.load(Ordering::SeqCst)
    }
    async fn update_now_playing(&self, _meta: NowPlayingMetadata, _playing: bool, _pos: u64) {}
    fn take_command_receiver(
        &self,
    ) -> Option<tokio::sync::mpsc::UnboundedReceiver<resonance_contract::MediaCommand>> {
        None
    }
}

async fn make_controller(
    audio: Arc<ProbeAudio>,
) -> (tempfile::TempDir, Arc<ProbeProvider>, PlaybackController) {
    make_controller_with_sponsor(audio, Vec::new()).await
}

async fn make_controller_with_sponsor(
    audio: Arc<ProbeAudio>,
    segments: Vec<SponsorSegment>,
) -> (tempfile::TempDir, Arc<ProbeProvider>, PlaybackController) {
    let dir = tempdir().unwrap();
    let cache = Arc::new(SqliteCacheStore::open(&dir.path().join("adv.db")).unwrap());
    let chunks = Arc::new(
        ChunkCache::new(&dir.path().join("chunks"), cache.clone(), 16 * 1024 * 1024).unwrap(),
    );
    let provider = Arc::new(ProbeProvider::new());
    let proxy = Arc::new(
        LoopbackProxy::start(provider.clone(), chunks)
            .await
            .unwrap(),
    );
    let sponsor = Arc::new(ProbeSponsor {
        segments: Mutex::new(segments),
    });
    let controller = PlaybackController::new(
        provider.clone(),
        audio,
        cache,
        proxy,
        Arc::new(NoopLyrics),
        sponsor,
        EventBus::new(64),
    );
    (dir, provider, controller)
}

async fn current_id(controller: &PlaybackController) -> Option<String> {
    controller.snapshot().await.current_track.map(|t| t.id)
}

async fn wait_until(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while !condition() {
        assert!(Instant::now() < deadline, "condition not met within 2s");
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

async fn must<T>(label: &str, fut: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(2), fut)
        .await
        .unwrap_or_else(|_| panic!("{label} hung >2s"))
}

// ---------- Confirmed-bug attacks ----------

#[tokio::test]
async fn ended_while_buffering_does_not_advance() {
    let audio = ProbeAudio::arc();
    let (_d, _p, controller) = make_controller(audio.clone()).await;
    let controller = Arc::new(controller);
    audio.block_next_load.store(true, Ordering::SeqCst);
    let playing = {
        let c = Arc::clone(&controller);
        tokio::spawn(async move {
            c.play_tracks(
                vec![mk_track("buf-1", 100_000), mk_track("buf-2", 100_000)],
                0,
            )
            .await
        })
    };
    wait_until(|| audio.load_started.load(Ordering::SeqCst)).await;
    let cur_gen = controller.current_generation();
    assert_eq!(controller.snapshot().await.state, PlayerState::Buffering);
    let ended = {
        let c = Arc::clone(&controller);
        tokio::spawn(async move { c.on_track_ended_for_generation(cur_gen).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    audio.load_gate.notify_one();
    must("ended task", ended).await.unwrap().unwrap();
    must("play task", playing).await.unwrap().unwrap();
    assert_eq!(
        current_id(&controller).await.as_deref(),
        Some("buf-1"),
        "Ended during Buffering must not skip the still-loading track"
    );
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
}

#[tokio::test]
async fn failed_budget_not_reset_by_progress_without_advance() {
    let audio = ProbeAudio::arc();
    let (_d, _p, controller) = make_controller(audio).await;
    controller
        .play_track(mk_track("budget-1", 100_000))
        .await
        .unwrap();
    let cur_gen = controller.current_generation();
    controller
        .handle_audio_telemetry(TelemetryAlias::Progress {
            generation: cur_gen,
            position_ms: 42_000,
            duration_ms: Some(100_000),
        })
        .await
        .unwrap();
    // Three failures at the same position, each followed by a zero-advance Progress tick.
    for _ in 0..3 {
        let g = controller.current_generation();
        controller
            .handle_audio_telemetry(TelemetryAlias::Failed {
                generation: g,
                message: "stall".into(),
            })
            .await
            .unwrap();
        let g2 = controller.current_generation();
        controller
            .handle_audio_telemetry(TelemetryAlias::Progress {
                generation: g2,
                position_ms: 42_000,
                duration_ms: Some(100_000),
            })
            .await
            .unwrap();
    }
    let g = controller.current_generation();
    controller
        .handle_audio_telemetry(TelemetryAlias::Failed {
            generation: g,
            message: "stall".into(),
        })
        .await
        .unwrap();
    assert!(
        matches!(controller.snapshot().await.state, PlayerState::Error(_)),
        "zero-advance Progress must not reset the recovery budget forever; state={:?}",
        controller.snapshot().await.state
    );
}

#[tokio::test]
async fn clear_queue_during_blocked_load_returns_promptly() {
    let audio = ProbeAudio::arc();
    let (_d, _p, controller) = make_controller(audio.clone()).await;
    let controller = Arc::new(controller);
    audio.block_next_load.store(true, Ordering::SeqCst);
    let playing = {
        let c = Arc::clone(&controller);
        tokio::spawn(async move { c.play_track(mk_track("clear-1", 100_000)).await })
    };
    wait_until(|| audio.load_started.load(Ordering::SeqCst)).await;
    let clear = tokio::time::timeout(Duration::from_millis(600), controller.clear_queue()).await;
    audio.load_gate.notify_one();
    let _ = must("play task", playing).await.unwrap();
    assert!(
        clear.is_ok(),
        "clear_queue hung on load_lock while a load was blocked"
    );
    assert_eq!(controller.snapshot().await.state, PlayerState::Idle);
    assert_eq!(current_id(&controller).await, None);
    assert!(!audio.playing.load(Ordering::SeqCst));
}

#[tokio::test]
async fn remove_current_during_blocked_load_returns_promptly() {
    let audio = ProbeAudio::arc();
    let (_d, _p, controller) = make_controller(audio.clone()).await;
    let controller = Arc::new(controller);
    audio.block_next_load.store(true, Ordering::SeqCst);
    let playing = {
        let c = Arc::clone(&controller);
        tokio::spawn(async move {
            c.play_tracks(
                vec![mk_track("rem-1", 100_000), mk_track("rem-2", 100_000)],
                0,
            )
            .await
        })
    };
    wait_until(|| audio.load_started.load(Ordering::SeqCst)).await;
    let remove =
        tokio::time::timeout(Duration::from_millis(600), controller.remove_from_queue(0)).await;
    audio.load_gate.notify_one();
    let _ = must("play task", playing).await.unwrap();
    assert!(
        remove.is_ok(),
        "remove_from_queue(current) hung on load_lock while a load was blocked"
    );
    assert_eq!(current_id(&controller).await.as_deref(), Some("rem-2"));
}

#[tokio::test]
async fn sleep_timer_cancel_mid_fade_restores_volume() {
    let audio = ProbeAudio::arc();
    let (_d, _p, controller) = make_controller(audio.clone()).await;
    controller
        .play_track(mk_track("fade-1", 100_000))
        .await
        .unwrap();
    controller.set_volume(0.9).await.unwrap();
    assert!((audio.volume() - 0.9).abs() < 1e-6);
    controller
        .set_sleep_timer(SleepTimerState::Countdown { remaining_secs: 5 })
        .await;
    controller.tick_sleep_timer(3).await.unwrap();
    assert!(
        audio.volume() < 0.9,
        "fade should attenuate, vol={}",
        audio.volume()
    );
    controller.set_sleep_timer(SleepTimerState::Off).await;
    assert!(
        (audio.volume() - 0.9).abs() < 1e-6,
        "canceling sleep timer mid-fade must restore volume, vol={}",
        audio.volume()
    );
}

#[tokio::test]
async fn seek_without_track_is_noop() {
    let audio = ProbeAudio::arc();
    let (_d, _p, controller) = make_controller(audio.clone()).await;
    controller.seek_ms(5_000).await.unwrap();
    let snap = controller.snapshot().await;
    assert_eq!(
        snap.position_ms, 0,
        "seek with no track must not invent a position"
    );
    assert_eq!(snap.queue.resume_position_ms, 0);
    assert_eq!(
        audio.seek_calls.load(Ordering::SeqCst),
        0,
        "seek with no track must not reach the backend"
    );
    assert_eq!(snap.state, PlayerState::Idle);
}

#[tokio::test]
async fn state_changed_telemetry_while_paused_does_not_undo_pause() {
    let audio = ProbeAudio::arc();
    let (_d, _p, controller) = make_controller(audio.clone()).await;
    controller
        .play_track(mk_track("sc-1", 100_000))
        .await
        .unwrap();
    let cur_gen = controller.current_generation();
    controller.pause().await.unwrap();
    controller
        .handle_audio_telemetry(TelemetryAlias::StateChanged {
            generation: cur_gen,
            state: PlayerState::Playing,
        })
        .await
        .unwrap();
    assert_eq!(
        controller.snapshot().await.state,
        PlayerState::Paused,
        "late Playing telemetry must not undo a user pause"
    );
    assert!(!audio.playing.load(Ordering::SeqCst));
}

#[tokio::test]
async fn progress_while_paused_does_not_sponsor_skip() {
    let audio = ProbeAudio::arc();
    let seg = SponsorSegment {
        start_secs: 10.0,
        end_secs: 25.0,
        video_duration_secs: 100.0,
    };
    let (_d, _p, controller) = make_controller_with_sponsor(audio.clone(), vec![seg]).await;
    controller
        .play_track(mk_track("spon-1", 100_000))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;
    controller.pause().await.unwrap();
    let seeks_before = audio.seek_calls.load(Ordering::SeqCst);
    let cur_gen = controller.current_generation();
    controller
        .handle_audio_telemetry(TelemetryAlias::Progress {
            generation: cur_gen,
            position_ms: 12_000,
            duration_ms: Some(100_000),
        })
        .await
        .unwrap();
    assert_eq!(
        audio.seek_calls.load(Ordering::SeqCst),
        seeks_before,
        "Progress while paused must not trigger a SponsorBlock seek"
    );
    assert_eq!(controller.snapshot().await.state, PlayerState::Paused);
}

// ---------- Attacks expected to hold ----------

#[tokio::test]
async fn next_at_end_repeat_none_pauses_on_last_track() {
    let audio = ProbeAudio::arc();
    let (_d, _p, controller) = make_controller(audio).await;
    controller
        .play_tracks(vec![mk_track("n1", 100_000), mk_track("n2", 100_000)], 1)
        .await
        .unwrap();
    controller.next().await.unwrap();
    assert_eq!(current_id(&controller).await.as_deref(), Some("n2"));
    assert_eq!(controller.snapshot().await.state, PlayerState::Paused);
}

#[tokio::test]
async fn repeat_all_wraps_at_end_and_repeat_one_single_replays() {
    let audio = ProbeAudio::arc();
    let (_d, _p, controller) = make_controller(audio).await;
    controller
        .play_tracks(vec![mk_track("ra1", 100_000), mk_track("ra2", 100_000)], 1)
        .await
        .unwrap();
    controller.set_repeat_mode(RepeatMode::All).await;
    controller.next().await.unwrap();
    assert_eq!(current_id(&controller).await.as_deref(), Some("ra1"));
    let (_d2, _p2, c2) = make_controller(ProbeAudio::arc()).await;
    c2.play_track(mk_track("ro1", 100_000)).await.unwrap();
    c2.set_repeat_mode(RepeatMode::One).await;
    let g = c2.current_generation();
    c2.on_track_ended_for_generation(g).await.unwrap();
    assert_eq!(current_id(&c2).await.as_deref(), Some("ro1"));
    assert!(c2.current_generation() > g);
    assert_eq!(c2.snapshot().await.state, PlayerState::Playing);
}

#[tokio::test]
async fn jump_out_of_range_and_empty_queue_next_prev_error_without_state_change() {
    let audio = ProbeAudio::arc();
    let (_d, _p, controller) = make_controller(audio).await;
    assert!(controller.next().await.is_err());
    assert!(controller.previous().await.is_err());
    assert_eq!(controller.snapshot().await.state, PlayerState::Idle);
    controller
        .play_tracks(vec![mk_track("j1", 100_000), mk_track("j2", 100_000)], 0)
        .await
        .unwrap();
    assert!(controller.jump_to_queue_index(99).await.is_err());
    assert_eq!(current_id(&controller).await.as_deref(), Some("j1"));
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
}

#[tokio::test]
async fn remove_upcoming_during_blocked_load_then_end_stops_at_new_tail() {
    let audio = ProbeAudio::arc();
    let (_d, _p, controller) = make_controller(audio.clone()).await;
    let controller = Arc::new(controller);
    audio.block_next_load.store(true, Ordering::SeqCst);
    let playing = {
        let c = Arc::clone(&controller);
        tokio::spawn(async move {
            c.play_tracks(
                vec![
                    mk_track("ru1", 100_000),
                    mk_track("ru2", 100_000),
                    mk_track("ru3", 100_000),
                ],
                0,
            )
            .await
        })
    };
    wait_until(|| audio.load_started.load(Ordering::SeqCst)).await;
    must("remove upcoming", controller.remove_from_queue(2))
        .await
        .unwrap();
    audio.load_gate.notify_one();
    must("play task", playing).await.unwrap().unwrap();
    assert_eq!(current_id(&controller).await.as_deref(), Some("ru1"));
    controller.on_track_ended().await.unwrap();
    assert_eq!(current_id(&controller).await.as_deref(), Some("ru2"));
    controller.on_track_ended().await.unwrap();
    assert_eq!(current_id(&controller).await.as_deref(), Some("ru2"));
    assert_eq!(controller.snapshot().await.state, PlayerState::Paused);
}

#[tokio::test]
async fn radio_empty_or_seed_only_at_end_pauses_without_growing_queue() {
    let audio = ProbeAudio::arc();
    let (_d, provider, controller) = make_controller(audio).await;
    let seed = mk_track("radio-seed", 100_000);
    controller.play_track(seed.clone()).await.unwrap();
    controller.set_autoplay_radio(true).await;
    *provider.radio.lock().unwrap() = vec![];
    controller.next().await.unwrap();
    assert_eq!(controller.snapshot().await.state, PlayerState::Paused);
    assert_eq!(controller.snapshot().await.queue.items.len(), 1);
    *provider.radio.lock().unwrap() = vec![seed.clone(), seed.clone()];
    controller.resume().await.unwrap();
    controller.next().await.unwrap();
    assert_eq!(controller.snapshot().await.state, PlayerState::Paused);
    assert_eq!(
        controller.snapshot().await.queue.items.len(),
        1,
        "seed/duplicate radio must not grow the queue"
    );
}

#[tokio::test]
async fn slow_radio_vs_concurrent_skip_lands_once() {
    let audio = ProbeAudio::arc();
    let (_d, provider, controller) = make_controller(audio).await;
    let controller = Arc::new(controller);
    controller
        .play_track(mk_track("slow-seed", 100_000))
        .await
        .unwrap();
    controller.set_autoplay_radio(true).await;
    *provider.radio.lock().unwrap() = vec![mk_track("slow-radio-1", 100_000)];
    provider.block_next_radio.store(true, Ordering::SeqCst);
    let first = {
        let c = Arc::clone(&controller);
        tokio::spawn(async move { c.next().await })
    };
    wait_until(|| provider.radio_started.load(Ordering::SeqCst)).await;
    must("second next", controller.next()).await.unwrap();
    assert_eq!(
        current_id(&controller).await.as_deref(),
        Some("slow-radio-1")
    );
    provider.radio_gate.notify_one();
    must("first next", first).await.unwrap().unwrap();
    assert_eq!(
        current_id(&controller).await.as_deref(),
        Some("slow-radio-1"),
        "late radio must not double-skip"
    );
    assert_eq!(controller.snapshot().await.queue.items.len(), 2);
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
}

#[tokio::test]
async fn seek_huge_clamps_and_seek_zero_resets() {
    let audio = ProbeAudio::arc();
    let (_d, _p, controller) = make_controller(audio.clone()).await;
    controller
        .play_track(mk_track("seek-1", 100_000))
        .await
        .unwrap();
    controller.seek_ms(u64::MAX).await.unwrap();
    assert_eq!(controller.snapshot().await.position_ms, 100_000);
    assert_eq!(audio.last_seek_ms.load(Ordering::SeqCst), 100_000);
    controller.seek_ms(0).await.unwrap();
    assert_eq!(controller.snapshot().await.position_ms, 0);
}

#[tokio::test]
async fn pause_during_successful_blocked_load_stays_paused_then_resume_plays() {
    let audio = ProbeAudio::arc();
    let (_d, _p, controller) = make_controller(audio.clone()).await;
    let controller = Arc::new(controller);
    audio.block_next_load.store(true, Ordering::SeqCst);
    let playing = {
        let c = Arc::clone(&controller);
        tokio::spawn(async move { c.play_track(mk_track("psl-1", 100_000)).await })
    };
    wait_until(|| audio.load_started.load(Ordering::SeqCst)).await;
    controller.pause().await.unwrap();
    audio.load_gate.notify_one();
    must("play task", playing).await.unwrap().unwrap();
    assert_eq!(controller.snapshot().await.state, PlayerState::Paused);
    assert!(!audio.playing.load(Ordering::SeqCst));
    let attempts = audio.load_attempts.load(Ordering::SeqCst);
    controller.resume().await.unwrap();
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
    assert_eq!(audio.load_attempts.load(Ordering::SeqCst), attempts);
}

#[tokio::test]
async fn toggle_while_error_reloads_track() {
    let audio = ProbeAudio::arc();
    let (_d, _p, controller) = make_controller(audio.clone()).await;
    controller
        .play_track(mk_track("err-1", 100_000))
        .await
        .unwrap();
    for _ in 0..3 {
        let g = controller.current_generation();
        controller
            .handle_audio_telemetry(TelemetryAlias::Failed {
                generation: g,
                message: "stall".into(),
            })
            .await
            .unwrap();
    }
    assert!(matches!(
        controller.snapshot().await.state,
        PlayerState::Error(_)
    ));
    let attempts = audio.load_attempts.load(Ordering::SeqCst);
    controller.toggle_play_pause().await.unwrap();
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
    assert!(
        audio.load_attempts.load(Ordering::SeqCst) > attempts,
        "toggle from Error must reload, not resume a dead surface"
    );
}

#[tokio::test]
async fn duplicate_beyond_duration_progress_advances_once_and_paused_progress_never_advances() {
    let audio = ProbeAudio::arc();
    let (_d, _p, controller) = make_controller(audio).await;
    controller
        .play_tracks(
            vec![
                mk_track("dp1", 100_000),
                mk_track("dp2", 100_000),
                mk_track("dp3", 100_000),
            ],
            0,
        )
        .await
        .unwrap();
    let g1 = controller.current_generation();
    controller
        .handle_audio_telemetry(TelemetryAlias::Progress {
            generation: g1,
            position_ms: 101_000,
            duration_ms: Some(100_000),
        })
        .await
        .unwrap();
    assert_eq!(current_id(&controller).await.as_deref(), Some("dp2"));
    let g2 = controller.current_generation();
    controller
        .handle_audio_telemetry(TelemetryAlias::Progress {
            generation: g1,
            position_ms: 101_000,
            duration_ms: Some(100_000),
        })
        .await
        .unwrap();
    assert_eq!(controller.current_generation(), g2);
    controller.pause().await.unwrap();
    controller
        .handle_audio_telemetry(TelemetryAlias::Progress {
            generation: g2,
            position_ms: 150_000,
            duration_ms: Some(100_000),
        })
        .await
        .unwrap();
    assert_eq!(current_id(&controller).await.as_deref(), Some("dp2"));
    assert_eq!(controller.snapshot().await.state, PlayerState::Paused);
}

#[tokio::test]
async fn shuffle_toggle_and_remove_before_current_preserve_current() {
    let audio = ProbeAudio::arc();
    let (_d, _p, controller) = make_controller(audio.clone()).await;
    controller
        .play_tracks(
            vec![
                mk_track("sh1", 100_000),
                mk_track("sh2", 100_000),
                mk_track("sh3", 100_000),
                mk_track("sh4", 100_000),
                mk_track("sh5", 100_000),
            ],
            0,
        )
        .await
        .unwrap();
    controller.toggle_shuffle().await;
    assert_eq!(current_id(&controller).await.as_deref(), Some("sh1"));
    controller.toggle_shuffle().await;
    assert_eq!(current_id(&controller).await.as_deref(), Some("sh1"));
    controller.jump_to_queue_index(2).await.unwrap();
    let cur = current_id(&controller).await;
    controller.remove_from_queue(0).await.unwrap();
    assert_eq!(current_id(&controller).await, cur);
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
    assert!(audio.playing.load(Ordering::SeqCst));
}

#[tokio::test]
async fn sleep_countdown_expiry_pauses_and_restores_volume() {
    let audio = ProbeAudio::arc();
    let (_d, _p, controller) = make_controller(audio.clone()).await;
    controller
        .play_track(mk_track("sct-1", 100_000))
        .await
        .unwrap();
    controller.set_volume(0.8).await.unwrap();
    controller
        .set_sleep_timer(SleepTimerState::Countdown { remaining_secs: 4 })
        .await;
    controller.tick_sleep_timer(10).await.unwrap();
    assert_eq!(controller.snapshot().await.state, PlayerState::Paused);
    assert_eq!(controller.sleep_timer().await, SleepTimerState::Off);
    assert!(
        (audio.volume() - 0.8).abs() < 1e-6,
        "expiry must restore volume, vol={}",
        audio.volume()
    );
}

#[tokio::test]
async fn next_during_blocked_load_eventually_lands_on_second_track() {
    let audio = ProbeAudio::arc();
    let (_d, _p, controller) = make_controller(audio.clone()).await;
    let controller = Arc::new(controller);
    audio.block_next_load.store(true, Ordering::SeqCst);
    let playing = {
        let c = Arc::clone(&controller);
        tokio::spawn(async move {
            c.play_tracks(vec![mk_track("nd1", 100_000), mk_track("nd2", 100_000)], 0)
                .await
        })
    };
    wait_until(|| audio.load_started.load(Ordering::SeqCst)).await;
    let next = {
        let c = Arc::clone(&controller);
        tokio::spawn(async move { c.next().await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    audio.load_gate.notify_one();
    must("next task", next).await.unwrap().unwrap();
    must("play task", playing).await.unwrap().unwrap();
    assert_eq!(current_id(&controller).await.as_deref(), Some("nd2"));
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
}

#[tokio::test]
async fn previous_at_first_track_restarts_it() {
    let audio = ProbeAudio::arc();
    let (_d, _p, controller) = make_controller(audio).await;
    controller
        .play_tracks(vec![mk_track("pf1", 100_000), mk_track("pf2", 100_000)], 0)
        .await
        .unwrap();
    let g = controller.current_generation();
    controller
        .handle_audio_telemetry(TelemetryAlias::Progress {
            generation: g,
            position_ms: 1_000,
            duration_ms: Some(100_000),
        })
        .await
        .unwrap();
    controller.previous().await.unwrap();
    assert_eq!(current_id(&controller).await.as_deref(), Some("pf1"));
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
}

#[test]
fn pure_queue_single_item_and_clear_up_next() {
    use resonance_contract::QueueState;
    let mut q = QueueState::default();
    QueueManager::replace(&mut q, vec![mk_track("only", 60_000)], 0).unwrap();
    q.repeat = RepeatMode::All;
    assert_eq!(QueueManager::resolve_next_index(&q).unwrap(), Some(0));
    assert_eq!(QueueManager::resolve_previous_index(&q).unwrap(), 0);
    let mut q2 = QueueState::default();
    QueueManager::replace(
        &mut q2,
        vec![
            mk_track("a", 60_000),
            mk_track("b", 60_000),
            mk_track("c", 60_000),
        ],
        0,
    )
    .unwrap();
    assert_eq!(QueueManager::clear_up_next(&mut q2), 2);
    assert_eq!(q2.items.len(), 1);
    assert_eq!(q2.current_track().unwrap().id, "a");
}
