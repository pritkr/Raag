//! Adversarial concurrency, telemetry-interleaving, persistence-restore, and
//! OS-media-command regression suite.
//!
//! Every scenario is deterministic and offline: a recording `AudioBackend`, a
//! scripted `MusicProvider`, the real `PlaybackController` / `PlaybackFsm` /
//! `LoopbackProxy` / SQLite queue persistence.
//!
//! The `BUG n` tests reproduce the findings in `target/adversarial/concurrency.md`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use resonance_contract::{
    ArtistRef, AudioBackend, AudioCodec, CacheStore, CoreResult, EventBus, HomeSection,
    LyricsDocument, LyricsProvider, MediaCommand, MusicProvider, NowPlayingMetadata,
    PlayerSnapshot, PlayerState, Playlist, QueueState, RepeatMode, SearchResults,
    SponsorBlockProvider, SponsorSegment, StreamInfo, Track,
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
            name: "Adversarial Artist".to_owned(),
        }],
        album: None,
        duration_ms,
        artwork_url: None,
        is_explicit: false,
        is_liked: false,
        is_video: false,
    }
}

// ---------------------------------------------------------------------------
// Deterministic doubles with scripted stalls so interleavings are repeatable.
// ---------------------------------------------------------------------------

struct ProbeProvider {
    resolve_calls: AtomicUsize,
    block_next_resolve: AtomicBool,
    resolve_started: AtomicBool,
    resolve_gate: tokio::sync::Notify,
}

impl ProbeProvider {
    fn arc() -> Arc<Self> {
        Arc::new(Self {
            resolve_calls: AtomicUsize::new(0),
            block_next_resolve: AtomicBool::new(false),
            resolve_started: AtomicBool::new(false),
            resolve_gate: tokio::sync::Notify::new(),
        })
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
            title: "Adversarial".to_owned(),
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

    async fn resolve_stream(&self, video_id: &str) -> CoreResult<StreamInfo> {
        self.resolve_calls.fetch_add(1, Ordering::SeqCst);
        if self.block_next_resolve.swap(false, Ordering::SeqCst) {
            self.resolve_started.store(true, Ordering::SeqCst);
            self.resolve_gate.notified().await;
        }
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
            resolved_by_client: "ADVERSARIAL_STUB".into(),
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
    block_next_stop: AtomicBool,
    stop_started: AtomicBool,
    stop_gate: tokio::sync::Notify,
    block_next_seek: AtomicBool,
    seek_started: AtomicBool,
    seek_gate: tokio::sync::Notify,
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
            block_next_stop: AtomicBool::new(false),
            stop_started: AtomicBool::new(false),
            stop_gate: tokio::sync::Notify::new(),
            block_next_seek: AtomicBool::new(false),
            seek_started: AtomicBool::new(false),
            seek_gate: tokio::sync::Notify::new(),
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
            return Err(resonance_contract::CoreError::Playback(
                resonance_contract::PlaybackError::Decode("injected decode failure".to_owned()),
            ));
        }
        // A fresh native surface starts at 0 ms.
        self.position_ms.store(0, Ordering::SeqCst);
        self.playing.store(true, Ordering::SeqCst);
        self.loaded_urls.lock().unwrap().push(url.to_owned());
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
        if self.block_next_stop.swap(false, Ordering::SeqCst) {
            self.stop_started.store(true, Ordering::SeqCst);
            self.stop_gate.notified().await;
        }
        self.playing.store(false, Ordering::SeqCst);
        Ok(())
    }

    async fn seek_ms(&self, position_ms: u64) -> CoreResult<()> {
        if self.block_next_seek.swap(false, Ordering::SeqCst) {
            self.seek_started.store(true, Ordering::SeqCst);
            self.seek_gate.notified().await;
        }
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
) -> (tempfile::TempDir, Arc<ProbeProvider>, PlaybackController) {
    let dir = tempdir().unwrap();
    let cache = Arc::new(SqliteCacheStore::open(dir.path()).unwrap());
    let chunks = Arc::new(ChunkCache::new(dir.path(), cache.clone(), 16 * 1024 * 1024).unwrap());
    let provider = ProbeProvider::arc();
    let proxy = Arc::new(
        LoopbackProxy::start(provider.clone(), chunks)
            .await
            .unwrap(),
    );
    let controller = PlaybackController::new(
        provider.clone(),
        audio,
        cache,
        proxy,
        Arc::new(NoopLyrics),
        Arc::new(NoopSponsorBlock),
        EventBus::new(64),
    );
    (dir, provider, controller)
}

async fn controller_from_cache(
    dir: &tempfile::TempDir,
    audio: Arc<ProbeAudio>,
) -> PlaybackController {
    let cache = Arc::new(SqliteCacheStore::open(dir.path()).unwrap());
    let chunks = Arc::new(ChunkCache::new(dir.path(), cache.clone(), 16 * 1024 * 1024).unwrap());
    let provider = ProbeProvider::arc();
    let proxy = Arc::new(
        LoopbackProxy::start(provider.clone(), chunks)
            .await
            .unwrap(),
    );
    PlaybackController::new(
        provider,
        audio,
        cache,
        proxy,
        Arc::new(NoopLyrics),
        Arc::new(NoopSponsorBlock),
        EventBus::new(64),
    )
}

async fn current_id(controller: &PlaybackController) -> Option<String> {
    controller
        .snapshot()
        .await
        .current_track
        .map(|track| track.id)
}

/// The snapshot and the native backend must never disagree about playback.
fn assert_native_matches_snapshot(audio: &ProbeAudio, snapshot: &PlayerSnapshot, context: &str) {
    let playing = audio.playing.load(Ordering::SeqCst);
    if snapshot.queue.items.is_empty() {
        assert!(
            snapshot.current_track.is_none(),
            "{context}: empty queue still reports a current track"
        );
        assert!(
            !playing,
            "{context}: audio is playing with an empty queue (state {:?})",
            snapshot.state
        );
    }
    match snapshot.state {
        PlayerState::Playing => assert!(
            playing,
            "{context}: state is Playing but the native backend is paused (silent playback)"
        ),
        PlayerState::Paused | PlayerState::Idle => assert!(
            !playing,
            "{context}: state is {:?} but the native backend is playing",
            snapshot.state
        ),
        _ => {}
    }
}

async fn wait_until(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !condition() {
        assert!(Instant::now() < deadline, "condition not met within 3s");
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

// ---------------------------------------------------------------------------
// BUG 1 — clearing the queue while a second play is in flight stops the new
// track, leaving the snapshot on Playing with a silent backend.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn queue_clear_racing_a_started_play_keeps_snapshot_and_backend_in_sync() {
    let audio = ProbeAudio::arc();
    let (_dir, provider, controller) = make_controller(audio.clone()).await;
    let controller = Arc::new(controller);
    controller
        .play_tracks(vec![mk_track("clear-a", 100_000)], 0)
        .await
        .unwrap();

    // Hold clear_queue inside its audio.stop() while the *next* play resolves.
    audio.block_next_stop.store(true, Ordering::SeqCst);
    let clearing = {
        let controller = Arc::clone(&controller);
        tokio::spawn(async move { controller.clear_queue().await })
    };
    wait_until(|| audio.stop_started.load(Ordering::SeqCst)).await;

    let playing = {
        let controller = Arc::clone(&controller);
        tokio::spawn(async move {
            controller
                .play_tracks(vec![mk_track("clear-b", 100_000)], 0)
                .await
        })
    };
    // Resolution happens after begin_loading, i.e. the new play owns the queue
    // and is about to queue behind clear_queue's load lock.
    wait_until(|| provider.resolve_calls.load(Ordering::SeqCst) >= 2).await;

    audio.stop_gate.notify_one();
    clearing.await.unwrap().unwrap();
    playing.await.unwrap().unwrap();

    // Either the clear or the play may win; both are legal. What is never legal
    // is a snapshot that disagrees with what the native backend is doing.
    let snapshot = controller.snapshot().await;
    assert!(
        snapshot.queue.items.is_empty()
            || snapshot
                .queue
                .items
                .iter()
                .any(|track| track.id == "clear-b"),
        "the queue holds neither outcome of the race: {:?}",
        snapshot
            .queue
            .items
            .iter()
            .map(|t| t.id.clone())
            .collect::<Vec<_>>()
    );
    assert_native_matches_snapshot(&audio, &snapshot, "clear_queue racing play_tracks");
}

// ---------------------------------------------------------------------------
// BUG 2// ---------------------------------------------------------------------------
// BUG 2 — a persisted resume position past the track duration is restored verbatim.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn restored_position_past_track_duration_is_clamped() {
    let dir = tempdir().unwrap();
    let cache = Arc::new(SqliteCacheStore::open(dir.path()).unwrap());
    let mut queue = QueueState::default();
    queue.items = vec![mk_track("restore-pos", 100_000)];
    queue.current_index = Some(0);
    queue.resume_position_ms = 250_000;
    cache.save_queue(&queue).unwrap();

    let audio = ProbeAudio::arc();
    let controller = controller_from_cache(&dir, audio.clone()).await;
    let snapshot = controller.snapshot().await;

    assert_eq!(snapshot.duration_ms, 100_000);
    assert!(
        snapshot.position_ms <= snapshot.duration_ms,
        "restored position {} ms exceeds the {} ms track duration",
        snapshot.position_ms,
        snapshot.duration_ms
    );

    controller.resume().await.unwrap();
    assert!(
        audio.last_seek_ms.load(Ordering::SeqCst) <= 100_000,
        "resuming sought the backend past the end of the track ({} ms)",
        audio.last_seek_ms.load(Ordering::SeqCst)
    );
}

// ---------------------------------------------------------------------------
// BUG 3 — a persisted out-of-range current_index is restored without repair.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn restored_queue_with_out_of_range_index_is_repaired() {
    let dir = tempdir().unwrap();
    let cache = Arc::new(SqliteCacheStore::open(dir.path()).unwrap());
    let mut queue = QueueState::default();
    queue.items = vec![
        mk_track("restore-idx-0", 100_000),
        mk_track("restore-idx-1", 100_000),
        mk_track("restore-idx-2", 100_000),
    ];
    queue.current_index = Some(7);
    cache.save_queue(&queue).unwrap();

    let controller = controller_from_cache(&dir, ProbeAudio::arc()).await;
    let snapshot = controller.snapshot().await;

    assert!(
        snapshot
            .queue
            .current_index
            .is_none_or(|index| index < snapshot.queue.items.len()),
        "restored queue cursor {:?} does not index {} items",
        snapshot.queue.current_index,
        snapshot.queue.items.len()
    );
    assert!(
        snapshot.current_track.is_some(),
        "a 3-track restored queue must expose a current track, got state {:?}",
        snapshot.state
    );
}

// ---------------------------------------------------------------------------
// BUG 4 — queuing onto an idle player produces a queue whose Play button is dead.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn play_after_queueing_onto_an_idle_player_starts_the_track() {
    let audio = ProbeAudio::arc();
    let (_dir, _provider, controller) = make_controller(audio.clone()).await;

    controller
        .play_next(mk_track("queued-next", 100_000))
        .await
        .unwrap();
    let queued = controller.snapshot().await;
    assert_eq!(queued.queue.items.len(), 1);
    assert_eq!(queued.queue.current_index, Some(0));

    controller
        .handle_media_command(MediaCommand::Play)
        .await
        .unwrap();

    let snapshot = controller.snapshot().await;
    assert_eq!(
        snapshot.state,
        PlayerState::Playing,
        "Play was a no-op on a one-track queue (current_track {:?})",
        snapshot.current_track.as_ref().map(|t| t.id.clone())
    );
    assert_eq!(
        current_id(&controller).await.as_deref(),
        Some("queued-next")
    );
    assert!(audio.playing.load(Ordering::SeqCst));
}

// ---------------------------------------------------------------------------
// BUG 5 — audio focus lost while the stream is still resolving is forgotten when
// the aborted load settles, so regaining focus never resumes.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn focus_loss_during_stream_resolve_still_resumes_on_focus_gain() {
    let audio = ProbeAudio::arc();
    let (_dir, provider, controller) = make_controller(audio.clone()).await;
    let controller = Arc::new(controller);

    provider.block_next_resolve.store(true, Ordering::SeqCst);
    let playing = {
        let controller = Arc::clone(&controller);
        tokio::spawn(async move {
            controller
                .play_track(mk_track("focus-resolve", 100_000))
                .await
        })
    };
    wait_until(|| provider.resolve_started.load(Ordering::SeqCst)).await;
    assert_eq!(controller.snapshot().await.state, PlayerState::Loading);

    controller
        .handle_media_command(MediaCommand::AudioFocusLostTransient)
        .await
        .unwrap();
    assert!(controller.will_resume_on_audio_focus_gain().await);
    assert_eq!(controller.snapshot().await.state, PlayerState::Paused);

    provider.resolve_gate.notify_one();
    playing.await.unwrap().unwrap();
    assert_eq!(controller.snapshot().await.state, PlayerState::Paused);
    assert!(!audio.playing.load(Ordering::SeqCst));

    // Regaining focus must honour the transient loss that the aborted load saw.
    assert!(
        controller.will_resume_on_audio_focus_gain().await,
        "the transient focus loss was dropped when the aborted load settled"
    );
    controller
        .handle_media_command(MediaCommand::AudioFocusGained)
        .await
        .unwrap();
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
    assert!(audio.playing.load(Ordering::SeqCst));
}

// ---------------------------------------------------------------------------
// BUG 6 — a seek that raced a track change lands on the new track.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn seek_racing_a_track_change_does_not_move_the_new_track() {
    let audio = ProbeAudio::arc();
    let (_dir, _provider, controller) = make_controller(audio.clone()).await;
    let controller = Arc::new(controller);
    controller
        .play_tracks(
            vec![
                mk_track("seek-a", 100_000),
                mk_track("seek-b", 100_000),
                mk_track("seek-c", 100_000),
            ],
            0,
        )
        .await
        .unwrap();

    audio.block_next_seek.store(true, Ordering::SeqCst);
    let seeking = {
        let controller = Arc::clone(&controller);
        tokio::spawn(async move { controller.seek_ms(90_000).await })
    };
    wait_until(|| audio.seek_started.load(Ordering::SeqCst)).await;

    // The user skips while the seek is still in flight.
    controller.next().await.unwrap();
    assert_eq!(current_id(&controller).await.as_deref(), Some("seek-b"));

    audio.seek_gate.notify_one();
    seeking.await.unwrap().unwrap();

    let snapshot = controller.snapshot().await;
    assert_eq!(
        snapshot.current_track.as_ref().map(|t| t.id.as_str()),
        Some("seek-b")
    );
    assert_eq!(
        snapshot.position_ms, 0,
        "a seek issued for seek-a moved the freshly started seek-b to {} ms",
        snapshot.position_ms
    );
    assert_eq!(
        snapshot.queue.resume_position_ms, 0,
        "the persisted resume position was overwritten by a stale seek"
    );
}

// ---------------------------------------------------------------------------
// BUG 7 — Play pressed while a paused load is still in flight is undone when
// the load completes.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn resume_during_an_inflight_load_is_not_undone_when_the_load_completes() {
    let audio = ProbeAudio::arc();
    let (_dir, _provider, controller) = make_controller(audio.clone()).await;
    let controller = Arc::new(controller);

    audio.block_next_load.store(true, Ordering::SeqCst);
    let loading = {
        let controller = Arc::clone(&controller);
        tokio::spawn(async move {
            controller
                .play_track(mk_track("late-resume", 100_000))
                .await
        })
    };
    wait_until(|| audio.load_started.load(Ordering::SeqCst)).await;

    controller
        .handle_media_command(MediaCommand::Pause)
        .await
        .unwrap();
    controller
        .handle_media_command(MediaCommand::Play)
        .await
        .unwrap();
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);

    audio.load_gate.notify_one();
    loading.await.unwrap().unwrap();

    let snapshot = controller.snapshot().await;
    assert_eq!(
        snapshot.state,
        PlayerState::Playing,
        "the user's later Play was undone by the in-flight load"
    );
    assert!(
        audio.playing.load(Ordering::SeqCst),
        "native backend stayed paused after the user pressed Play"
    );
}

// ---------------------------------------------------------------------------
// Invariant net (expected to pass; guards against regressions).
// ---------------------------------------------------------------------------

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

#[tokio::test]
async fn concurrent_transport_and_telemetry_storm_keeps_invariants() {
    let audio = ProbeAudio::arc();
    let (_dir, _provider, controller) = make_controller(audio.clone()).await;
    let seed: Vec<Track> = (0..4)
        .map(|i| mk_track(&format!("storm-{i}"), 100_000))
        .collect();
    controller.play_tracks(seed.clone(), 0).await.unwrap();

    let mut rng = Lcg(0xC0FF_EE12);
    for step in 0..300u32 {
        let length = controller.snapshot().await.queue.items.len();
        let generation = controller.current_generation();
        match rng.next() % 7 {
            0 => {
                let start = (rng.next() as usize) % seed.len();
                tokio::time::timeout(
                    Duration::from_secs(5),
                    controller.play_tracks(seed.clone(), start),
                )
                .await
                .expect("play_tracks hung")
                .unwrap();
            }
            1 if length > 0 => {
                tokio::time::timeout(Duration::from_secs(5), controller.next())
                    .await
                    .expect("next hung")
                    .unwrap();
            }
            2 if length > 0 => {
                let index = (rng.next() as usize) % length;
                tokio::time::timeout(
                    Duration::from_secs(5),
                    controller.jump_to_queue_index(index),
                )
                .await
                .expect("jump hung")
                .unwrap();
            }
            3 if length > 0 => {
                let index = (rng.next() as usize) % length;
                tokio::time::timeout(Duration::from_secs(5), controller.remove_from_queue(index))
                    .await
                    .expect("remove hung")
                    .unwrap();
            }
            4 => {
                tokio::time::timeout(Duration::from_secs(5), async {
                    let (toggle, progressed) = tokio::join!(
                        controller.toggle_play_pause(),
                        controller.handle_audio_telemetry(AudioTelemetry::Progress {
                            generation,
                            position_ms: rng.next() % 150_000,
                            duration_ms: Some(100_000),
                        })
                    );
                    toggle.unwrap();
                    progressed.unwrap();
                })
                .await
                .expect("toggle/progress hung");
            }
            5 => {
                let (_, ended) = tokio::join!(
                    controller.cycle_repeat(),
                    controller.handle_audio_telemetry(AudioTelemetry::Ended { generation })
                );
                ended.unwrap();
            }
            _ => {
                let (_, buffered) = tokio::join!(
                    controller.seek_ms(rng.next() % 150_000),
                    controller.handle_audio_telemetry(AudioTelemetry::Buffering {
                        generation,
                        buffering: rng.next() % 2 == 0,
                    })
                );
                buffered.unwrap();
            }
        }

        let snapshot = controller.snapshot().await;
        assert!(
            !matches!(&snapshot.state, PlayerState::Error(_)),
            "step {step}: transport storm surfaced an error: {:?}",
            snapshot.state
        );
        if let Some(index) = snapshot.queue.current_index {
            assert!(
                index < snapshot.queue.items.len(),
                "step {step}: queue cursor {index} out of range for {} items",
                snapshot.queue.items.len()
            );
        }
        if snapshot.queue.items.is_empty() {
            assert!(
                snapshot.current_track.is_none(),
                "step {step}: empty queue still reports a current track"
            );
            assert!(
                !audio.playing.load(Ordering::SeqCst),
                "step {step}: audio is playing with an empty queue"
            );
        }
        if snapshot.state == PlayerState::Playing {
            assert!(
                audio.playing.load(Ordering::SeqCst),
                "step {step}: state is Playing but the native backend is paused"
            );
        }
        if matches!(snapshot.state, PlayerState::Paused | PlayerState::Idle) {
            assert!(
                !audio.playing.load(Ordering::SeqCst),
                "step {step}: state is {:?} but the native backend is playing",
                snapshot.state
            );
        }
        if let (Some(track), Some(index)) = (&snapshot.current_track, snapshot.queue.current_index)
            && let Some(queued) = snapshot.queue.items.get(index)
        {
            assert_eq!(
                queued.id, track.id,
                "step {step}: current track diverged from the queue cursor"
            );
        }
        if snapshot.queue.repeat == RepeatMode::One {
            assert!(snapshot.current_track.is_some() || snapshot.queue.items.is_empty());
        }
    }
}

// ---------------------------------------------------------------------------
// OS media-command matrix: every command, in every reachable state, must
// settle without hanging and without desyncing the snapshot from the backend.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn media_command_matrix_never_hangs_and_keeps_invariants() {
    let commands = || {
        [
            MediaCommand::Play,
            MediaCommand::Pause,
            MediaCommand::TogglePlayPause,
            MediaCommand::Next,
            MediaCommand::Previous,
            MediaCommand::SeekMs(30_000),
            MediaCommand::Stop,
            MediaCommand::BecomingNoisy,
            MediaCommand::AudioFocusLostTransient,
            MediaCommand::AudioFocusGained,
        ]
    };

    for setup in ["idle", "playing", "paused", "single-track", "error"] {
        let audio = ProbeAudio::arc();
        let (_dir, _provider, controller) = make_controller(audio.clone()).await;
        match setup {
            "idle" => {}
            "playing" => {
                controller
                    .play_tracks(
                        vec![mk_track("matrix-a", 100_000), mk_track("matrix-b", 100_000)],
                        0,
                    )
                    .await
                    .unwrap();
            }
            "paused" => {
                controller
                    .play_tracks(vec![mk_track("matrix-paused", 100_000)], 0)
                    .await
                    .unwrap();
                controller.pause().await.unwrap();
            }
            "single-track" => {
                controller
                    .play_tracks(vec![mk_track("matrix-single", 100_000)], 0)
                    .await
                    .unwrap();
            }
            "error" => {
                audio.fail_loads_remaining.store(2, Ordering::SeqCst);
                assert!(
                    controller
                        .play_track(mk_track("matrix-error", 100_000))
                        .await
                        .is_err()
                );
                assert!(matches!(
                    controller.snapshot().await.state,
                    PlayerState::Error(_)
                ));
            }
            other => panic!("unknown setup {other}"),
        }

        for command in commands() {
            let result = tokio::time::timeout(
                Duration::from_secs(2),
                controller.handle_media_command(command.clone()),
            )
            .await;
            assert!(result.is_ok(), "{setup}: {command:?} hung");
            let _ = result.unwrap();
            let snapshot = controller.snapshot().await;
            assert!(
                snapshot
                    .queue
                    .current_index
                    .is_none_or(|index| index < snapshot.queue.items.len()),
                "{setup} after {command:?}: queue cursor {:?} out of range for {} items",
                snapshot.queue.current_index,
                snapshot.queue.items.len()
            );
            assert_native_matches_snapshot(
                &audio,
                &snapshot,
                &format!("{setup} after {command:?}"),
            );
        }
    }
}
