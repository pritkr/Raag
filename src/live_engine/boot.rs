//! Background engine bootstrap, service wiring, and event/telemetry pumps.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use crossbeam_channel::{Sender, unbounded};
use resonance_contract::{
    AppEvent, AudioBackend, AudioDspCapability, AudioTelemetry, AuthSession, CacheStore,
    CoreResult, DownloadStatus, EventBus, MediaCommand, SettingsV1, SleepTimerState, UpdateChannel,
};
use resonance_core::auth_flows::{
    TvOAuthClient, TvOAuthConfig, TvOAuthTokenManager, TvOAuthTokens,
};
use resonance_core::cache::{
    ArtworkCache, ChunkCache, DEFAULT_ARTWORK_DISK_CAP, DEFAULT_MAX_AUDIO_CACHE_BYTES,
    SqliteCacheStore, load_cached_library_snapshot, load_persisted_settings,
    save_persisted_settings,
};
use resonance_core::casting::{CastManager, CastPlaybackDelegate};
use resonance_core::innertube::auth::{EncryptedSecretFile, redact_secrets};
use resonance_core::innertube::{InnerTubeClient, MutationWorker, RemoteConfigSyncService};
use resonance_core::integrations::IntegrationsService;
use resonance_core::local_media::LocalMediaStore;
use resonance_core::lyrics::CascadeLyricsProvider;
use resonance_core::offline::{DownloadManager, OfflineVault};
use resonance_core::playback::PlaybackController;
use resonance_core::potoken::{PoTokenPipelineConfig, build_po_token_pipeline};
use resonance_core::providers::{AtrReporter, HybridMusicProvider};
use resonance_core::proxy::LoopbackProxy;
use resonance_core::sponsorblock::HttpSponsorBlockProvider;
use resonance_core::storage::{bootstrap_st1_services, resolve_app_paths};
use resonance_core::updater::UpdaterService;
use tokio::runtime::Runtime;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use super::handlers;
use super::{AppEngine, LiveUpdate};
use super::{EngineCommand, VideoPlayerCmd};
use crate::platform::{
    create_platform_auth_store, create_platform_po_token_provider, create_platform_video_backend,
    create_platform_webview_botguard_runner, platform_auth_status,
};
use resonance_core::video::OnDeviceYouTubeExtractor;

pub(super) const TV_OAUTH_TOKEN_FILE: &str = "tv_oauth_tokens.enc";
pub(super) const TV_OAUTH_KEY_FILE: &str = ".tv_oauth_vault.key";

struct PlaybackCastDelegate(Arc<PlaybackController>);

#[async_trait]
impl CastPlaybackDelegate for PlaybackCastDelegate {
    async fn pause_local(&self) -> CoreResult<()> {
        self.0.pause().await
    }

    async fn resume_local_at(&self, position_ms: u64) -> CoreResult<()> {
        if let Err(err) = self.0.seek_ms(position_ms).await {
            log::debug!("non-fatal error: {err}");
        }
        self.0.resume().await
    }
}

fn load_persisted_tv_oauth(data_dir: &Path) -> Option<Arc<TvOAuthTokenManager>> {
    let vault = EncryptedSecretFile::new(data_dir, TV_OAUTH_TOKEN_FILE, TV_OAUTH_KEY_FILE);
    let raw = match vault.load_bytes() {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return None,
        Err(e) => {
            log::warn!("failed to load encrypted TV OAuth tokens: {e}");
            return None;
        }
    };
    let tokens: TvOAuthTokens = match serde_json::from_slice(&raw) {
        Ok(t) => t,
        Err(e) => {
            log::warn!("failed to deserialize TV OAuth tokens: {e}");
            return None;
        }
    };
    let client = TvOAuthClient::new(TvOAuthConfig::from_env_or_default()).ok()?;
    Some(Arc::new(TvOAuthTokenManager::new(client, tokens)))
}

/// Moves the app onto the directories NSH grants a packaged Android app.
///
/// NSH's own activity (not this app's JNI host) starts a packaged build, so
/// `resolve_app_paths` never sees `Context.filesDir`/`cacheDir` and falls
/// back to `ProjectDirs` under a cache location. Staged media written there
/// is refused by the native video element: its capability roots are
/// `${dataDir}` and `${cacheDir}`, which NSH resolves to its per-app
/// directories. Those are also the right place for the database and
/// downloads: they survive the OS clearing caches.
#[cfg(target_os = "android")]
fn adopt_nsh_dirs(
    paths: &mut resonance_contract::AppPaths,
    (data_dir, cache_dir): (PathBuf, PathBuf),
) {
    use std::os::unix::fs::PermissionsExt;

    paths.data_dir = data_dir;
    paths.cache_dir = cache_dir;
    paths.config_dir = paths.data_dir.join("config");
    paths.downloads_dir = paths.data_dir.join("downloads");
    for dir in [
        &paths.data_dir,
        &paths.cache_dir,
        &paths.config_dir,
        &paths.downloads_dir,
    ] {
        if let Err(err) = std::fs::create_dir_all(dir) {
            log::debug!("could not create {}: {err}", dir.display());
            continue;
        }
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    let _ = std::fs::write(paths.downloads_dir.join(".nomedia"), b"");
    let _ = std::fs::write(paths.cache_dir.join(".nomedia"), b"");
}

impl AppEngine {
    /// Boots the production background engine on a dedicated Tokio runtime.
    pub fn boot(nsh_dirs: Option<(PathBuf, PathBuf)>) -> Result<Self, String> {
        let worker_threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(4, 8))
            .unwrap_or(4);
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(worker_threads)
            .enable_all()
            .thread_name("resonance-core")
            .build()
            .map_err(|e| format!("failed to build Tokio runtime: {e}"))?;

        #[allow(unused_mut)]
        let mut paths =
            resolve_app_paths().map_err(|e| format!("failed to resolve app paths: {e}"))?;
        #[cfg(target_os = "android")]
        if let Some(dirs) = nsh_dirs.clone() {
            adopt_nsh_dirs(&mut paths, dirs);
            // Register the adopted roots process-wide so audio staging and every
            // other later `resolve_app_paths` lands where NSH granted file access.
            resonance_core::storage::adopt_android_app_paths(paths.clone());
        }
        #[cfg(not(any(target_os = "android", target_os = "linux")))]
        let _ = nsh_dirs;
        let dir = paths.data_dir.clone();
        // Android reads its staged MP4 under `${dataDir}`; Linux under
        // `${cacheDir}`, which is NSH's cache directory for the app. Both are
        // roots `nsh.json` grants `capabilities.fs.read`.
        #[cfg(target_os = "android")]
        let native_stage_dir = dir.clone();
        #[cfg(target_os = "linux")]
        let native_stage_dir = nsh_dirs
            .as_ref()
            .map(|(_, cache_dir)| cache_dir.clone())
            .unwrap_or_else(|| paths.cache_dir.clone());
        #[cfg(target_os = "android")]
        if let Err(err) = crate::platform::android::ensure_downloads_dir(&dir) {
            log::debug!("non-fatal error: {err}");
        }
        #[cfg(not(target_os = "android"))]
        if let Err(err) = crate::platform::desktop::ensure_downloads_dir(&dir) {
            log::debug!("non-fatal error: {err}");
        }

        let cache = Arc::new(
            SqliteCacheStore::open(&dir).map_err(|e| format!("SQLite cache open failed: {e}"))?,
        );
        let chunks = Arc::new(
            ChunkCache::new(
                &paths.cache_dir.join("chunks"),
                cache.clone(),
                DEFAULT_MAX_AUDIO_CACHE_BYTES,
            )
            .map_err(|e| format!("ChunkCache init failed: {e}"))?,
        );
        let artwork = Arc::new(
            ArtworkCache::new(&dir, 128, DEFAULT_ARTWORK_DISK_CAP)
                .map_err(|e| format!("ArtworkCache init failed: {e}"))?,
        );
        let auth = create_platform_auth_store(&dir);
        let config_base_url = env_trimmed("RESONANCE_REMOTE_CONFIG_URL");
        let st1 = bootstrap_st1_services(&paths, cache.clone(), config_base_url)
            .map_err(|e| format!("ST-1 bootstrap failed: {e}"))?;

        let inner_client = Arc::new(
            InnerTubeClient::new(cache.clone(), auth, st1.solver.clone())
                .map_err(|e| format!("InnerTubeClient init failed: {e}"))?,
        );
        inner_client.set_player_fetcher(st1.player_fetcher.clone());
        if let Ok(matrix) = st1.remote_config.load_cached_matrix_sync() {
            inner_client.update_client_matrix(matrix);
        }

        // Single consolidated PO-Token acquisition pipeline.
        let po_pipeline = build_po_token_pipeline(PoTokenPipelineConfig {
            bgutil_url: env_trimmed("RESONANCE_POTOKEN_URL"),
            webview_runner: create_platform_webview_botguard_runner(),
            cache: Some(cache.clone()),
            custom_provider: create_platform_po_token_provider(),
            quickjs_script: env_trimmed("RESONANCE_POTOKEN_VM_SCRIPT")
                .and_then(|path| std::fs::read_to_string(path).ok()),
            probe_rustypipe_botguard: true,
            ..Default::default()
        });
        inner_client.set_po_token_provider(Some(po_pipeline));

        let provider = Arc::new(HybridMusicProvider::new(
            inner_client.clone(),
            cache.clone(),
        ));

        let proxy = rt.block_on(async {
            LoopbackProxy::start_with_caches(
                inner_client.clone(),
                chunks.clone(),
                Some(cache.clone()),
                Some(artwork.clone()),
            )
            .await
            .map(Arc::new)
            .map_err(|e| format!("LoopbackProxy start failed: {e}"))
        })?;
        let local_media = LocalMediaStore::open(&dir).ok().map(Arc::new);
        if let Some(ref local_store) = local_media {
            proxy.set_local_media_store(local_store.clone());
        }

        #[cfg(target_os = "android")]
        let (audio, android_bridge, android_auth_rx, android_dsp_capability) = {
            let bridge = Arc::new(crate::platform::android::AndroidMediaBridge::new());
            let auth_rx = bridge.take_auth_cookie_receiver();
            let host_available = crate::platform::android::android_jni_host_available();
            let audio: Arc<dyn AudioBackend> = if host_available {
                bridge.clone()
            } else {
                log::info!("Android Kotlin host not installed; using NSH native audio player");
                Arc::new(crate::platform::nsh_audio::NshAudioBackend::new())
            };
            // The Media3 processor is the only Android path that renders the boost;
            // the NSH fallback cannot, so the UI must not offer it there either.
            let capability = if host_available {
                AudioDspCapability::AndroidAudioProcessorJni
            } else {
                AudioDspCapability::ExternalUrlStreamOnly
            };
            (audio, bridge, auth_rx, capability)
        };
        #[cfg(target_os = "ios")]
        let (audio, pcm_backend, desktop_dsp_capability): (
            Arc<dyn AudioBackend>,
            Option<Arc<crate::platform::pcm_backend::PcmAudioBackend>>,
            AudioDspCapability,
        ) = {
            log::info!("iOS native AVAudioSession / MPRemoteCommandCenter bridge active");
            (
                Arc::new(crate::platform::ios::IosMediaBridge::new()),
                None,
                AudioDspCapability::ExternalUrlStreamOnly,
            )
        };
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let (audio, pcm_backend, desktop_dsp_capability): (
            Arc<dyn AudioBackend>,
            Option<Arc<crate::platform::pcm_backend::PcmAudioBackend>>,
            AudioDspCapability,
        ) = match crate::platform::pcm_backend::PcmAudioBackend::try_start_live_output(
            rt.handle().clone(),
            resonance_core::audio_dsp::DspConfig::default(),
        ) {
            Ok(pcm) => {
                let pcm_arc = Arc::new(pcm);
                log::info!("Desktop native PCM + DSP audio pipeline active (cpal + symphonia)");
                (
                    pcm_arc.clone() as Arc<dyn AudioBackend>,
                    Some(pcm_arc),
                    AudioDspCapability::NativePcmPipeline,
                )
            }
            Err(reason) => {
                log::info!("Desktop PCM pipeline unavailable ({reason}); using NshAudioBackend");
                (
                    Arc::new(crate::platform::nsh_audio::NshAudioBackend::new()),
                    None,
                    AudioDspCapability::ExternalUrlStreamOnly,
                )
            }
        };

        let audio_telemetry_rx = audio.take_telemetry_receiver();
        let audio_cmd_rx = audio.take_command_receiver();

        let lyrics = Arc::new(CascadeLyricsProvider::new(
            inner_client.clone(),
            cache.clone(),
        ));
        let sponsorblock = Arc::new(HttpSponsorBlockProvider::new());
        let bus = EventBus::new(1024);
        let mutations = {
            let _guard = rt.enter();
            MutationWorker::spawn(inner_client.clone(), bus.clone())
        };
        let download_manager = Arc::new(
            DownloadManager::new(
                inner_client,
                cache.clone(),
                chunks.clone(),
                artwork.clone(),
                lyrics.clone(),
                bus.clone(),
            )
            .map_err(|e| format!("DownloadManager init failed: {e}"))?,
        );
        let vault = Arc::new(OfflineVault::new(cache.clone(), download_manager));
        if let Err(err) = rt.block_on(vault.startup_recovery()) {
            log::debug!("non-fatal error: {err}");
        }

        let mut controller_builder = PlaybackController::new(
            provider.clone(),
            audio,
            cache.clone(),
            proxy.clone(),
            lyrics,
            sponsorblock,
            bus.clone(),
        )
        .with_offline_store(cache.clone());
        if let Some(ref local_store) = local_media {
            controller_builder = controller_builder.with_local_media(local_store.clone());
        }
        let controller = Arc::new(controller_builder);

        let updater = Arc::new(UpdaterService::new(
            paths.cache_dir.clone(),
            env!("CARGO_PKG_VERSION"),
        ));
        let cast_manager = Arc::new(CastManager::new(
            proxy.addr(),
            Arc::new(PlaybackCastDelegate(controller.clone())),
        ));
        let cast_discovery = Arc::new(Mutex::new(None));
        let room_tx = Arc::new(Mutex::new(None));

        let (tx, rx) = unbounded();

        spawn_audio_pumps(&rt, &controller, &tx, audio_telemetry_rx, audio_cmd_rx);

        // Authoritative 1-second sleep timer ticker (keeps working when UI is backgrounded).
        spawn_sleep_timer_pump(&rt, &controller, &tx);

        // Forward Android hardware/gesture Back events into the NSH UI store.
        spawn_android_back_pump(&rt, &tx);

        // Dedicated FIFO playback command actor so rapid play/skip/seek/queue mutations never race.
        let (playback_tx, playback_rx) = tokio::sync::mpsc::unbounded_channel();
        {
            let ctrl = controller.clone();
            let prov = provider.clone();
            let cast = cast_manager.clone();
            let ui_tx = tx.clone();
            #[cfg(target_os = "android")]
            let bridge = android_bridge.clone();
            #[cfg(not(target_os = "android"))]
            let pcm_for_actor = pcm_backend.clone();
            rt.spawn(async move {
                handlers::playback::run_playback_actor(
                    playback_rx,
                    ctrl,
                    prov,
                    cast,
                    ui_tx,
                    #[cfg(target_os = "android")]
                    bridge,
                    #[cfg(not(target_os = "android"))]
                    pcm_for_actor,
                )
                .await;
            });
        }

        #[cfg(target_os = "android")]
        if let Some(mut auth_rx) = android_auth_rx {
            rt.spawn(async move {
                while let Some(cookie_header) = auth_rx.recv().await {
                    super::dispatch(EngineCommand::SignIn(cookie_header));
                }
            });
        }

        let auth_generation = Arc::new(AtomicU64::new(0));
        let explicit_sign_out_pending = Arc::new(AtomicU64::new(0));
        let integrations = Arc::new(IntegrationsService::new());
        let stream_deck_stop = Arc::new(Mutex::new(None));
        let tv_oauth_manager = Arc::new(Mutex::new(load_persisted_tv_oauth(&dir)));

        spawn_event_bus_forwarder(
            &rt,
            &bus,
            &controller,
            &provider,
            &tx,
            explicit_sign_out_pending.clone(),
            integrations.clone(),
            artwork.clone(),
        );

        let initial_snap = rt.block_on(controller.snapshot());
        let persisted_settings = load_persisted_settings(cache.as_ref());
        rt.block_on(controller.set_sponsorblock_enabled(persisted_settings.sponsorblock_enabled));

        let stats = cache.stats().unwrap_or_default();
        let initial_downloads = vault.list_records().unwrap_or_default();
        let current_session = provider.current_session();
        let signed_in = current_session.is_some();
        let atr_enabled = Arc::new(AtomicBool::new(persisted_settings.atr_watchtime_sync));
        {
            let _guard = rt.enter();
            let _atr_handle = AtrReporter::spawn_with_enabled(
                bus.clone(),
                mutations.clone(),
                signed_in,
                atr_enabled.clone(),
            );
        }

        let auth_status = platform_auth_status(current_session.as_ref());
        let proxy_base = format!("http://{}", proxy.addr());
        crate::store::set_proxy_base_url(&proxy_base);
        #[cfg(target_os = "android")]
        let dsp_capability = android_dsp_capability;
        #[cfg(not(target_os = "android"))]
        let dsp_capability = desktop_dsp_capability;

        let _ignored = tx
            .send(LiveUpdate::Ready {
                proxy_base_url: proxy_base.clone(),
                snapshot: initial_snap.clone(),
                cache_stats: stats,
                signed_in,
                dsp_capability,
            })
            .is_ok();
        let _ignored = tx
            .send(LiveUpdate::SettingsLoaded(persisted_settings.clone()))
            .is_ok();
        let _ignored = tx.send(LiveUpdate::AuthStatus(auth_status)).is_ok();
        let _ignored = tx
            .send(LiveUpdate::RemoteConfigUpdated(st1.remote_config.status()))
            .is_ok();
        let _ignored = tx
            .send(LiveUpdate::PoTokenDiagnostics(
                provider.po_token_diagnostics(),
            ))
            .is_ok();
        let completed_download_tracks: Vec<_> = initial_downloads
            .iter()
            .filter(|r| r.status == DownloadStatus::Completed)
            .map(|r| r.track.clone())
            .collect();
        crate::platform::ios::update_ios_carplay_tab("tab_downloads", &completed_download_tracks);
        crate::platform::android::update_android_auto_tab(
            "tab_downloads",
            completed_download_tracks,
        );
        crate::platform::ios::update_ios_carplay_tab("tab_queue", &initial_snap.queue.items);
        crate::platform::android::update_android_auto_tab(
            "tab_queue",
            initial_snap.queue.items.clone(),
        );
        let _ignored = tx
            .send(LiveUpdate::DownloadsLoaded(initial_downloads))
            .is_ok();
        let initial_pinned = vault.list_pinned_collections().unwrap_or_default();
        let _ignored = tx
            .send(LiveUpdate::PinnedCollectionsLoaded(initial_pinned))
            .is_ok();

        if let Some(ref local_store) = local_media {
            let roots = local_store.list_roots().unwrap_or_default();
            let tracks = local_store.list_tracks().unwrap_or_default();
            let _ignored = tx
                .send(LiveUpdate::LocalMediaLoaded { roots, tracks })
                .is_ok();
        }

        // Synchronous local library hydration (< 10ms) before touching the network.
        if let Some(cached_lib) = load_cached_library_snapshot(cache.as_ref()) {
            crate::platform::ios::update_ios_carplay_tab("tab_library", &cached_lib.liked_songs);
            crate::platform::android::update_android_auto_tab(
                "tab_library",
                cached_lib.liked_songs.clone(),
            );
            let _ignored = tx.send(LiveUpdate::LibraryLoaded(cached_lib)).is_ok();
        }

        if !persisted_settings.offline_mode {
            spawn_online_bootstrap(&rt, &st1.remote_config, &provider, &tx, current_session);
            // Delayed background update check (5s after boot) so startup stays instant.
            let updater_for_boot = updater.clone();
            let tx_for_upd = tx.clone();
            let channel = if persisted_settings
                .update_channel
                .eq_ignore_ascii_case("beta")
            {
                UpdateChannel::Beta
            } else {
                UpdateChannel::Stable
            };
            rt.spawn(async move {
                tokio::time::sleep(Duration::from_secs(5)).await;
                let phase = updater_for_boot.check_for_updates(channel, None).await;
                let _ignored = tx_for_upd
                    .send(LiveUpdate::UpdaterPhaseUpdated(phase))
                    .is_ok();
            });
        }

        let settings_tx = spawn_settings_persister(&rt, cache.clone());
        let video_extractor = Arc::new(OnDeviceYouTubeExtractor::new_default(false));
        let video_backend = create_platform_video_backend();

        // Hydrate local video subscriptions, history, and offline video downloads immediately.
        if let Ok(subs) = cache.video_state().list_subscriptions()
            && !subs.is_empty()
        {
            let _ignored = tx.send(LiveUpdate::VideoSubscriptionsLoaded(subs)).is_ok();
        }
        if let Ok(hist) = cache.video_state().load_watch_history(100)
            && !hist.is_empty()
        {
            let _ignored = tx.send(LiveUpdate::VideoWatchHistoryLoaded(hist)).is_ok();
        }
        if let Ok(dls) = cache.video_state().list_video_downloads()
            && !dls.is_empty()
        {
            let _ignored = tx.send(LiveUpdate::VideoDownloadsLoaded(dls)).is_ok();
        }
        let initial_video_snap = rt.block_on(video_backend.snapshot());
        let _ignored = tx
            .send(LiveUpdate::VideoBackendUpdated(initial_video_snap))
            .is_ok();

        Ok(Self {
            rt,
            data_dir: dir,
            #[cfg(any(target_os = "android", target_os = "linux"))]
            native_stage_dir,
            provider,
            player_fetcher: st1.player_fetcher,
            remote_config: st1.remote_config,
            cache,
            chunks,
            artwork,
            local_media,
            proxy_base_url: proxy_base,
            vault,
            controller,
            playback_tx,
            updater,
            cast_manager,
            cast_discovery,
            room_tx,
            #[cfg(target_os = "android")]
            android_bridge,
            mutations,
            bus,
            auth_generation,
            explicit_sign_out_pending,
            tv_oauth_cancel: Arc::new(Mutex::new(None)),
            tv_oauth_manager,
            atr_enabled,
            integrations,
            stream_deck_stop,
            settings_tx,
            video_extractor,
            video_backend,
            video_desired_playing: Arc::new(AtomicBool::new(false)),
            video_open_generation: Arc::new(AtomicU64::new(0)),
            video_load_lock: Arc::new(tokio::sync::Mutex::new(())),
            tx,
            rx,
        })
    }
}

fn env_trimmed(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn spawn_audio_pumps(
    rt: &Runtime,
    controller: &Arc<PlaybackController>,
    tx: &Sender<LiveUpdate>,
    audio_telemetry_rx: Option<UnboundedReceiver<AudioTelemetry>>,
    audio_cmd_rx: Option<UnboundedReceiver<MediaCommand>>,
) {
    // Unified full-duplex audio telemetry pump (Desktop + Android).
    if let Some(mut tel_rx) = audio_telemetry_rx {
        let ctrl = controller.clone();
        rt.spawn(async move {
            while let Some(ev) = tel_rx.recv().await {
                if let Err(e) = ctrl.handle_audio_telemetry(ev).await {
                    log::warn!(
                        "audio telemetry handler error: {}",
                        redact_secrets(&e.to_string())
                    );
                }
            }
        });
    }

    // OS media key / AVRCP / MPRIS / Media3 command pump.
    if let Some(mut cmd_rx) = audio_cmd_rx {
        let ctrl = controller.clone();
        let ui_tx = tx.clone();
        rt.spawn(async move {
            while let Some(cmd) = cmd_rx.recv().await {
                // Keychain/AVRCP/MPRIS/Media3 commands bypass the UI store, so
                // stop the video engine here before any command that starts music
                // or gives the audio session away (noisy output, focus loss).
                let starts_music = match &cmd {
                    MediaCommand::Play => ctrl.snapshot().await.current_track.is_some(),
                    MediaCommand::Next | MediaCommand::Previous => {
                        !ctrl.snapshot().await.queue.items.is_empty()
                    }
                    MediaCommand::TogglePlayPause => {
                        let snap = ctrl.snapshot().await;
                        !snap.state.is_playing() && snap.current_track.is_some()
                    }
                    MediaCommand::AudioFocusGained => ctrl.will_resume_on_audio_focus_gain().await,
                    MediaCommand::BecomingNoisy
                    | MediaCommand::AudioFocusLostTransient
                    | MediaCommand::Stop => true,
                    _ => false,
                };
                if starts_music {
                    super::dispatch(EngineCommand::VideoPlayer(VideoPlayerCmd::Pause));
                    let _ignored = ui_tx.send(LiveUpdate::VideoPausedForMusic).is_ok();
                }
                if let Err(e) = ctrl.handle_media_command(cmd).await {
                    handlers::surface_error(&ui_tx, "Media command failed", &e);
                }
            }
        });
    }
}

fn spawn_sleep_timer_pump(
    rt: &Runtime,
    controller: &Arc<PlaybackController>,
    tx: &Sender<LiveUpdate>,
) {
    let ctrl = controller.clone();
    let ui_tx = tx.clone();
    rt.spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(1));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_state = SleepTimerState::Off;
        loop {
            interval.tick().await;
            let before = ctrl.sleep_timer().await;
            if matches!(before, SleepTimerState::Countdown { .. })
                && let Err(e) = ctrl.tick_sleep_timer(1).await
            {
                log::warn!("sleep timer tick error: {}", redact_secrets(&e.to_string()));
            }
            let after = ctrl.sleep_timer().await;
            if after != last_state {
                let expired = matches!(before, SleepTimerState::Countdown { .. })
                    && matches!(after, SleepTimerState::Off);
                last_state = after;
                let _ignored = ui_tx.send(LiveUpdate::SleepTimerUpdated(after)).is_ok();
                if expired {
                    let _ignored = ui_tx
                        .send(LiveUpdate::StatusBanner(
                            "Sleep timer paused playback".into(),
                        ))
                        .is_ok();
                }
            }
        }
    });
}

fn spawn_android_back_pump(rt: &Runtime, tx: &Sender<LiveUpdate>) {
    let mut back_rx = crate::platform::android::subscribe_android_back_pressed();
    let ui_tx = tx.clone();
    rt.spawn(async move {
        while back_rx.recv().await.is_some() {
            let _ignored = ui_tx.send(LiveUpdate::AndroidBackPressed).is_ok();
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn spawn_event_bus_forwarder(
    rt: &Runtime,
    bus: &EventBus,
    controller: &Arc<PlaybackController>,
    provider: &Arc<HybridMusicProvider>,
    tx: &Sender<LiveUpdate>,
    explicit_sign_out_pending: Arc<AtomicU64>,
    integrations: Arc<IntegrationsService>,
    artwork: Arc<ArtworkCache>,
) {
    let mut bus_rx = bus.subscribe();
    let ui_tx = tx.clone();
    let ctrl = controller.clone();
    let prov = provider.clone();
    rt.spawn(async move {
        let mut last_track: Option<resonance_contract::Track> = None;
        let mut last_max_pos_ms: u64 = 0;
        let mut last_scrobbled_id: Option<String> = None;
        let mut last_notified: Option<(String, bool)> = None;

        loop {
            match bus_rx.recv().await {
                Ok(ev) => match ev {
                    AppEvent::PlayerUpdated(snap) => {
                        let is_playing = snap.state.is_playing();
                        let cur_id = snap.current_track.as_ref().map(|t| t.id.as_str());
                        let prev_id = last_track.as_ref().map(|t| t.id.as_str());

                        if cur_id != prev_id {
                            if let Some(prev) = last_track.take()
                                && last_scrobbled_id.as_deref() != Some(prev.id.as_str())
                                && (last_max_pos_ms >= 30_000
                                    || (prev.duration_ms > 0
                                        && last_max_pos_ms.saturating_mul(2) >= prev.duration_ms))
                            {
                                let svc = integrations.clone();
                                tokio::spawn(async move {
                                    svc.submit_scrobble(&prev).await;
                                });
                            }
                            last_track = snap.current_track.clone();
                            last_max_pos_ms = snap.position_ms;
                            last_scrobbled_id = None;
                            if let Some(ref cur) = snap.current_track
                                && let Some(ref art_url) = cur.artwork_url
                                && !resonance_core::palette::has_extracted_palette(&cur.id)
                            {
                                let art_cache = artwork.clone();
                                let track_id = cur.id.clone();
                                let title = cur.title.clone();
                                let url = art_url.clone();
                                let pal_tx = ui_tx.clone();
                                tokio::spawn(async move {
                                    let palette = art_cache
                                        .extract_palette_for_url(&track_id, &url)
                                        .await
                                        .unwrap_or_else(|| {
                                            resonance_core::palette::palette_for_track(
                                                &track_id, &title,
                                            )
                                        });
                                    let _ignored = pal_tx
                                        .send(LiveUpdate::PaletteExtracted { track_id, palette })
                                        .is_ok();
                                });
                            }
                        } else if let Some(ref cur) = snap.current_track {
                            last_max_pos_ms = last_max_pos_ms.max(snap.position_ms);
                            if last_scrobbled_id.as_deref() != Some(cur.id.as_str())
                                && last_max_pos_ms >= 30_000
                                && (cur.duration_ms == 0
                                    || last_max_pos_ms.saturating_mul(2) >= cur.duration_ms)
                            {
                                last_scrobbled_id = Some(cur.id.clone());
                                let svc = integrations.clone();
                                let track_clone = cur.clone();
                                tokio::spawn(async move {
                                    svc.submit_scrobble(&track_clone).await;
                                });
                            }
                        }

                        if let Some(ref cur) = snap.current_track {
                            let sig = (cur.id.clone(), is_playing);
                            if last_notified.as_ref() != Some(&sig) {
                                last_notified = Some(sig);
                                let svc = integrations.clone();
                                let track_clone = cur.clone();
                                let pos_ms = snap.position_ms;
                                tokio::spawn(async move {
                                    svc.notify_now_playing(&track_clone, pos_ms, is_playing)
                                        .await;
                                });
                            }
                        }

                        let _ignored = ui_tx.send(LiveUpdate::PlaybackUpdated(snap)).is_ok();
                    }
                    AppEvent::LyricsLoaded { video_id, lyrics } => {
                        let _ignored = ui_tx
                            .send(LiveUpdate::LyricsLoaded { video_id, lyrics })
                            .is_ok();
                    }
                    AppEvent::MutationCompleted(receipt) => {
                        let _ignored = ui_tx.send(LiveUpdate::MutationCompleted(receipt)).is_ok();
                    }
                    AppEvent::MutationFailed { command, reason } => {
                        let _ignored = ui_tx
                            .send(LiveUpdate::MutationFailed { command, reason })
                            .is_ok();
                    }
                    AppEvent::AuthStateChanged {
                        signed_in: false, ..
                    } => {
                        // Suppress the "Session expired" toast only for matched user-initiated sign-outs.
                        let was_unexpected = explicit_sign_out_pending
                            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                            .is_err();
                        if was_unexpected {
                            let _ignored = ui_tx
                                .send(LiveUpdate::AuthUpdated {
                                    signed_in: false,
                                    banner: "Session expired — please sign in again".into(),
                                })
                                .is_ok();
                        }
                    }
                    AppEvent::DownloadUpdated(rec) => {
                        let _ignored = ui_tx.send(LiveUpdate::DownloadUpdated(rec)).is_ok();
                    }
                    AppEvent::DownloadRemoved { video_id } => {
                        let _ignored = ui_tx.send(LiveUpdate::DownloadRemoved(video_id)).is_ok();
                    }
                    AppEvent::Toast { message, is_error } if is_error => {
                        let _ignored = ui_tx.send(LiveUpdate::StatusBanner(message)).is_ok();
                    }
                    _ => {}
                },
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    log::warn!(
                        "event bus lagged by {skipped} events; resyncing authoritative state"
                    );
                    let fresh_snap = ctrl.snapshot().await;
                    let _ignored = ui_tx.send(LiveUpdate::PlaybackUpdated(fresh_snap)).is_ok();
                    let status = platform_auth_status(prov.current_session().as_ref());
                    let _ignored = ui_tx.send(LiveUpdate::AuthStatus(status)).is_ok();
                    continue;
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

fn spawn_online_bootstrap(
    rt: &Runtime,
    remote_config: &Arc<RemoteConfigSyncService>,
    provider: &Arc<HybridMusicProvider>,
    tx: &Sender<LiveUpdate>,
    current_session: Option<AuthSession>,
) {
    // Background Remote Config sync + EJS player script pre-warm.
    let rc_for_sync = remote_config.clone();
    let provider_for_rc = provider.clone();
    let tx_for_rc = tx.clone();
    rt.spawn(async move {
        if let Ok(Some(matrix)) = rc_for_sync.sync_client_matrix(false).await {
            provider_for_rc.update_client_matrix(matrix);
        }
        if let Err(err) = rc_for_sync.sync_solver_manifest(false).await {
            log::debug!("non-fatal error: {err}");
        }
        provider_for_rc.warm_player_solver().await;
        let _ignored = tx_for_rc
            .send(LiveUpdate::RemoteConfigUpdated(rc_for_sync.status()))
            .is_ok();
    });

    // Async network refresh + session sync when signed in.
    if let Some(session_for_sync) = current_session {
        let provider_for_lib = provider.clone();
        let tx_for_lib = tx.clone();
        rt.spawn(async move {
            if let Err(err) = provider_for_lib.sync_session(Some(&session_for_sync)).await {
                log::debug!("non-fatal error: {err}");
            }
            if let Ok(Some(profile)) = provider_for_lib.probe_account_profile().await {
                let _ignored = tx_for_lib
                    .send(LiveUpdate::AccountProfileUpdated(Some(profile)))
                    .is_ok();
                let status = platform_auth_status(provider_for_lib.current_session().as_ref());
                let _ignored = tx_for_lib.send(LiveUpdate::AuthStatus(status)).is_ok();
            }
            let snap = provider_for_lib.refresh_and_cache_library_snapshot().await;
            let _ignored = tx_for_lib.send(LiveUpdate::LibraryLoaded(snap)).is_ok();
        });
    }
}

/// Debounced background settings persistence (250ms coalesce for sliders, immediate for toggles).
fn spawn_settings_persister(
    rt: &Runtime,
    cache: Arc<SqliteCacheStore>,
) -> UnboundedSender<(SettingsV1, bool)> {
    let (settings_tx, mut settings_rx) =
        tokio::sync::mpsc::unbounded_channel::<(SettingsV1, bool)>();
    rt.spawn(async move {
        while let Some((mut latest, immediate)) = settings_rx.recv().await {
            if !immediate {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            while let Ok((newer, _)) = settings_rx.try_recv() {
                latest = newer;
            }
            save_persisted_settings(cache.as_ref(), &latest);
        }
    });
    settings_tx
}
