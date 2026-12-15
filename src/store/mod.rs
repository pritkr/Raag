//! Domain-scoped reactive NSH store decomposed into independent `global::<Slice>()`
//! signals so high-frequency playback ticks (250ms) never invalidate unrelated screens.
//!
//! Reactive signal topology:
//! - `global::<PlaybackSlice>()` — player state, queue, lyrics, shortcuts, native audio
//! - `global::<CatalogSlice>()` — home shelves, explore, moods, search, collections, entity nav
//! - `global::<LibrarySlice>()` — liked tracks, playlists, history, cache stats, offline vault
//! - `global::<MutationSlice>()` — optimistic mutation state & rollback
//! - `global::<SettingsSlice>()` — theme, auth & TV OAuth sheet, DSP, remote config, PO-token
//! - `global::<UiSlice>()` — tab navigation history, sidebars, action sheets, status toast
//! - `global::<RoomsSlice>()` — Listen Together room state
//! - `global::<LocalMediaSlice>()` — local folder roots, tracks, scan progress
//! - `global::<UpdaterSlice>()` — release channel & update lifecycle
//! - `global::<CastSlice>()` — Cast picker sheet, discovered devices, active cast session

mod app_actions;
mod catalog_actions;
pub mod catalog_slice;
pub mod library_slice;
pub mod local_media_slice;
pub mod mutation_slice;
mod playback_actions;
pub mod playback_slice;
pub mod rooms_slice;
pub mod settings_slice;
pub mod ui_slice;
pub mod updater_slice;
mod video_actions;
pub mod video_slice;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, RwLock};
use std::time::Duration;

use nsh_core::prelude::*;
use resonance_contract::{
    CastDevice, CastSessionState, LocalFolderRoot, MAX_VOLUME, UpdateChannel,
};

use crate::live_engine::{self, EngineCommand, LiveUpdate};

pub use app_actions::*;
pub use catalog_actions::*;
pub use catalog_slice::{CatalogSlice, EntityRoute, SearchFilter, SidebarPlaylist};
pub use library_slice::{LibraryFilter, LibrarySlice};
pub use local_media_slice::{
    LocalAlbumGroup, LocalArtistGroup, LocalLibrarySubTab, LocalMediaSlice,
};
pub use mutation_slice::MutationSlice;
pub use playback_actions::*;
pub use playback_slice::{AudioDriverSnapshot, PlaybackSlice, ShortcutAction, map_shortcut_key};
pub use rooms_slice::{ListenTogetherSubMode, RoomsSlice};
pub use settings_slice::{AppearancePreset, AudioDspCapability, SettingsSlice, ThemeChoice};
pub use ui_slice::{AppTab, DesktopSidePanel, NowPlayingTab, SettingsSection, UiSlice, VideoTab};
pub use updater_slice::UpdaterSlice;
pub use video_actions::*;
pub use video_slice::{VideoLibrarySubTab, VideoSlice, WatchSidebarTab};

/// Isolated Cast discovery and active-session state slice.
#[derive(Debug, Clone, Default)]
pub struct CastSlice {
    pub sheet_open: bool,
    pub devices: Vec<CastDevice>,
    pub session: CastSessionState,
}

/// Creates a component-scoped `Signal<T>` that stays reactively synced to a store projection.
pub fn synced_signal<T: Clone + PartialEq + 'static>(read: impl Fn() -> T + 'static) -> Signal<T> {
    let sig = signal(read());
    effect(move || {
        let next = read();
        if sig.get_untracked() != next {
            sig.set(next);
        }
    });
    sig
}

static FIXTURE_MODE_FLAG: AtomicBool = AtomicBool::new(false);
static PROXY_BASE_URL: OnceLock<RwLock<String>> = OnceLock::new();

fn proxy_base_lock() -> &'static RwLock<String> {
    PROXY_BASE_URL.get_or_init(|| RwLock::new("http://127.0.0.1:0".to_owned()))
}

pub fn set_proxy_base_url(base_url: impl Into<String>) {
    if let Ok(mut guard) = proxy_base_lock().write() {
        *guard = base_url.into().trim_end_matches('/').to_owned();
    }
}

pub fn proxy_stream_url(video_id: &str) -> String {
    let base = proxy_base_lock()
        .read()
        .map(|g| g.clone())
        .unwrap_or_else(|_| "http://127.0.0.1:0".to_owned());
    if video_id.starts_with("local:") {
        return format!("{base}/local/{video_id}");
    }
    let itag = if is_fixture_mode() {
        251
    } else {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            140
        }
        #[cfg(not(any(target_os = "macos", target_os = "ios")))]
        {
            251
        }
    };
    format!("{base}/stream/{video_id}?itag={itag}")
}

/// Normalizes a remote artwork URL and, when the live `LoopbackProxy` is running,
/// routes it through `/artwork?url=...` for L1/L2 caching, connection pooling, and retries.
pub fn resolve_artwork_url(raw: Option<String>) -> Option<String> {
    resolve_artwork_url_sized(raw, None)
}

/// Like resolve_artwork_url, but rewrites Google CDN / ytimg URLs to a
/// size bucket matched to the display slot (CSS px x2 for retina) so rows
/// never download 544px art for a 44px tile. Buckets snap to
/// 96/160/226/320/544 to maximise proxy-cache hits across similar slots.
pub fn resolve_artwork_url_for_size(raw: Option<String>, size_px: f32) -> Option<String> {
    resolve_artwork_url_sized(raw, Some(size_px))
}

fn resolve_artwork_url_sized(raw: Option<String>, size_px: Option<f32>) -> Option<String> {
    let url = raw?;
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = if let Some(rest) = trimmed.strip_prefix("//") {
        format!("https://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("http://")
        && !rest.starts_with("127.0.0.1")
        && !rest.starts_with("localhost")
    {
        format!("https://{rest}")
    } else {
        trimmed.to_owned()
    };

    let normalized = match size_px {
        Some(px) => sized_artwork_url(&normalized, px),
        None => normalized,
    };

    if is_fixture_mode() || !normalized.starts_with("http") {
        return Some(normalized);
    }
    if normalized.starts_with("http://127.0.0.1") || normalized.starts_with("http://localhost") {
        return Some(normalized);
    }
    // Android forbids cleartext for the platform (Java) image loader, so a
    // loopback `http://127.0.0.1/artwork` URL never loads there. Thumbnails are
    // public https assets; fetch them directly instead.
    if cfg!(target_os = "android") {
        return Some(normalized);
    }

    let base = proxy_base_lock()
        .read()
        .map(|g| g.clone())
        .unwrap_or_default();
    if base.starts_with("http://127.0.0.1:") && !base.ends_with(":0") {
        let mut encoded = String::with_capacity(normalized.len() * 2);
        for b in normalized.as_bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    encoded.push(*b as char);
                }
                _ => {
                    use std::fmt::Write;
                    if let Err(err) = write!(encoded, "%{b:02X}") {
                        log::debug!("non-fatal error: {err}");
                    }
                }
            }
        }
        return Some(format!("{base}/artwork?url={encoded}"));
    }
    Some(normalized)
}

/// Longest-edge bucket for a display slot of size_px CSS pixels (x2 retina).
fn artwork_size_bucket(size_px: f32) -> u32 {
    let target = (size_px * 2.0).ceil();
    if target <= 96.0 {
        96
    } else if target <= 160.0 {
        160
    } else if target <= 226.0 {
        226
    } else if target <= 320.0 {
        320
    } else {
        544
    }
}

/// Rewrites a remote artwork URL to the bucket for size_px. Google CDN
/// =wW-hH... suffixes keep aspect ratio and trailing flags; =sN... suffixes
/// keep their flags; ytimg default thumbs upgrade to mq/hq. Non-remote,
/// loopback-proxy, and unknown URLs pass through unchanged.
fn sized_artwork_url(url: &str, size_px: f32) -> String {
    if !url.starts_with("http")
        || url.starts_with("http://127.0.0.1")
        || url.starts_with("http://localhost")
    {
        return url.to_owned();
    }
    let target = artwork_size_bucket(size_px);
    if url.contains("ytimg.com") {
        if url.contains("/default.jpg") {
            let name = if target >= 320 {
                "hqdefault.jpg"
            } else {
                "mqdefault.jpg"
            };
            return url.replace("/default.jpg", &format!("/{name}"));
        }
        if target >= 480 && url.contains("/mqdefault.jpg") {
            return url.replace("/mqdefault.jpg", "/hqdefault.jpg");
        }
        return url.to_owned();
    }
    if !(url.contains("googleusercontent.com") || url.contains("ggpht.com")) {
        return url.to_owned();
    }
    let Some((prefix, suffix)) = url.rsplit_once('=') else {
        return url.to_owned();
    };
    if let Some(rest) = suffix.strip_prefix('w') {
        let w_digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        let Some(after_w) = rest.strip_prefix(&w_digits) else {
            return url.to_owned();
        };
        let Some(after_h_prefix) = after_w.strip_prefix("-h") else {
            return url.to_owned();
        };
        let h_digits: String = after_h_prefix
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        let Ok(w) = w_digits.parse::<u32>() else {
            return url.to_owned();
        };
        let Ok(h) = h_digits.parse::<u32>() else {
            return url.to_owned();
        };
        if w == 0 || h == 0 {
            return url.to_owned();
        }
        let tail = &after_h_prefix[h_digits.len()..];
        let scale = target as f32 / (w.max(h) as f32);
        let new_w = ((w as f32 * scale).round() as u32).max(1);
        let new_h = ((h as f32 * scale).round() as u32).max(1);
        return format!("{prefix}=w{new_w}-h{new_h}{tail}");
    }
    if let Some(rest) = suffix.strip_prefix('s') {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            return url.to_owned();
        }
        return format!("{prefix}=s{target}{}", &rest[digits.len()..]);
    }
    url.to_owned()
}

#[cfg(test)]
mod artwork_url_tests {
    use super::{resolve_artwork_url_for_size, sized_artwork_url};

    #[test]
    fn google_wh_suffix_rewritten_to_bucket() {
        assert_eq!(
            sized_artwork_url("https://lh3.googleusercontent.com/abc=w60-h60-l90-rj", 44.0),
            "https://lh3.googleusercontent.com/abc=w96-h96-l90-rj"
        );
    }

    #[test]
    fn google_s_suffix_preserves_flags() {
        assert_eq!(
            sized_artwork_url("https://lh3.googleusercontent.com/abc=s176-c-k-no", 44.0),
            "https://lh3.googleusercontent.com/abc=s96-c-k-no"
        );
    }

    #[test]
    fn wide_suffix_keeps_aspect_ratio() {
        assert_eq!(
            sized_artwork_url(
                "https://lh3.googleusercontent.com/abc=w320-h180-l90-rj",
                400.0
            ),
            "https://lh3.googleusercontent.com/abc=w544-h306-l90-rj"
        );
    }

    #[test]
    fn ytimg_default_thumb_upgraded_by_slot() {
        assert_eq!(
            sized_artwork_url("https://i.ytimg.com/vi/x/default.jpg", 44.0),
            "https://i.ytimg.com/vi/x/mqdefault.jpg"
        );
        assert_eq!(
            sized_artwork_url("https://i.ytimg.com/vi/x/default.jpg", 220.0),
            "https://i.ytimg.com/vi/x/hqdefault.jpg"
        );
    }

    #[test]
    fn non_remote_and_loopback_urls_unchanged() {
        let data = "data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=".to_owned();
        assert_eq!(sized_artwork_url(&data, 44.0), data);
        let proxy =
            "http://127.0.0.1:9/artwork?url=https%3A%2F%2Fih3.googleusercontent.com%2Fx%3Dw60";
        assert_eq!(sized_artwork_url(proxy, 44.0), proxy);
    }

    #[test]
    fn resolve_for_size_keeps_data_uri() {
        let raw = Some("data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=".to_owned());
        assert_eq!(resolve_artwork_url_for_size(raw.clone(), 44.0), raw);
    }
}

pub fn enable_fixture_mode(enabled: bool) {
    FIXTURE_MODE_FLAG.store(enabled, Ordering::SeqCst);
}

pub fn is_fixture_mode() -> bool {
    FIXTURE_MODE_FLAG.load(Ordering::SeqCst)
}

// ── Independent Domain-Scoped Reactive Signals ───────────────────────────────

pub(crate) fn ui_signal() -> Signal<UiSlice> {
    global::<UiSlice>()
}

pub(crate) fn playback_signal() -> Signal<PlaybackSlice> {
    global::<PlaybackSlice>()
}

pub(crate) fn catalog_signal() -> Signal<CatalogSlice> {
    global::<CatalogSlice>()
}

pub(crate) fn library_signal() -> Signal<LibrarySlice> {
    global::<LibrarySlice>()
}

pub(crate) fn mutations_signal() -> Signal<MutationSlice> {
    global::<MutationSlice>()
}

pub(crate) fn settings_signal() -> Signal<SettingsSlice> {
    global::<SettingsSlice>()
}

pub(crate) fn rooms_signal() -> Signal<RoomsSlice> {
    global::<RoomsSlice>()
}

pub(crate) fn local_media_signal() -> Signal<LocalMediaSlice> {
    global::<LocalMediaSlice>()
}

pub(crate) fn updater_signal() -> Signal<UpdaterSlice> {
    global::<UpdaterSlice>()
}

pub(crate) fn cast_signal() -> Signal<CastSlice> {
    global::<CastSlice>()
}

pub(crate) fn video_signal() -> Signal<VideoSlice> {
    global::<VideoSlice>()
}

pub(crate) fn persist_settings_now(immediate: bool) {
    if is_fixture_mode() {
        return;
    }
    let playback_snap = playback_signal().with(|p| p.clone());
    let persisted = settings_signal().with(|s| s.to_persisted_settings(&playback_snap));
    live_engine::dispatch(EngineCommand::PersistSettings {
        settings: persisted,
        immediate,
    });
}

pub(crate) fn apply_nsh_appearance(choice: ThemeChoice) {
    let appearance = match choice {
        ThemeChoice::System => Appearance::System,
        ThemeChoice::Light => Appearance::Light,
        ThemeChoice::Dark => Appearance::Dark,
    };
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        set_color_scheme(appearance);
    }))
    .is_err()
    {
        log::debug!("set_color_scheme skipped outside active NSH frame");
    }
}

pub(crate) fn sync_android_back_state() {
    crate::platform::android::set_android_back_can_pop(can_go_back());
}

/// Mounts the non-blocking background live-engine update pump when NOT running in `--fixture` mode.
pub fn mount_live_engine_bridge() {
    if is_fixture_mode() {
        return;
    }
    sync_android_back_state();
    live_engine::dispatch(EngineCommand::LoadVideoHome);
    live_engine::dispatch(EngineCommand::LoadHome);
    live_engine::dispatch(EngineCommand::LoadExplore);
    live_engine::dispatch(EngineCommand::LoadLocalMedia);
    spawn(async {
        loop {
            for update in live_engine::try_drain_updates() {
                apply_live_update(update);
            }
            timer(Duration::from_millis(80)).await;
        }
    });
}

fn apply_live_update(update: LiveUpdate) {
    match update {
        LiveUpdate::Ready {
            proxy_base_url,
            snapshot,
            cache_stats,
            signed_in,
            dsp_capability,
        } => {
            set_proxy_base_url(proxy_base_url);
            // Only a backend that owns PCM can render the >100% limiter half.
            let max_volume = if dsp_capability.is_active() {
                MAX_VOLUME
            } else {
                1.0
            };
            let mut clamped_volume = None;
            playback_signal().update(|p| {
                if p.player.current_track.is_none() && snapshot.current_track.is_some() {
                    p.player = snapshot;
                }
                let before = p.player.volume;
                p.set_max_volume(max_volume);
                if (p.player.volume - before).abs() > 1e-6 {
                    clamped_volume = Some(p.player.volume);
                }
            });
            if let Some(volume) = clamped_volume {
                live_engine::dispatch(EngineCommand::SetVolume(volume));
            }
            library_signal().update(|l| l.cache_stats = cache_stats);
            settings_signal().update(|s| {
                s.signed_in = signed_in;
                s.set_dsp_capability(dsp_capability);
                if signed_in && s.account_name.is_none() {
                    s.account_name = Some("Google Account (SAPISIDHASH)".into());
                }
            });
        }
        LiveUpdate::HomeLoaded(res) => {
            if let Ok(ref sections) = res {
                let home_tracks: Vec<_> = sections
                    .iter()
                    .flat_map(|s| s.items.iter())
                    .filter_map(|i| match i {
                        resonance_contract::HomeItem::Track(t) => Some(t.clone()),
                        _ => None,
                    })
                    .take(50)
                    .collect();
                crate::platform::android::update_android_auto_tab("tab_home", home_tracks);
            }
            let (recent, liked) = library_signal().with(|l| {
                let recent: Vec<_> = l.history.iter().map(|h| h.track.clone()).collect();
                (recent, l.liked_tracks.clone())
            });
            catalog_signal().update(|c| c.apply_home_loaded(res, &recent, &liked));
        }
        LiveUpdate::HomeMoodLoaded {
            mood,
            chips,
            result,
        } => {
            if mood.is_none()
                && let Ok(ref sections) = result
            {
                let home_tracks: Vec<_> = sections
                    .iter()
                    .flat_map(|s| s.items.iter())
                    .filter_map(|i| match i {
                        resonance_contract::HomeItem::Track(t) => Some(t.clone()),
                        _ => None,
                    })
                    .take(50)
                    .collect();
                crate::platform::android::update_android_auto_tab("tab_home", home_tracks);
            }
            let (recent, liked) = library_signal().with(|l| {
                let recent: Vec<_> = l.history.iter().map(|h| h.track.clone()).collect();
                (recent, l.liked_tracks.clone())
            });
            catalog_signal()
                .update(|c| c.apply_home_mood_loaded(mood, chips, result, &recent, &liked));
        }
        LiveUpdate::ExplorePageLoaded(res) => {
            catalog_signal().update(|c| c.apply_explore_page(res));
        }
        LiveUpdate::MoodPlaylistsLoaded {
            generation,
            mood,
            result,
        } => {
            catalog_signal().update(|c| c.apply_mood_playlists_gen(generation, Some(mood), result));
        }
        LiveUpdate::AlbumEntityLoaded { generation, result } => {
            catalog_signal().update(|c| c.apply_album_loaded_gen(generation, result));
        }
        LiveUpdate::ArtistEntityLoaded { generation, result } => {
            catalog_signal().update(|c| c.apply_artist_loaded_gen(generation, result));
        }
        LiveUpdate::RelatedTracksLoaded { video_id, tracks } => {
            set_related_tracks(video_id, tracks);
        }
        LiveUpdate::SearchLoaded {
            generation,
            query,
            result,
            plays,
        } => {
            catalog_signal()
                .update(|c| c.apply_search_loaded_gen(generation, &query, result, plays));
        }
        LiveUpdate::SearchSuggestionsLoaded {
            prefix,
            suggestions,
        } => {
            catalog_signal().update(|c| c.apply_search_suggestions(&prefix, suggestions));
        }
        LiveUpdate::SearchContinuationLoaded {
            generation,
            query,
            result,
        } => {
            catalog_signal().update(|c| c.append_search_page_gen(generation, &query, result));
        }
        LiveUpdate::CollectionLoaded { generation, result } => match result {
            Ok(playlist) => {
                catalog_signal().update(|c| {
                    let _applied = c.apply_collection_loaded_gen(generation, playlist);
                });
            }
            Err(err) => {
                let mut is_current = false;
                catalog_signal().update(|c| {
                    is_current = c.apply_collection_error_gen(generation, err.clone());
                });
                if is_current {
                    ui_signal()
                        .update(|u| u.set_status_banner(format!("Collection load failed: {err}")));
                }
            }
        },
        LiveUpdate::PlaybackUpdated(mut snapshot) => {
            crate::platform::android::update_android_auto_tab(
                "tab_queue",
                snapshot.queue.items.clone(),
            );
            // `PlaybackController` is authoritative in live mode; only preserve UI-owned offline_mode.
            playback_signal().update(|p| {
                snapshot.offline_mode = p.player.offline_mode;
                p.player = snapshot;
            });
        }
        LiveUpdate::SleepTimerUpdated(state) => {
            let now_ms = resonance_core::unix_secs().saturating_mul(1000);
            playback_signal().update(|p| p.set_sleep_timer(state));
            ui_signal().update(|u| u.sleep_timer.sync_from_authoritative(state, now_ms));
        }
        LiveUpdate::AndroidBackPressed => {
            go_back();
        }
        LiveUpdate::LyricsLoaded { video_id, lyrics } => {
            playback_signal().update(|p| {
                if p.player
                    .current_track
                    .as_ref()
                    .is_some_and(|t| t.id == video_id)
                {
                    p.lyrics = lyrics;
                }
            });
        }
        LiveUpdate::PaletteExtracted { track_id, palette } => {
            playback_actions::apply_extracted_palette(&track_id, palette);
        }
        LiveUpdate::CacheStatsUpdated(stats) => {
            library_signal().update(|l| l.cache_stats = stats);
        }
        LiveUpdate::AuthUpdated { signed_in, banner } => {
            settings_signal().update(|s| s.apply_auth_updated(signed_in));
            ui_signal().update(|u| u.set_status_banner(banner));
        }
        LiveUpdate::AuthStatus(status) => {
            settings_signal().update(|s| s.apply_auth_status(status));
        }
        LiveUpdate::AccountProfileUpdated(profile) => {
            settings_signal().update(|s| s.apply_account_profile(profile));
        }
        LiveUpdate::TvOAuthDeviceCode {
            user_code,
            verification_url,
            expires_in_secs,
        } => {
            settings_signal().update(|s| {
                s.apply_tv_oauth_device_code(user_code, verification_url, expires_in_secs);
            });
        }
        LiveUpdate::TvOAuthStatus(status) => {
            settings_signal().update(|s| s.apply_tv_oauth_status(status));
        }
        LiveUpdate::TvOAuthCompleted { ok, message } => {
            settings_signal().update(|s| s.apply_tv_oauth_completed(ok, message.clone()));
            ui_signal().update(|u| u.set_status_banner(message));
        }
        LiveUpdate::RemoteConfigUpdated(status) => {
            settings_signal().update(|s| s.apply_remote_config_status(status));
        }
        LiveUpdate::PoTokenDiagnostics(diag) => {
            settings_signal().update(|s| s.po_token_diagnostics = diag);
        }
        LiveUpdate::MutationCompleted(receipt) => {
            mutations_signal().update(|m| m.complete_mutation(&receipt));
        }
        LiveUpdate::MutationFailed { command, reason } => {
            let mut p = playback_signal().get_untracked();
            let mut l = library_signal().get_untracked();
            let mut c = catalog_signal().get_untracked();
            mutations_signal().update(|m| {
                m.rollback_mutation(command, &mut p, &mut l, &mut c);
            });
            playback_signal().set(p);
            library_signal().set(l);
            catalog_signal().set(c);
            ui_signal().update(|u| u.set_status_banner(format!("Action failed: {reason}")));
        }
        LiveUpdate::DownloadsLoaded(records) => {
            crate::platform::android::update_android_auto_tab(
                "tab_downloads",
                records
                    .iter()
                    .filter(|r| r.status == resonance_contract::DownloadStatus::Completed)
                    .map(|r| r.track.clone())
                    .collect(),
            );
            library_signal().update(|l| l.set_downloads(records));
        }
        LiveUpdate::DownloadUpdated(record) => {
            library_signal().update(|l| {
                l.downloads.insert(record.video_id.clone(), record);
            });
            let completed: Vec<_> = library_signal().with(|l| {
                l.downloads
                    .values()
                    .filter(|r| r.status == resonance_contract::DownloadStatus::Completed)
                    .map(|r| r.track.clone())
                    .collect()
            });
            crate::platform::android::update_android_auto_tab("tab_downloads", completed);
        }
        LiveUpdate::DownloadRemoved(video_id) => {
            library_signal().update(|l| {
                l.downloads.remove(&video_id);
            });
            let completed: Vec<_> = library_signal().with(|l| {
                l.downloads
                    .values()
                    .filter(|r| r.status == resonance_contract::DownloadStatus::Completed)
                    .map(|r| r.track.clone())
                    .collect()
            });
            crate::platform::android::update_android_auto_tab("tab_downloads", completed);
        }
        LiveUpdate::PinnedCollectionsLoaded(list) => {
            library_signal().update(|l| l.pinned_collections = list);
        }
        LiveUpdate::LibraryLoaded(snapshot) => {
            crate::platform::android::update_android_auto_tab(
                "tab_library",
                snapshot.liked_songs.clone(),
            );
            let mut track = playback_signal().with_untracked(|p| p.player.current_track.clone());
            library_signal().update(|l| {
                l.apply_snapshot(snapshot, track.as_mut());
            });
            if let Some(t) = track {
                playback_signal().update(|p| {
                    p.player.current_track = Some(t);
                });
            }
        }
        LiveUpdate::SettingsLoaded(settings) => {
            let mut loaded_theme = ThemeChoice::System;
            let mut loaded_volume = 1.0_f32;
            let mut loaded_dsp = resonance_core::audio_dsp::DspConfig::default();
            let mut p = playback_signal().get_untracked();
            settings_signal().update(|s| {
                s.apply_persisted_settings(&settings, &mut p);
                loaded_volume = p.player.volume;
                loaded_theme = s.theme_choice;
                loaded_dsp = s.dsp_config.clone();
            });
            playback_signal().set(p);
            // Restore the persisted workspace mode; fixture/test boots keep
            // their deterministic Music default.
            if !(cfg!(test) || is_fixture_mode()) {
                let persisted_mode = settings.app_mode;
                let mode_changed = ui_signal().with(|u| u.app_mode != persisted_mode);
                if mode_changed {
                    ui_signal().update(|u| u.set_app_mode(persisted_mode));
                    sync_android_back_state();
                }
            }
            let channel = if settings.update_channel.eq_ignore_ascii_case("beta") {
                UpdateChannel::Beta
            } else {
                UpdateChannel::Stable
            };
            updater_signal().update(|u| u.set_channel(channel));
            if !settings.local_music_dirs.is_empty() {
                local_media_signal().update(|m| {
                    for dir in &settings.local_music_dirs {
                        if !dir.trim().is_empty() && !m.roots.iter().any(|r| &r.path == dir) {
                            m.roots.push(LocalFolderRoot {
                                path: dir.clone(),
                                added_at_unix_secs: 0,
                                last_scanned_unix_secs: None,
                                track_count: 0,
                            });
                        }
                    }
                });
            }
            let startup_tab = match settings.startup_screen.as_str() {
                "Explore" => AppTab::Explore,
                "Library" => AppTab::Library,
                "Listen together" => AppTab::ListenTogether,
                _ => AppTab::Home,
            };
            if startup_tab != AppTab::Home {
                ui_signal().update(|u| {
                    if u.nav_history.len() == 1 && u.nav_pos == 0 && u.active_tab == AppTab::Home {
                        u.active_tab = startup_tab;
                        u.nav_history = vec![startup_tab];
                        u.nav_pos = 0;
                    }
                });
                sync_android_back_state();
            }
            apply_nsh_appearance(loaded_theme);
            if !is_fixture_mode() {
                live_engine::dispatch(EngineCommand::SetVolume(loaded_volume));
                live_engine::dispatch(EngineCommand::SetPlaybackSpeed {
                    speed: settings.playback_speed.clamp(0.5, 2.0),
                    preserve_pitch: settings.preserve_pitch,
                });
                live_engine::dispatch(EngineCommand::SetAtrSync(settings.atr_watchtime_sync));
                live_engine::dispatch(EngineCommand::UpdateDsp(loaded_dsp));
                if settings.stream_deck_enabled || settings.discord_rpc_enabled {
                    live_engine::dispatch(EngineCommand::SyncIntegrations(
                        resonance_core::integrations::IntegrationsConfig {
                            stream_deck_enabled: settings.stream_deck_enabled,
                            lastfm_connected: false,
                            listenbrainz_connected: false,
                            listenbrainz_token: String::new(),
                            discord_rpc_enabled: settings.discord_rpc_enabled,
                        },
                    ));
                }
            }
        }
        LiveUpdate::LocalMediaLoaded { roots, tracks } => {
            local_media_signal().update(|m| {
                m.roots = roots;
                m.tracks = tracks;
                m.scan_progress.scanning = false;
            });
        }
        LiveUpdate::LocalScanProgressUpdated(progress) => {
            local_media_signal().update(|m| {
                m.scan_progress = progress;
            });
        }
        LiveUpdate::RoomSnapshotUpdated(snapshot) => {
            rooms_signal().update(|r| match snapshot {
                Some(snap) => r.set_room_snapshot(snap),
                None => r.leave_room(),
            });
        }
        LiveUpdate::RoomVoteSkipUpdated {
            votes,
            threshold,
            skipped,
        } => {
            rooms_signal().update(|r| r.set_vote_skip_status(votes, threshold, true));
            if skipped {
                ui_signal().update(|u| u.set_status_banner("Vote skip passed — skipping track"));
            }
        }
        LiveUpdate::RoomReactionReceived(emoji) => {
            rooms_signal().update(|r| r.add_reaction(emoji));
        }
        LiveUpdate::CastDevicesUpdated(devices) => {
            cast_signal().update(|c| c.devices = devices);
        }
        LiveUpdate::CastSessionUpdated(session) => {
            cast_signal().update(|c| c.session = session);
        }
        LiveUpdate::UpdaterPhaseUpdated(phase) => {
            let now = resonance_core::unix_secs();
            updater_signal().update(|u| match phase {
                resonance_contract::UpdatePhase::Available(info) => {
                    u.mark_available(info, now);
                }
                resonance_contract::UpdatePhase::UpToDate {
                    checked_at_unix_secs,
                } => {
                    u.mark_up_to_date(checked_at_unix_secs);
                }
                other => {
                    u.phase = other;
                }
            });
        }
        LiveUpdate::VideoHomeLoaded(videos) => {
            video_signal().update(|v| {
                if !videos.is_empty() {
                    v.home_videos = videos;
                }
                v.subscriptions_feed = v
                    .home_videos
                    .iter()
                    .filter(|vid| {
                        v.subscriptions
                            .iter()
                            .any(|s| s.channel_id == vid.channel_id)
                    })
                    .cloned()
                    .collect();
                v.loading_feed = false;
            });
        }
        LiveUpdate::VideoTrendingLoaded { category, videos } => {
            video_signal().update(|v| {
                if v.trending_category == category && !videos.is_empty() {
                    v.trending_videos = videos;
                }
                v.loading_feed = false;
            });
        }
        LiveUpdate::VideoShortsLoaded(shorts) => {
            video_signal().update(|v| {
                if !shorts.is_empty() {
                    v.shorts = shorts;
                }
            });
        }
        LiveUpdate::VideoSearchLoaded(results) => {
            video_signal().update(|v| {
                v.search_results = results;
                v.search_loading = false;
            });
        }
        LiveUpdate::VideoSearchSuggestionsLoaded {
            prefix,
            suggestions,
        } => {
            video_signal().update(|v| {
                if v.search_query == prefix {
                    v.search_suggestions = suggestions;
                }
            });
        }
        LiveUpdate::VideoDetailLoaded {
            detail,
            resume_secs,
            backend_snapshot,
        } => {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            video_signal().update(|v| {
                // A slower extraction for a video the user already left must
                // not replace the video they are watching now.
                if v.player.video_id.as_deref() != Some(detail.summary.id.as_str()) {
                    return;
                }
                // If the user paused while the video was loading, the load must
                // not re-assert playback when its detail finally arrives.
                let paused_while_loading = !v.player.is_playing;
                v.player.open_video(
                    detail.summary.id.clone(),
                    detail.summary.duration_secs,
                    resume_secs,
                    now_ms,
                );
                v.player.set_buffering(false, now_ms);
                if paused_while_loading {
                    v.player.is_playing = false;
                }
                // The optimistic caption choice may name a language this video
                // doesn't ship; clear it so the menu reflects reality.
                let caption_available = v.player.active_caption_lang.as_ref().is_some_and(|lang| {
                    detail
                        .captions
                        .iter()
                        .any(|c| c.lang_code.eq_ignore_ascii_case(lang))
                });
                if !caption_available {
                    v.player.active_caption_lang = None;
                }
                v.backend_status = backend_snapshot.backend_name;
                v.hwdec_active = backend_snapshot.hwdec_active;
                v.active_video_liked = v.liked_video_ids.iter().any(|x| x == &detail.summary.id);
                v.active_video_disliked =
                    v.disliked_video_ids.iter().any(|x| x == &detail.summary.id);
                v.active_video = Some(*detail);
                v.watch_opened = true;
                v.loading_watch = false;
                v.video_error = None;
                v.watch_error = None;
            });
        }
        LiveUpdate::VideoCommentsLoaded {
            video_id,
            sort,
            comments,
        } => {
            video_signal().update(|v| {
                if v.comment_sort == sort
                    && let Some(ref mut detail) = v.active_video
                    && detail.summary.id == video_id
                {
                    detail.comments = comments;
                }
            });
        }
        LiveUpdate::VideoChannelLoaded(detail) => {
            video_signal().update(|v| {
                v.active_channel = Some(*detail);
                v.loading_channel = false;
            });
        }
        LiveUpdate::VideoSubscriptionsLoaded(subs) => {
            video_signal().update(|v| {
                v.subscriptions = subs;
                v.subscriptions_feed = v
                    .home_videos
                    .iter()
                    .filter(|vid| {
                        v.subscriptions
                            .iter()
                            .any(|s| s.channel_id == vid.channel_id)
                    })
                    .cloned()
                    .collect();
            });
        }
        LiveUpdate::VideoWatchHistoryLoaded(hist) => {
            video_signal().update(|v| v.watch_history = hist);
        }
        LiveUpdate::VideoDownloadsLoaded(downloads) => {
            video_signal().update(|v| v.video_downloads = downloads);
        }
        LiveUpdate::VideoBackendUpdated(snap) => {
            video_signal().update(|v| {
                v.backend_status = snap.backend_name;
                v.hwdec_active = snap.hwdec_active;
            });
        }
        LiveUpdate::VideoPausedForMusic => {
            // An OS media key is starting music, and the engine paused the
            // video backend. Apply it to the local FSM so the card/controls
            // show paused and the next tap dispatches Play.
            video_signal().update(|v| {
                v.player.is_playing = false;
                v.player.is_holding_2x = false;
                v.player.hold_2x_pressed_at_ms = None;
            });
        }
        LiveUpdate::VideoWatchError { video_id, message } => {
            // Ignore a slow failure for a video the user already left.
            let still_open =
                video_signal().with(|v| v.player.video_id.as_deref() == Some(video_id.as_str()));
            if still_open {
                video_signal().update(|v| {
                    v.loading_watch = false;
                    v.watch_error = Some(message.clone());
                });
                ui_signal().update(|u| u.set_status_banner(message));
            }
        }
        LiveUpdate::VideoError(err) => {
            video_signal().update(|v| {
                v.loading_watch = false;
                v.loading_feed = false;
                v.loading_channel = false;
                v.video_error = Some(err.clone());
            });
            ui_signal().update(|u| u.set_status_banner(err));
        }
        LiveUpdate::StatusBanner(msg) => {
            ui_signal().update(|u| u.set_status_banner(msg));
        }
    }
}
