//! Live Mode Background Engine (`AppEngine`) running on a dedicated Tokio runtime
//! off the NSH UI thread.
//!
//! Deep facade architecture:
//! - Non-blocking, retryable background engine bootstrap (`EngineSlot`) so the NSH UI
//!   thread never stalls on SQLite/proxy/keystore initialization.
//! - Dedicated FIFO playback command actor so rapid play/skip/seek/queue actions never race.
//! - Holds unified facades only: [`HybridMusicProvider`], [`OfflineVault`],
//!   [`SqliteCacheStore`], [`PlaybackController`], and [`MutationWorker`].
//! - Forwards [`AppEvent`]s from `EventBus` (with lag self-healing) directly into [`LiveUpdate`].
//! - Exposes a single typed [`EngineCommand`] dispatch seam.

mod boot;
mod commands;
mod handlers;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex, OnceLock};

use crossbeam_channel::{Receiver, Sender, unbounded};
use resonance_contract::{
    AccountProfile, AlbumDetail, ArtistDetail, AudioDspCapability, AuthBackendStatus, CacheStats,
    CastDevice, CastSessionState, ChannelDetail, ChannelTab, CommentSort, DownloadRecord, EventBus,
    ExplorePage, HomeSection, LibraryCollectionRef, LibrarySnapshot, LikeAction, LocalFolderRoot,
    LocalScanProgress, LocalSubscription, LocalTrackRecord, LyricsDocument, MoodCategory,
    MutationCommand, MutationReceipt, PlayerSnapshot, Playlist, PlaylistEditOp, PlaylistPrivacy,
    PoTokenDiagnostics, QueuePermission, RemoteConfigStatus, RepeatMode, RoomTrackRef,
    SearchCategory, SearchResults, SettingsV1, SleepTimerState, Track, TrackId, TrendingCategory,
    UpdateChannel, UpdateInfo, UpdatePhase, VideoBackend, VideoBackendSnapshot, VideoComment,
    VideoDetail, VideoDownloadKind, VideoDownloadRecord, VideoLoadRequest, VideoSearchFilter,
    VideoSearchResults, VideoSummary, WatchHistoryItem, WatchtimeReport,
};
use resonance_core::audio_dsp::DspConfig;
use resonance_core::auth_flows::TvOAuthTokenManager;
use resonance_core::cache::{ArtworkCache, ChunkCache, SqliteCacheStore};
pub use resonance_core::cache::{
    load_cached_library_snapshot, load_persisted_settings, save_persisted_settings,
};
use resonance_core::casting::{CastDiscoveryService, CastManager};
use resonance_core::innertube::{MutationWorker, RemoteConfigSyncService};
use resonance_core::integrations::{IntegrationsConfig, IntegrationsService};
use resonance_core::local_media::LocalMediaStore;
use resonance_core::offline::{OfflineVault, PinnedCollection, PinnedCollectionKind};
use resonance_core::playback::PlaybackController;
use resonance_core::providers::HybridMusicProvider;
pub use resonance_core::providers::refresh_library_snapshot;
use resonance_core::rooms::RoomStateSnapshot;
use resonance_core::solver::PlayerScriptFetcher;
use resonance_core::updater::UpdaterService;
use resonance_core::video::OnDeviceYouTubeExtractor;
use tokio::runtime::Runtime;

/// Internal command channel sent to the active Listen Together room task.
#[derive(Debug, Clone)]
pub(super) enum RoomTaskCmd {
    Leave,
    VoteSkip,
    SendReaction(String),
    KickParticipant(String),
    TransferHost(String),
    SuggestTrack(RoomTrackRef),
    RemoveTrack(usize),
    MoveTrack { from_index: usize, to_index: usize },
    SetQueuePermission(QueuePermission),
}

/// Transport command mirrored to the native NSH `<video>` element.
#[derive(Debug, Clone)]
pub enum VideoPlayerCmd {
    Load(VideoLoadRequest),
    Play,
    Pause,
    Stop,
    SeekMs(u64),
    SetRate(f32),
    SetVolume(f32),
    SetAudioOnly(bool),
    SetCaption(Option<String>),
    SetFullscreen(bool),
    SetPip(bool),
}

/// Typed commands dispatched from the NSH UI store to [`AppEngine`].
#[derive(Debug, Clone)]
pub enum EngineCommand {
    // Catalog & Search
    LoadHome,
    LoadHomeWithMood {
        mood: Option<String>,
        params: Option<String>,
    },
    LoadExplore,
    LoadMoodPlaylists {
        generation: u64,
        mood: String,
        params: String,
    },
    LoadAlbumEntity {
        generation: u64,
        browse_id: String,
    },
    LoadArtistEntity {
        generation: u64,
        channel_id: String,
    },
    LoadRelatedTracks {
        video_id: String,
    },
    Search {
        generation: u64,
        query: String,
        params: Option<&'static str>,
    },
    SearchSuggestions {
        prefix: String,
    },
    SearchContinuation {
        generation: u64,
        query: String,
        category: SearchCategory,
        continuation: String,
    },
    BrowseCollection {
        generation: u64,
        browse_id: String,
    },

    // Playback, Queue & Audio DSP
    PlayTrack(Track),
    PlayQueue {
        tracks: Vec<Track>,
        start_index: usize,
        shuffle: bool,
    },
    PlayNext(Track),
    PlayLast(Track),
    NextTrack,
    PreviousTrack,
    JumpQueue(usize),
    MoveQueueItem {
        from: usize,
        to: usize,
    },
    RemoveQueueItem(usize),
    ClearUpNext,
    ClearQueue,
    TogglePlayPause,
    Pause,
    SeekMs(u64),
    SetVolume(f32),
    SetShuffle(bool),
    SetRepeatMode(RepeatMode),
    SetAutoplayRadio(bool),
    SetSponsorBlock(bool),
    SetSleepTimer(SleepTimerState),
    SetPlaybackSpeed {
        speed: f32,
        preserve_pitch: bool,
    },
    UpdateDsp(DspConfig),

    // Auth, Config, Cache & Settings
    SignIn(String),
    SignOut,
    StartTvOAuth,
    CancelTvOAuth,
    LaunchAndroidWebViewSignIn,
    RefreshRemoteConfig,
    RefreshPoToken,
    ClearCaches,
    PersistSettings {
        settings: SettingsV1,
        immediate: bool,
    },
    SetAtrSync(bool),
    SyncIntegrations(IntegrationsConfig),

    // Optimistic Mutations & Playlist CRUD
    SetLike {
        video_id: TrackId,
        action: LikeAction,
    },
    EditPlaylist {
        playlist_id: String,
        op: PlaylistEditOp,
    },
    CreatePlaylist {
        local_temp_id: String,
        title: String,
        description: String,
        privacy: PlaylistPrivacy,
        initial_video_ids: Vec<TrackId>,
    },
    RenamePlaylist {
        playlist_id: String,
        new_title: String,
    },
    DeletePlaylist {
        playlist_id: String,
    },
    ReportAtr(WatchtimeReport),

    // Offline Vault
    EnqueueDownload(Track),
    PauseDownload(TrackId),
    ResumeDownload(TrackId),
    CancelDownload(TrackId),
    DeleteDownload(TrackId),
    PinCollection {
        id: String,
        kind: PinnedCollectionKind,
        title: String,
        subtitle: Option<String>,
        artwork_url: Option<String>,
        tracks: Vec<Track>,
    },
    UnpinCollection(String),

    // Local Media Library
    LoadLocalMedia,
    AddLocalFolder(PathBuf),
    RemoveLocalFolder(String),
    RescanLocalMedia,

    // Listen Together Rooms
    CreateRoom {
        relay_url: String,
        display_name: String,
        queue_permission: QueuePermission,
    },
    JoinRoom {
        relay_url: String,
        room_code: String,
        display_name: String,
    },
    LeaveRoom,
    VoteSkipRoom,
    SendRoomReaction(String),
    KickRoomParticipant(String),
    TransferRoomHost(String),
    SuggestRoomTrack(RoomTrackRef),
    RemoveRoomTrack(usize),
    MoveRoomTrack {
        from_index: usize,
        to_index: usize,
    },
    SetRoomQueuePermission(QueuePermission),

    // LAN Casting
    StartCastDiscovery,
    StopCastDiscovery,
    ConnectCastDevice(CastDevice),
    DisconnectCast,
    SetCastVolume(f32),

    // Signed Native Auto-Updater
    CheckForUpdates {
        channel: UpdateChannel,
        skipped_version: Option<String>,
    },
    DownloadUpdate(UpdateInfo),
    CancelUpdateDownload,
    InstallUpdateOnQuit,
    RestartToInstallUpdate,

    // YouTube Video On-Device Extraction, Subscriptions, History, Downloads & libmpv Player
    LoadVideoHome,
    LoadTrending(TrendingCategory),
    LoadShorts,
    SearchVideos {
        query: String,
        filter: VideoSearchFilter,
    },
    VideoSearchSuggestions {
        prefix: String,
    },
    OpenVideo {
        video_id: String,
        resume_override_secs: Option<u64>,
        preferred_quality: String,
        ryd_enabled: bool,
        sponsorblock_enabled: bool,
        default_captions_lang: Option<String>,
        comment_sort: CommentSort,
        volume: u8,
        rate_centi: u16,
    },
    LoadVideoComments {
        video_id: String,
        sort: CommentSort,
    },
    LoadChannel {
        channel_id: String,
        tab: ChannelTab,
    },
    ToggleSubscribeChannel(LocalSubscription),
    ImportSubscriptionsJson(String),
    SaveVideoProgress {
        video: VideoSummary,
        position_secs: u64,
    },
    ClearWatchHistory,
    EnqueueVideoDownload {
        video: VideoSummary,
        kind: VideoDownloadKind,
        preferred_quality: String,
    },
    TogglePauseVideoDownload(String),
    DeleteVideoDownload(String),
    VideoPlayer(VideoPlayerCmd),
}

/// Typed updates pushed from [`AppEngine`] to the NSH UI thread.
#[derive(Debug, Clone)]
pub enum LiveUpdate {
    Ready {
        proxy_base_url: String,
        snapshot: PlayerSnapshot,
        cache_stats: CacheStats,
        signed_in: bool,
        dsp_capability: AudioDspCapability,
    },
    HomeLoaded(Result<Vec<HomeSection>, String>),
    HomeMoodLoaded {
        mood: Option<String>,
        chips: Vec<MoodCategory>,
        result: Result<Vec<HomeSection>, String>,
    },
    ExplorePageLoaded(Result<ExplorePage, String>),
    MoodPlaylistsLoaded {
        generation: u64,
        mood: String,
        result: Result<Vec<LibraryCollectionRef>, String>,
    },
    AlbumEntityLoaded {
        generation: u64,
        result: Result<AlbumDetail, String>,
    },
    ArtistEntityLoaded {
        generation: u64,
        result: Result<ArtistDetail, String>,
    },
    RelatedTracksLoaded {
        video_id: String,
        tracks: Vec<Track>,
    },
    SearchLoaded {
        generation: u64,
        query: String,
        result: Result<SearchResults, String>,
        plays: HashMap<String, String>,
    },
    SearchSuggestionsLoaded {
        prefix: String,
        suggestions: Vec<String>,
    },
    SearchContinuationLoaded {
        generation: u64,
        query: String,
        result: Result<SearchResults, String>,
    },
    CollectionLoaded {
        generation: u64,
        result: Result<Playlist, String>,
    },
    PlaybackUpdated(PlayerSnapshot),
    SleepTimerUpdated(SleepTimerState),
    AndroidBackPressed,
    LyricsLoaded {
        video_id: TrackId,
        lyrics: Option<LyricsDocument>,
    },
    PaletteExtracted {
        track_id: TrackId,
        palette: resonance_core::palette::AmbientPalette,
    },
    CacheStatsUpdated(CacheStats),
    AuthUpdated {
        signed_in: bool,
        banner: String,
    },
    AuthStatus(AuthBackendStatus),
    AccountProfileUpdated(Option<AccountProfile>),
    TvOAuthDeviceCode {
        user_code: String,
        verification_url: String,
        expires_in_secs: u64,
    },
    TvOAuthStatus(String),
    TvOAuthCompleted {
        ok: bool,
        message: String,
    },
    RemoteConfigUpdated(RemoteConfigStatus),
    PoTokenDiagnostics(PoTokenDiagnostics),
    MutationCompleted(MutationReceipt),
    MutationFailed {
        command: MutationCommand,
        reason: String,
    },
    DownloadsLoaded(Vec<DownloadRecord>),
    DownloadUpdated(DownloadRecord),
    DownloadRemoved(TrackId),
    PinnedCollectionsLoaded(Vec<PinnedCollection>),
    LibraryLoaded(LibrarySnapshot),
    SettingsLoaded(SettingsV1),
    LocalMediaLoaded {
        roots: Vec<LocalFolderRoot>,
        tracks: Vec<LocalTrackRecord>,
    },
    LocalScanProgressUpdated(LocalScanProgress),
    RoomSnapshotUpdated(Option<RoomStateSnapshot>),
    RoomVoteSkipUpdated {
        votes: usize,
        threshold: usize,
        skipped: bool,
    },
    RoomReactionReceived(String),
    CastDevicesUpdated(Vec<CastDevice>),
    CastSessionUpdated(CastSessionState),
    UpdaterPhaseUpdated(UpdatePhase),
    VideoHomeLoaded(Vec<VideoSummary>),
    VideoTrendingLoaded {
        category: TrendingCategory,
        videos: Vec<VideoSummary>,
    },
    VideoShortsLoaded(Vec<VideoSummary>),
    VideoSearchLoaded(VideoSearchResults),
    VideoSearchSuggestionsLoaded {
        prefix: String,
        suggestions: Vec<String>,
    },
    VideoDetailLoaded {
        detail: Box<VideoDetail>,
        resume_secs: u64,
        backend_snapshot: VideoBackendSnapshot,
    },
    VideoCommentsLoaded {
        video_id: String,
        sort: CommentSort,
        comments: Vec<VideoComment>,
    },
    VideoChannelLoaded(Box<ChannelDetail>),
    VideoSubscriptionsLoaded(Vec<LocalSubscription>),
    VideoWatchHistoryLoaded(Vec<WatchHistoryItem>),
    VideoDownloadsLoaded(Vec<VideoDownloadRecord>),
    VideoBackendUpdated(VideoBackendSnapshot),
    /// Video was paused by the engine because a media key is starting music.
    /// Keeps the UI's video FSM in sync with the backend it did not drive.
    VideoPausedForMusic,
    /// Failure loading the video open on the Watch screen (scoped, unlike `VideoError`).
    VideoWatchError {
        video_id: String,
        message: String,
    },
    VideoError(String),
    StatusBanner(String),
}

/// Instantiable background engine coordinating network, storage, proxy, playback, and downloads.
pub struct AppEngine {
    pub(super) rt: Runtime,
    pub(super) data_dir: PathBuf,
    /// Where native-video muxed downloads are staged for a `file://` player:
    /// NSH's data directory on Android, its cache directory on Linux.
    #[cfg(any(target_os = "android", target_os = "linux"))]
    pub(super) native_stage_dir: PathBuf,
    pub(super) provider: Arc<HybridMusicProvider>,
    #[allow(dead_code)]
    pub(super) player_fetcher: Arc<PlayerScriptFetcher>,
    pub(super) remote_config: Arc<RemoteConfigSyncService>,
    pub(super) cache: Arc<SqliteCacheStore>,
    pub(super) chunks: Arc<ChunkCache>,
    pub(super) artwork: Arc<ArtworkCache>,
    pub(super) local_media: Option<Arc<LocalMediaStore>>,
    pub(super) proxy_base_url: String,
    pub(super) vault: Arc<OfflineVault>,
    pub(super) controller: Arc<PlaybackController>,
    pub(super) playback_tx: tokio::sync::mpsc::UnboundedSender<EngineCommand>,
    pub(super) updater: Arc<UpdaterService>,
    pub(super) cast_manager: Arc<CastManager>,
    pub(super) cast_discovery: Arc<Mutex<Option<CastDiscoveryService>>>,
    pub(super) room_tx: Arc<Mutex<Option<tokio::sync::mpsc::UnboundedSender<RoomTaskCmd>>>>,
    #[cfg(target_os = "android")]
    pub(super) android_bridge: Arc<crate::platform::android::AndroidMediaBridge>,
    pub(super) mutations: MutationWorker,
    pub(super) bus: EventBus,
    pub(super) auth_generation: Arc<AtomicU64>,
    pub(super) explicit_sign_out_pending: Arc<AtomicU64>,
    pub(super) tv_oauth_cancel: Arc<Mutex<Option<tokio::sync::watch::Sender<bool>>>>,
    pub(super) tv_oauth_manager: Arc<Mutex<Option<Arc<TvOAuthTokenManager>>>>,
    pub(super) atr_enabled: Arc<AtomicBool>,
    pub(super) integrations: Arc<IntegrationsService>,
    pub(super) stream_deck_stop: Arc<Mutex<Option<tokio::sync::watch::Sender<bool>>>>,
    pub(super) settings_tx: tokio::sync::mpsc::UnboundedSender<(SettingsV1, bool)>,
    pub(super) video_extractor: Arc<OnDeviceYouTubeExtractor>,
    pub(super) video_backend: Arc<dyn VideoBackend>,
    /// Last user intent for video playback (true = play). A load can take
    /// seconds, so the intent is applied again when the load completes.
    pub(super) video_desired_playing: Arc<AtomicBool>,
    /// Monotonic id of the newest video the user opened. Older, slower opens
    /// must not clobber the newer video when their extraction finishes.
    pub(super) video_open_generation: Arc<AtomicU64>,
    /// Serializes backend loads so the newest open is the one that loads last.
    pub(super) video_load_lock: Arc<tokio::sync::Mutex<()>>,
    pub(super) tx: Sender<LiveUpdate>,
    pub(super) rx: Receiver<LiveUpdate>,
}

enum EngineSlot {
    Uninitialized,
    Booting {
        queued: Vec<EngineCommand>,
    },
    Ready(Arc<AppEngine>),
    #[allow(dead_code)]
    Failed(String),
}

static ENGINE_SLOT: OnceLock<Mutex<EngineSlot>> = OnceLock::new();
static EARLY_UPDATES: OnceLock<(Sender<LiveUpdate>, Receiver<LiveUpdate>)> = OnceLock::new();

fn engine_slot() -> &'static Mutex<EngineSlot> {
    ENGINE_SLOT.get_or_init(|| Mutex::new(EngineSlot::Uninitialized))
}

fn early_updates() -> &'static (Sender<LiveUpdate>, Receiver<LiveUpdate>) {
    EARLY_UPDATES.get_or_init(unbounded)
}

impl AppEngine {
    /// Drains all pending [`LiveUpdate`]s without blocking.
    pub fn try_drain_updates(&self) -> Vec<LiveUpdate> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            out.push(ev);
        }
        out
    }
}

/// The app's NSH data and cache directories, read on the engine thread.
///
/// A packaged Android app is started by NSH's own activity, which never runs
/// the JNI host that would set these paths, so the engine must adopt the
/// directories NSH itself grants (`${dataDir}` and `${cacheDir}`) instead
/// of falling back to `ProjectDirs` under a cache directory the OS may clear.
/// On Linux the cache directory is where staged native-video playlists live:
/// NSH's GTK media element opens a `file://` source, not a remote HLS URL.
fn nsh_app_dirs() -> Option<(PathBuf, PathBuf)> {
    static DIRS: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    if let Some(dirs) = DIRS.get() {
        return Some(dirs.clone());
    }
    let data_dir = nsh_core::data_dir()?;
    let cache_dir = nsh_core::cache_dir()?;
    let dirs = (data_dir, cache_dir);
    let _ = DIRS.set(dirs.clone());
    Some(dirs)
}

/// Spawns non-blocking background initialization of [`AppEngine`] if not already booting/ready.
/// If a previous boot failed, calling `ensure_booting()` retries initialization cleanly.
fn ensure_booting_with_cmd(mut cmd: Option<EngineCommand>) {
    let mut should_spawn = false;
    let ready_engine: Option<Arc<AppEngine>> = {
        let mut slot = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
        match &mut *slot {
            EngineSlot::Ready(eng) => Some(eng.clone()),
            EngineSlot::Booting { queued } => {
                if let Some(c) = cmd.take() {
                    queued.push(c);
                }
                None
            }
            EngineSlot::Uninitialized | EngineSlot::Failed(_) => {
                let mut queued = Vec::new();
                if let Some(c) = cmd.take() {
                    queued.push(c);
                }
                *slot = EngineSlot::Booting { queued };
                should_spawn = true;
                None
            }
        }
    };

    if let Some(eng) = ready_engine {
        if let Some(c) = cmd {
            eng.dispatch(c);
        }
        return;
    }

    let nsh_dirs = nsh_app_dirs();

    if should_spawn
        && let Err(err) = std::thread::Builder::new()
            .name("raag-engine-boot".into())
            .spawn(move || match AppEngine::boot(nsh_dirs) {
                Ok(engine) => {
                    let eng = Arc::new(engine);
                    let pending = {
                        let mut slot = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
                        let old = std::mem::replace(&mut *slot, EngineSlot::Ready(eng.clone()));
                        match old {
                            EngineSlot::Booting { queued } => queued,
                            _ => Vec::new(),
                        }
                    };
                    for queued_cmd in pending {
                        eng.dispatch(queued_cmd);
                    }
                }
                Err(err) => {
                    log::error!("AppEngine background boot failed: {err}");
                    let pending = {
                        let mut slot = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
                        let old = std::mem::replace(&mut *slot, EngineSlot::Failed(err.clone()));
                        match old {
                            EngineSlot::Booting { queued } => queued,
                            _ => Vec::new(),
                        }
                    };
                    let (early_tx, _) = early_updates();
                    let _sent = early_tx
                        .send(LiveUpdate::StatusBanner(format!(
                            "Engine startup failed: {err}"
                        )))
                        .is_ok();
                    for queued_cmd in pending {
                        match queued_cmd {
                            EngineCommand::LoadHome | EngineCommand::LoadHomeWithMood { .. } => {
                                let _sent = early_tx
                                    .send(LiveUpdate::HomeMoodLoaded {
                                        mood: None,
                                        chips: Vec::new(),
                                        result: Err(err.clone()),
                                    })
                                    .is_ok();
                            }
                            EngineCommand::Search {
                                generation, query, ..
                            } => {
                                let _sent = early_tx
                                    .send(LiveUpdate::SearchLoaded {
                                        generation,
                                        query,
                                        result: Err(err.clone()),
                                        plays: HashMap::new(),
                                    })
                                    .is_ok();
                            }
                            _ => {}
                        }
                    }
                }
            })
    {
        log::error!("failed to spawn raag-engine-boot thread: {err}");
    }
}

/// Drains pending updates from the global background [`AppEngine`] without blocking the UI thread.
pub fn try_drain_updates() -> Vec<LiveUpdate> {
    let mut out = Vec::new();
    let (_, early_rx) = early_updates();
    while let Ok(ev) = early_rx.try_recv() {
        out.push(ev);
    }

    let ready_engine = {
        let slot = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
        match &*slot {
            EngineSlot::Ready(eng) => Some(eng.clone()),
            _ => None,
        }
    };
    if let Some(eng) = ready_engine {
        out.extend(eng.try_drain_updates());
    }
    out
}

/// Dispatches an [`EngineCommand`] to the global background [`AppEngine`] without blocking.
pub fn dispatch(cmd: EngineCommand) {
    ensure_booting_with_cmd(Some(cmd));
}
