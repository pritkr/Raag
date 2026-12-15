//! Public store actions and reactive readers for YouTube Video mode, multi-theme switching,
//! feeds, local subscriptions, watch history, offline video downloads, and the 9-feature player.

use resonance_contract::{
    AppMode, ArtistRef, ChannelDetail, ChannelTab, CommentSort, DownloadStatus, LocalSubscription,
    PlayerFsmAction, TouchSide, Track, TrendingCategory, VideoDetail, VideoDownloadKind,
    VideoDownloadRecord, VideoLoadRequest, VideoPlayerFsm, VideoSearchFilter, VideoSearchResults,
    VideoSponsorCategory, VideoSummary, VideoThemePreset, WatchHistoryItem,
};
use resonance_core::video::enrich::{
    export_subscriptions_newpipe_json, export_subscriptions_opml as build_subscriptions_opml,
    import_subscriptions_auto,
};
use resonance_core::video::fixture::{
    fixture_channel_detail, fixture_home_videos, fixture_search_videos, fixture_shorts_videos,
    fixture_trending_videos, fixture_video_detail, pending_video_detail,
};

use std::cell::{Cell, RefCell};

// The `<video>` element currently mounted by `video_player_stage`.
//
// Store seeks are shared by the progress slider, keyboard skips, chapters,
// SponsorBlock and resume, so routing them through one handle keeps the
// native element in sync with the FSM without adding a second player.
thread_local! {
    static NATIVE_VIDEO_SURFACE: RefCell<Option<nsh_core::element::ElementRef>> =
        const { RefCell::new(None) };
    static LAST_NATIVE_PROGRESS_SAVE_SECS: Cell<u64> = const { Cell::new(0) };
    // Press-down timestamp for tap-vs-hold detection. Kept off the reactive
    // video signal on purpose: writing that on pointer-down re-renders the
    // surface between down and up, and the release (the actual tap) is lost.
    static HOLD_2X_PRESS_START_MS: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Registers the native video element rendered by the watch screen.
pub fn register_native_video_surface(node: nsh_core::element::ElementRef) {
    NATIVE_VIDEO_SURFACE.with(|slot| *slot.borrow_mut() = Some(node));
}

fn seek_native_video_surface(position_ms: u64) {
    NATIVE_VIDEO_SURFACE.with(|slot| {
        if let Some(node) = *slot.borrow() {
            node.seek(position_ms as f64 / 1000.0);
        }
    });
}

use super::ui_slice::{AppTab, VideoTab};
use super::video_slice::{VideoLibrarySubTab, VideoSlice, WatchSidebarTab};
use super::{
    ThemeChoice, apply_nsh_appearance, is_fixture_mode, persist_settings_now, settings_signal,
    sync_android_back_state, ui_signal, video_signal,
};
use crate::live_engine::{self, EngineCommand, VideoPlayerCmd};

fn current_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ── Reactive Readers ─────────────────────────────────────────────────────────

pub fn video_snapshot() -> VideoSlice {
    video_signal().with(|v| v.clone())
}

pub fn video_player_snapshot() -> VideoPlayerFsm {
    video_signal().with(|v| v.player.clone())
}

pub fn active_video_detail() -> Option<VideoDetail> {
    video_signal().with(|v| v.active_video.clone())
}

/// True once a video watch session was actually opened (fixture previews do
/// not count), so transport keys only drive a real video player.
pub fn video_watch_opened() -> bool {
    video_signal().with(|v| v.watch_opened)
}

pub fn active_channel_detail() -> Option<ChannelDetail> {
    video_signal().with(|v| v.active_channel.clone())
}

pub fn is_channel_subscribed(channel_id: &str) -> bool {
    video_signal().with(|v| v.is_subscribed(channel_id))
}

pub fn is_in_watch_later(video_id: &str) -> bool {
    video_signal().with(|v| v.watch_later.iter().any(|w| w.id == video_id))
}

pub fn is_comment_expanded(comment_id: &str) -> bool {
    video_signal().with(|v| v.expanded_comment_ids.iter().any(|id| id == comment_id))
}

pub fn video_home_videos() -> Vec<VideoSummary> {
    video_signal().with(|v| v.filtered_home_videos())
}

pub fn video_home_category() -> String {
    video_signal().with(|v| v.home_category.clone())
}

pub fn video_trending_category() -> TrendingCategory {
    video_signal().with(|v| v.trending_category)
}

pub fn video_trending_videos() -> Vec<VideoSummary> {
    video_signal().with(|v| v.trending_videos.clone())
}

pub fn video_shorts() -> Vec<VideoSummary> {
    video_signal().with(|v| v.shorts.clone())
}

pub fn active_short_index() -> usize {
    video_signal().with(|v| v.active_short_index)
}

pub fn shorts_comments_open() -> bool {
    video_signal().with(|v| v.shorts_comments_open)
}

pub fn video_subscriptions() -> Vec<LocalSubscription> {
    video_signal().with(|v| v.subscriptions.clone())
}

pub fn video_subscriptions_feed() -> Vec<VideoSummary> {
    video_signal().with(|v| v.filtered_subscriptions_feed())
}

pub fn selected_subscription_channel() -> Option<String> {
    video_signal().with(|v| v.selected_subscription_channel.clone())
}

pub fn video_watch_history() -> Vec<WatchHistoryItem> {
    video_signal().with(|v| v.watch_history.clone())
}

pub fn video_watch_later() -> Vec<VideoSummary> {
    video_signal().with(|v| v.watch_later.clone())
}

pub fn video_downloads() -> Vec<VideoDownloadRecord> {
    video_signal().with(|v| v.video_downloads.clone())
}

pub fn video_library_subtab() -> VideoLibrarySubTab {
    video_signal().with(|v| v.library_subtab)
}

pub fn video_search_query() -> String {
    video_signal().with(|v| v.search_query.clone())
}

pub fn video_search_filter() -> VideoSearchFilter {
    video_signal().with(|v| v.search_filter)
}

pub fn video_search_results() -> VideoSearchResults {
    video_signal().with(|v| v.search_results.clone())
}

pub fn video_search_suggestions() -> Vec<String> {
    video_signal().with(|v| v.search_suggestions.clone())
}

pub fn preferred_video_quality() -> String {
    settings_signal().with(|s| s.preferred_video_quality.clone())
}

pub fn ryd_enabled() -> bool {
    settings_signal().with(|s| s.ryd_enabled)
}

pub fn background_video_audio() -> bool {
    settings_signal().with(|s| s.background_video_audio)
}

pub fn sponsorblock_categories() -> Vec<String> {
    settings_signal().with(|s| s.sponsorblock_categories.clone())
}

pub fn is_sponsorblock_category_enabled(category: VideoSponsorCategory) -> bool {
    settings_signal().with(|s| {
        s.sponsorblock_categories
            .iter()
            .any(|c| c == category.api_name())
    })
}

pub fn toggle_sponsorblock_category(category: VideoSponsorCategory) {
    let api = category.api_name();
    settings_signal().update(|s| {
        if let Some(pos) = s.sponsorblock_categories.iter().position(|c| c == api) {
            s.sponsorblock_categories.remove(pos);
        } else {
            s.sponsorblock_categories.push(api.to_owned());
        }
    });
    persist_settings_now(true);
}

pub fn default_captions_lang() -> Option<String> {
    settings_signal().with(|s| s.default_captions_lang.clone())
}

pub fn set_default_captions_lang(lang: Option<String>) {
    settings_signal().update(|s| s.default_captions_lang = lang);
    persist_settings_now(true);
}

pub fn is_video_downloaded(video_id: &str, kind: VideoDownloadKind) -> bool {
    video_signal().with(|v| {
        v.video_downloads.iter().any(|d| {
            d.video_id == video_id && d.kind == kind && d.status == DownloadStatus::Completed
        })
    })
}

pub fn toggle_video_download_pause(video_id: &str) {
    video_signal().update(|v| {
        if let Some(rec) = v
            .video_downloads
            .iter_mut()
            .find(|d| d.video_id == video_id)
        {
            rec.status = match rec.status {
                DownloadStatus::Downloading | DownloadStatus::Queued => DownloadStatus::Paused,
                DownloadStatus::Paused => DownloadStatus::Downloading,
                other => other,
            };
        }
    });
    if !is_fixture_mode() {
        live_engine::dispatch(EngineCommand::TogglePauseVideoDownload(video_id.to_owned()));
    }
}

pub fn is_video_liked(video_id: &str) -> bool {
    video_signal().with(|v| v.liked_video_ids.iter().any(|id| id == video_id))
}

pub fn is_video_disliked(video_id: &str) -> bool {
    video_signal().with(|v| v.disliked_video_ids.iter().any(|id| id == video_id))
}

pub fn open_video_summary_in_music_mode(summary: VideoSummary) {
    let track = Track {
        id: summary.id.clone(),
        title: summary.title.clone(),
        artists: vec![ArtistRef {
            id: if summary.channel_id.is_empty() {
                None
            } else {
                Some(summary.channel_id.clone())
            },
            name: summary.channel_name.clone(),
        }],
        album: None,
        duration_ms: summary.duration_secs.saturating_mul(1000),
        artwork_url: summary.thumbnail_url.clone(),
        is_explicit: false,
        is_liked: is_video_liked(&summary.id),
        is_video: true,
    };
    video_stop_background_playback();
    set_app_mode(AppMode::Music);
    super::set_tab(AppTab::NowPlaying);
    super::play_track(track);
}

// ── Mode & Multi-Theme Actions ───────────────────────────────────────────────

pub fn app_mode() -> AppMode {
    ui_signal().with(|u| u.app_mode)
}

pub fn set_app_mode(mode: AppMode) {
    ui_signal().update(|u| {
        u.set_app_mode(mode);
        if mode == AppMode::Video && u.active_tab == AppTab::Settings {
            u.active_tab = AppTab::Home;
        }
    });
    settings_signal().update(|s| s.app_mode = mode);
    persist_settings_now(true);
    sync_android_back_state();
}

pub fn active_video_tab() -> VideoTab {
    ui_signal().with(|u| u.active_video_tab)
}

pub fn set_video_tab(tab: VideoTab) {
    ui_signal().update(|u| {
        if u.active_tab == AppTab::Settings {
            u.active_tab = AppTab::Home;
        }
        u.set_app_mode(AppMode::Video);
        u.set_video_tab(tab);
    });
    sync_android_back_state();
}

pub fn open_settings_from_any_mode() {
    ui_signal().update(|u| {
        u.set_tab(AppTab::Settings);
    });
    sync_android_back_state();
}

pub fn video_theme_preset() -> VideoThemePreset {
    settings_signal().with(|s| s.video_theme_preset)
}

pub fn set_video_theme_preset(preset: VideoThemePreset) {
    let theme_choice = match preset {
        VideoThemePreset::MaterialLight => ThemeChoice::Light,
        VideoThemePreset::CinemaAmber
        | VideoThemePreset::MaterialBlack
        | VideoThemePreset::RaagAmbient => ThemeChoice::Dark,
    };
    let dynamic_bg = preset.uses_dynamic_ambient();
    settings_signal().update(|s| {
        s.video_theme_preset = preset;
        s.theme_choice = theme_choice;
        s.dynamic_background = dynamic_bg;
    });
    apply_nsh_appearance(theme_choice);
    persist_settings_now(true);
    ui_signal().update(|u| u.set_status_banner(format!("Theme switched to {}", preset.label())));
}

pub fn set_preferred_video_quality(quality: impl Into<String>) {
    let q = quality.into();
    settings_signal().update(|s| s.preferred_video_quality = q.clone());
    video_signal().update(|v| v.player.active_quality = q);
    persist_settings_now(true);
}

pub fn toggle_ryd_enabled() {
    settings_signal().update(|s| s.ryd_enabled = !s.ryd_enabled);
    persist_settings_now(true);
}

pub fn set_ryd_enabled(enabled: bool) {
    settings_signal().update(|s| s.ryd_enabled = enabled);
    persist_settings_now(true);
}

pub fn toggle_background_video_audio() {
    let next = settings_signal().with(|s| !s.background_video_audio);
    settings_signal().update(|s| s.background_video_audio = next);
    persist_settings_now(true);
}

pub fn set_background_video_audio(enabled: bool) {
    settings_signal().update(|s| s.background_video_audio = enabled);
    persist_settings_now(true);
}

// ── Feeds, Trending, Shorts, Channel & Search ────────────────────────────────

pub fn load_video_home() {
    if is_fixture_mode() {
        video_signal().update(|v| {
            v.home_videos = fixture_home_videos();
            v.loading_feed = false;
            v.video_error = None;
        });
        return;
    }
    video_signal().update(|v| {
        v.loading_feed = true;
        v.video_error = None;
    });
    live_engine::dispatch(EngineCommand::LoadVideoHome);
}

pub fn set_video_home_category(category: impl Into<String>) {
    let cat = category.into();
    video_signal().update(|v| v.home_category = cat);
}

pub fn select_trending_category(category: TrendingCategory) {
    video_signal().update(|v| {
        v.trending_category = category;
        v.loading_feed = !is_fixture_mode();
        if is_fixture_mode() {
            v.trending_videos = fixture_trending_videos(category);
        }
    });
    if !is_fixture_mode() {
        live_engine::dispatch(EngineCommand::LoadTrending(category));
    }
}

pub fn load_shorts() {
    if is_fixture_mode() {
        video_signal().update(|v| {
            v.shorts = fixture_shorts_videos();
            v.active_short_index = 0;
        });
        return;
    }
    live_engine::dispatch(EngineCommand::LoadShorts);
}

pub fn step_short(delta: i32) {
    video_signal().update(|v| {
        if v.shorts.is_empty() {
            return;
        }
        let len = v.shorts.len() as i32;
        let next = (v.active_short_index as i32 + delta).rem_euclid(len) as usize;
        v.active_short_index = next;
        v.shorts_comments_open = false;
    });
}

pub fn toggle_shorts_comments() {
    video_signal().update(|v| v.shorts_comments_open = !v.shorts_comments_open);
}

/// Pauses music when a video starts so the two playback engines never overlap.
fn pause_music_for_video() {
    let mut was_playing = false;
    super::playback_signal().update(|p| {
        let active = p.player.state.is_playing() || p.player.state.is_busy();
        was_playing = active && p.player.current_track.is_some();
        if was_playing {
            p.player.state = resonance_contract::PlayerState::Paused;
        }
    });
    if was_playing && !is_fixture_mode() {
        live_engine::dispatch(EngineCommand::Pause);
    }
}

pub fn open_video(video_id: impl Into<String>) {
    pause_music_for_video();
    let id = video_id.into();
    let now_ms = current_epoch_ms();
    let saved_secs = video_signal().with(|v| v.resume_secs_for(&id));
    let preferred_caption = default_captions_lang();

    ui_signal().update(|u| {
        if u.active_tab == AppTab::Settings {
            u.active_tab = AppTab::Home;
        }
        u.set_app_mode(AppMode::Video);
        u.set_video_tab(VideoTab::Watch);
    });
    sync_android_back_state();

    if is_fixture_mode() {
        let detail = fixture_video_detail(&id);
        let auto_caption = preferred_caption.as_ref().and_then(|lang| {
            detail
                .captions
                .iter()
                .find(|c| c.lang_code.eq_ignore_ascii_case(lang))
                .map(|c| c.lang_code.clone())
        });
        video_signal().update(|v| {
            v.player
                .open_video(id.clone(), detail.summary.duration_secs, saved_secs, now_ms);
            v.player.active_caption_lang = auto_caption;
            v.player.set_buffering(false, now_ms);
            v.record_local_watch_progress(&detail.summary, v.player.position_ms / 1000);
            let is_liked = v.liked_video_ids.iter().any(|x| x == &id);
            let is_disliked = v.disliked_video_ids.iter().any(|x| x == &id);
            v.active_video = Some(detail);
            v.watch_opened = true;
            v.loading_watch = false;
            v.video_error = None;
            v.watch_error = None;
            v.description_expanded = false;
            v.active_video_liked = is_liked;
            v.active_video_disliked = is_disliked;
            v.quality_menu_open = false;
            v.speed_menu_open = false;
            v.caption_menu_open = false;
            v.skipped_sponsor_undo_secs = None;
        });
        return;
    }

    let placeholder = pending_video_detail(&id);
    // Captions are reconciled against the real caption list once the detail
    // arrives; optimistically reflect the user's preferred language.
    let auto_caption = preferred_caption.clone();
    let preferred_quality = preferred_video_quality();
    let ryd = ryd_enabled();
    let sponsorblock = super::player_snapshot().sponsorblock_enabled;
    let (comment_sort, volume, rate_centi) = video_signal().with(|v| {
        let vol = if v.player.muted {
            0
        } else {
            (v.player.volume * 100.0).round() as u8
        };
        let rate = (v.player.base_rate * 100.0).round() as u16;
        (v.comment_sort, vol, rate)
    });
    video_signal().update(|v| {
        v.loading_watch = true;
        v.video_error = None;
        v.watch_error = None;
        v.description_expanded = false;
        v.active_video_liked = v.liked_video_ids.iter().any(|x| x == &id);
        v.active_video_disliked = v.disliked_video_ids.iter().any(|x| x == &id);
        v.quality_menu_open = false;
        v.speed_menu_open = false;
        v.caption_menu_open = false;
        v.skipped_sponsor_undo_secs = None;
        v.player.open_video(
            id.clone(),
            placeholder.summary.duration_secs,
            saved_secs,
            now_ms,
        );
        v.player.active_quality = preferred_quality.clone();
        v.player.active_caption_lang = auto_caption;
        v.player.set_buffering(true, now_ms);
        v.active_video = Some(placeholder);
        v.watch_opened = true;
    });
    live_engine::dispatch(EngineCommand::OpenVideo {
        video_id: id,
        resume_override_secs: if saved_secs >= 5 {
            Some(saved_secs)
        } else {
            None
        },
        preferred_quality,
        ryd_enabled: ryd,
        sponsorblock_enabled: sponsorblock,
        default_captions_lang: preferred_caption,
        comment_sort,
        volume,
        rate_centi,
    });
}

pub fn open_channel(channel_id: impl Into<String>) {
    let id = channel_id.into();
    ui_signal().update(|u| {
        if u.active_tab == AppTab::Settings {
            u.active_tab = AppTab::Home;
        }
        u.set_app_mode(AppMode::Video);
        u.set_video_tab(VideoTab::Channel);
    });
    sync_android_back_state();

    let local = fixture_channel_detail(&id);
    if is_fixture_mode() {
        video_signal().update(|v| {
            v.active_channel = Some(local);
            v.channel_tab = ChannelTab::Videos;
            v.loading_channel = false;
        });
        return;
    }

    video_signal().update(|v| {
        v.loading_channel = true;
        v.channel_tab = ChannelTab::Videos;
        v.active_channel = Some(local);
    });
    live_engine::dispatch(EngineCommand::LoadChannel {
        channel_id: id,
        tab: ChannelTab::Videos,
    });
}

pub fn set_channel_tab(tab: ChannelTab) {
    let channel_id = video_signal().with(|v| {
        v.active_channel
            .as_ref()
            .map(|c| c.id.clone())
            .unwrap_or_default()
    });
    video_signal().update(|v| v.channel_tab = tab);
    if !is_fixture_mode() && !channel_id.is_empty() {
        live_engine::dispatch(EngineCommand::LoadChannel { channel_id, tab });
    }
}

pub fn set_video_search_query(query: impl Into<String>) {
    let q = query.into();
    video_signal().update(|v| v.search_query = q.clone());
    if q.trim().is_empty() {
        video_signal().update(|v| v.search_suggestions.clear());
    } else if is_fixture_mode() {
        let lower = q.trim().to_lowercase();
        let suggs: Vec<String> = fixture_home_videos()
            .into_iter()
            .map(|v| v.title)
            .filter(|t| t.to_lowercase().contains(&lower))
            .take(6)
            .collect();
        video_signal().update(|v| v.search_suggestions = suggs);
    } else if q.trim().len() >= 2 {
        live_engine::dispatch(EngineCommand::VideoSearchSuggestions { prefix: q });
    }
}

pub fn set_video_search_filter(filter: VideoSearchFilter) {
    video_signal().update(|v| v.search_filter = filter);
    submit_video_search();
}

pub fn submit_video_search() {
    let (query, filter) =
        video_signal().with(|v| (v.search_query.trim().to_owned(), v.search_filter));
    if query.is_empty() {
        return;
    }
    ui_signal().update(|u| {
        if u.active_tab == AppTab::Settings {
            u.active_tab = AppTab::Home;
        }
        u.set_app_mode(AppMode::Video);
        u.set_video_tab(VideoTab::VideoSearch);
    });
    if is_fixture_mode() {
        let res = fixture_search_videos(&query, filter);
        video_signal().update(|v| {
            v.search_results = res;
            v.search_loading = false;
            v.search_suggestions.clear();
        });
        return;
    }
    video_signal().update(|v| {
        v.search_loading = true;
        v.search_suggestions.clear();
    });
    live_engine::dispatch(EngineCommand::SearchVideos { query, filter });
}

// ── Subscriptions, Watch Later, History & Offline Video Downloads ────────────

pub fn set_subscription_channel_filter(channel_id: Option<String>) {
    video_signal().update(|v| v.selected_subscription_channel = channel_id);
}

pub fn set_video_library_subtab(subtab: VideoLibrarySubTab) {
    video_signal().update(|v| v.library_subtab = subtab);
}

pub fn toggle_watch_later(video: VideoSummary) {
    let mut added = false;
    video_signal().update(|v| {
        if let Some(pos) = v.watch_later.iter().position(|w| w.id == video.id) {
            v.watch_later.remove(pos);
            added = false;
        } else {
            v.watch_later.insert(0, video.clone());
            added = true;
        }
    });
    ui_signal().update(|u| {
        u.set_status_banner(if added {
            format!("Saved \"{}\" to Watch Later", video.title)
        } else {
            format!("Removed \"{}\" from Watch Later", video.title)
        });
    });
}

pub fn toggle_subscribe_channel(sub: LocalSubscription) {
    let mut now_subscribed = false;
    video_signal().update(|v| {
        if let Some(pos) = v
            .subscriptions
            .iter()
            .position(|s| s.channel_id == sub.channel_id)
        {
            v.subscriptions.remove(pos);
            now_subscribed = false;
        } else {
            v.subscriptions.insert(0, sub.clone());
            now_subscribed = true;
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
    });
    ui_signal().update(|u| {
        u.set_status_banner(if now_subscribed {
            format!("Subscribed to {}", sub.name)
        } else {
            format!("Unsubscribed from {}", sub.name)
        });
    });
    if !is_fixture_mode() {
        live_engine::dispatch(EngineCommand::ToggleSubscribeChannel(sub));
    }
}

pub fn clear_video_history() {
    video_signal().update(|v| {
        v.watch_history.clear();
        for card in &mut v.home_videos {
            card.watch_progress_secs = 0;
        }
    });
    ui_signal().update(|u| u.set_status_banner("Watch history cleared"));
    if !is_fixture_mode() {
        live_engine::dispatch(EngineCommand::ClearWatchHistory);
    }
}

pub fn enqueue_video_download(video: VideoSummary, kind: VideoDownloadKind) {
    let preferred_quality = settings_signal().with(|s| s.preferred_video_quality.clone());
    let quality = match kind {
        VideoDownloadKind::AudioOnly => "Opus 160kbps".to_owned(),
        VideoDownloadKind::VideoMuxed => preferred_quality.clone(),
    };
    let fixture = is_fixture_mode();
    let total_bytes = if fixture {
        match kind {
            VideoDownloadKind::AudioOnly => 12_400_000,
            VideoDownloadKind::VideoMuxed => 68_200_000,
        }
    } else {
        0
    };
    let rec = VideoDownloadRecord {
        video_id: video.id.clone(),
        title: video.title.clone(),
        channel_name: video.channel_name.clone(),
        thumbnail_url: video.thumbnail_url.clone(),
        quality_label: quality,
        kind,
        status: if fixture {
            DownloadStatus::Completed
        } else {
            DownloadStatus::Downloading
        },
        relative_path: Some(format!(
            "downloads/video/{}.{}",
            video.id,
            match kind {
                VideoDownloadKind::AudioOnly => "opus",
                VideoDownloadKind::VideoMuxed => "mp4",
            }
        )),
        bytes_downloaded: if fixture { total_bytes } else { 0 },
        total_bytes,
        duration_secs: video.duration_secs,
        updated_at_unix_secs: resonance_core::unix_secs(),
    };
    video_signal().update(|v| {
        v.video_downloads.retain(|d| d.video_id != video.id);
        v.video_downloads.insert(0, rec.clone());
    });
    ui_signal().update(|u| {
        u.set_status_banner(if fixture {
            format!(
                "Saved \"{}\" ({}) for offline playback",
                video.title,
                match kind {
                    VideoDownloadKind::AudioOnly => "Audio",
                    VideoDownloadKind::VideoMuxed => "Video",
                }
            )
        } else {
            format!(
                "Downloading \"{}\" ({})…",
                video.title,
                match kind {
                    VideoDownloadKind::AudioOnly => "Audio",
                    VideoDownloadKind::VideoMuxed => "Video",
                }
            )
        });
    });
    if !fixture {
        live_engine::dispatch(EngineCommand::EnqueueVideoDownload {
            video,
            kind,
            preferred_quality,
        });
    }
}

pub fn delete_video_download(video_id: impl Into<String>) {
    let id = video_id.into();
    video_signal().update(|v| v.video_downloads.retain(|d| d.video_id != id));
    ui_signal().update(|u| u.set_status_banner("Removed offline download"));
    if !is_fixture_mode() {
        live_engine::dispatch(EngineCommand::DeleteVideoDownload(id));
    }
}

pub fn export_subscriptions_json() -> String {
    let subs = video_signal().with(|v| v.subscriptions.clone());
    let json = export_subscriptions_newpipe_json(&subs);
    let _ignored = crate::platform::copy_to_clipboard(&json).is_ok();
    video_signal().update(|v| v.exported_subs_json = Some(json.clone()));
    ui_signal().update(|u| {
        u.set_status_banner(format!(
            "Exported {} subscriptions (NewPipe JSON copied)",
            subs.len()
        ));
    });
    json
}

pub fn export_subscriptions_opml() -> String {
    let subs = video_signal().with(|v| v.subscriptions.clone());
    let xml = build_subscriptions_opml(&subs);
    let _ignored = crate::platform::copy_to_clipboard(&xml).is_ok();
    video_signal().update(|v| v.exported_subs_json = Some(xml.clone()));
    ui_signal().update(|u| {
        u.set_status_banner(format!(
            "Exported {} subscriptions (OPML XML copied)",
            subs.len()
        ));
    });
    xml
}

pub fn import_subscriptions_json(raw: &str) -> Result<usize, String> {
    let imported = import_subscriptions_auto(raw);
    if imported.is_empty() {
        return Err("No valid channel subscriptions found in NewPipe JSON or OPML XML".to_owned());
    }
    let count = imported.len();
    video_signal().update(|v| {
        for sub in &imported {
            if !v
                .subscriptions
                .iter()
                .any(|existing| existing.channel_id == sub.channel_id)
            {
                v.subscriptions.push(sub.clone());
            }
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
    });
    if !is_fixture_mode() {
        live_engine::dispatch(EngineCommand::ImportSubscriptionsJson(raw.to_owned()));
    }
    ui_signal().update(|u| u.set_status_banner(format!("Imported {count} subscriptions")));
    Ok(count)
}

// ── 9-Feature Video Player Actions ───────────────────────────────────────────

fn dispatch_player_action(action: PlayerFsmAction) {
    if let PlayerFsmAction::SeekMs(ms) = &action {
        seek_native_video_surface(*ms);
    }
    if is_fixture_mode() {
        return;
    }
    match action {
        PlayerFsmAction::None | PlayerFsmAction::ControlsToggled(_) => {}
        PlayerFsmAction::TogglePlayPause(playing) => {
            live_engine::dispatch(EngineCommand::VideoPlayer(if playing {
                VideoPlayerCmd::Play
            } else {
                VideoPlayerCmd::Pause
            }));
        }
        PlayerFsmAction::SetRate(rate) => {
            live_engine::dispatch(EngineCommand::VideoPlayer(VideoPlayerCmd::SetRate(rate)));
        }
        PlayerFsmAction::SeekMs(ms) => {
            live_engine::dispatch(EngineCommand::VideoPlayer(VideoPlayerCmd::SeekMs(ms)));
        }
        PlayerFsmAction::SetVolume(vol) => {
            live_engine::dispatch(EngineCommand::VideoPlayer(VideoPlayerCmd::SetVolume(vol)));
        }
        PlayerFsmAction::SetFullscreen(fs) => {
            live_engine::dispatch(EngineCommand::VideoPlayer(VideoPlayerCmd::SetFullscreen(
                fs,
            )));
        }
        PlayerFsmAction::SetPip(pip) => {
            live_engine::dispatch(EngineCommand::VideoPlayer(VideoPlayerCmd::SetPip(pip)));
        }
    }
}

pub fn video_toggle_play_pause() {
    // Space on Video home/library with nothing open must not flip a phantom
    // "video" and pause the music that is actually playing.
    // Space on Video home/library before any video was opened must not flip a
    // phantom "video" and pause the music that is actually playing.
    if !video_signal().with(|v| v.watch_opened) {
        return;
    }
    let mut playing = false;
    video_signal().update(|v| {
        v.player.is_playing = !v.player.is_playing;
        playing = v.player.is_playing;
    });
    if playing {
        pause_music_for_video();
    }
    dispatch_player_action(PlayerFsmAction::TogglePlayPause(playing));
}

pub fn video_toggle_mute() {
    let mut next_vol = 0.0_f32;
    let now_ms = current_epoch_ms();
    video_signal().update(|v| {
        v.player.muted = !v.player.muted;
        if !v.player.muted && v.player.volume <= 0.01 {
            v.player.volume = 0.85;
        }
        next_vol = if v.player.muted { 0.0 } else { v.player.volume };
        v.player.volume_hud_until_ms =
            now_ms.saturating_add(VideoPlayerFsm::VOLUME_HUD_DURATION_MS);
    });
    dispatch_player_action(PlayerFsmAction::SetVolume(next_vol));
}

pub fn video_hold_2x_start(now_ms: u64) {
    HOLD_2X_PRESS_START_MS.with(|c| c.set(Some(now_ms)));
}

pub fn video_hold_2x_check(now_ms: u64) {
    let started = HOLD_2X_PRESS_START_MS.with(Cell::get);
    let mut action = PlayerFsmAction::None;
    video_signal().update(|v| {
        v.player.hold_2x_pressed_at_ms = started;
        action = v.player.check_hold_2x_engage(now_ms);
    });
    dispatch_player_action(action);
}

pub fn video_hold_2x_end(now_ms: u64, toggle_short_tap: bool) {
    let started = HOLD_2X_PRESS_START_MS.with(Cell::take);
    let mut action = PlayerFsmAction::None;
    video_signal().update(|v| {
        v.player.hold_2x_pressed_at_ms = started;
        action = v.player.on_hold_press_end(now_ms, toggle_short_tap);
    });
    // Tapping the surface to resume is the same user intent as pressing Play;
    // it must take the audio session away from music like the button does.
    if matches!(&action, PlayerFsmAction::TogglePlayPause(true)) {
        pause_music_for_video();
    }
    dispatch_player_action(action);
}

pub fn video_volume_arrow(increase: bool, now_ms: u64) {
    let mut action = PlayerFsmAction::None;
    video_signal().update(|v| {
        action = v.player.on_volume_arrow(increase, now_ms);
    });
    dispatch_player_action(action);
}

pub fn video_set_volume(volume: f32) {
    let clamped = volume.clamp(0.0, 1.0);
    let now_ms = current_epoch_ms();
    video_signal().update(|v| {
        v.player.volume = clamped;
        v.player.muted = clamped <= 0.001;
        v.player.volume_hud_until_ms =
            now_ms.saturating_add(VideoPlayerFsm::VOLUME_HUD_DURATION_MS);
    });
    dispatch_player_action(PlayerFsmAction::SetVolume(clamped));
}

pub fn video_arrow_skip(forward: bool, now_ms: u64) {
    let mut action = PlayerFsmAction::None;
    video_signal().update(|v| {
        action = v.player.on_arrow_skip(forward, now_ms);
    });
    dispatch_player_action(action);
}

pub fn video_seek_ms(position_ms: u64) {
    let mut clamped = position_ms;
    video_signal().update(|v| {
        if v.player.duration_ms > 0 {
            clamped = position_ms.min(v.player.duration_ms);
        }
        v.player.position_ms = clamped;
        if let Some(ref detail) = v.active_video {
            let summary = detail.summary.clone();
            v.record_local_watch_progress(&summary, clamped / 1000);
        }
    });
    dispatch_player_action(PlayerFsmAction::SeekMs(clamped));
}

pub fn video_scrub_hover(hover_ms: Option<u64>) {
    video_signal().update(|v| {
        let chapters = v
            .active_video
            .as_ref()
            .map(|d| d.chapters.clone())
            .unwrap_or_default();
        let sb = v
            .active_video
            .as_ref()
            .and_then(|d| d.best_storyboard().cloned());
        v.player.on_scrub_hover(hover_ms, &chapters, sb.as_ref());
    });
}

pub fn video_mobile_tap(side: TouchSide, now_ms: u64) {
    let mut action = PlayerFsmAction::None;
    video_signal().update(|v| {
        action = v.player.on_mobile_tap(side, now_ms);
    });
    dispatch_player_action(action);
}

pub fn video_toggle_fullscreen() {
    let mut action = PlayerFsmAction::None;
    video_signal().update(|v| {
        action = v.player.on_toggle_fullscreen();
    });
    dispatch_player_action(action);
}

pub fn video_toggle_pip() {
    let mut action = PlayerFsmAction::None;
    video_signal().update(|v| {
        action = v.player.on_toggle_pip();
    });
    dispatch_player_action(action);
}

pub fn video_set_buffering(buffering: bool, now_ms: u64) {
    video_signal().update(|v| v.player.set_buffering(buffering, now_ms));
}

/// Applies `on_load` metadata from the native `<video>` element.
pub fn video_native_loaded(duration_secs: f32) {
    log::info!("Native video element loaded ({duration_secs:.1}s)");
    let duration_ms = (duration_secs.max(0.0) * 1000.0).round() as u64;
    video_signal().update(|v| {
        if v.player.video_id.is_none() {
            return;
        }
        if duration_ms > 0 {
            v.player.duration_ms = duration_ms;
        }
        v.player.loading_started_at_ms = None;
    });
}

/// Applies `on_progress` from the native `<video>` element (real decoder clock).
pub fn video_native_progress(position_secs: f32, duration_secs: f32) {
    let position_ms = (position_secs.max(0.0) * 1000.0).round() as u64;
    let duration_ms = (duration_secs.max(0.0) * 1000.0).round() as u64;
    let now_ms = current_epoch_ms();
    let sponsor_enabled = super::player_snapshot().sponsorblock_enabled;
    let enabled_categories = sponsorblock_categories();
    let is_mobile = std::panic::catch_unwind(crate::ui::tokens::is_desktop_layout)
        .map(|desktop| !desktop)
        .unwrap_or(false);
    let mut save_secs = None;
    let mut sponsor_seek_ms = None;
    video_signal().update(|v| {
        if v.player.video_id.is_none() {
            return;
        }
        v.player.tick_ui_timers(now_ms, is_mobile);
        v.player.position_ms = position_ms;
        v.player.buffered_ms = v.player.buffered_ms.max(position_ms);
        if duration_ms > 0 {
            v.player.duration_ms = duration_ms;
        }
        v.player.loading_started_at_ms = None;

        if sponsor_enabled && let Some(detail) = v.active_video.as_ref() {
            let pos_secs = f64::from(position_secs);
            if let Some(seg) = detail.sponsor_segments.iter().find(|seg| {
                enabled_categories
                    .iter()
                    .any(|cat| cat == seg.category.api_name())
                    && seg.contains_secs(pos_secs)
            }) {
                let target_ms = (seg.end_secs * 1000.0).round() as u64;
                v.skipped_sponsor_undo_secs = Some(seg.start_secs.floor() as u64);
                v.player.skipped_sponsor_label = Some(format!("Skipped {}", seg.category.label()));
                v.player.position_ms = target_ms.min(v.player.duration_ms);
                sponsor_seek_ms = Some(v.player.position_ms);
            }
        }

        let pos_secs = position_ms / 1000;
        let due = LAST_NATIVE_PROGRESS_SAVE_SECS.with(|cell| {
            let last = cell.get();
            if pos_secs >= last.saturating_add(10) || pos_secs.saturating_add(3) < last {
                cell.set(pos_secs);
                true
            } else {
                false
            }
        });
        if due && let Some(detail) = v.active_video.as_ref() {
            save_secs = Some(detail.summary.clone());
        }
    });
    if let Some(summary) = save_secs {
        let secs = position_ms / 1000;
        video_signal().update(|v| v.record_local_watch_progress(&summary, secs));
        if !is_fixture_mode() {
            live_engine::dispatch(EngineCommand::SaveVideoProgress {
                video: summary,
                position_secs: secs,
            });
        }
    }
    if let Some(ms) = sponsor_seek_ms {
        dispatch_player_action(PlayerFsmAction::SeekMs(ms));
    }
}

/// Mirrors native `<video>` buffering into the spinner state.
pub fn video_native_buffer(buffering: bool) {
    video_set_buffering(buffering, current_epoch_ms());
}

/// The native element reached the end: rewind so Play starts over.
pub fn video_native_ended() {
    let mut ended = false;
    video_signal().update(|v| {
        if v.player.video_id.is_none() {
            return;
        }
        v.player.is_playing = false;
        v.player.position_ms = 0;
        v.player.buffered_ms = 0;
        v.player.loading_started_at_ms = None;
        ended = true;
    });
    if ended {
        // Clear the engine's remembered play intent so a later quality reload
        // cannot autoplay the finished video over music.
        dispatch_player_action(PlayerFsmAction::TogglePlayPause(false));
    }
}

/// Surfaces a native `<video>` decode/network failure without killing the screen.
pub fn video_native_error(message: impl Into<String>) {
    let message = resonance_core::innertube::auth::redact_secrets(&message.into());
    log::warn!("Native video element error: {message}");
    let still_open = video_signal().with(|v| v.player.video_id.is_some());
    if still_open {
        video_signal().update(|v| {
            v.loading_watch = false;
            v.watch_error = Some(message.clone());
            v.player.is_playing = false;
            v.player.loading_started_at_ms = None;
        });
        ui_signal().update(|u| u.set_status_banner(message));
    }
}

pub fn video_set_rate(rate: f32) {
    let clamped = rate.clamp(0.25, 2.5);
    video_signal().update(|v| {
        v.player.base_rate = clamped;
        v.speed_menu_open = false;
    });
    dispatch_player_action(PlayerFsmAction::SetRate(clamped));
}

pub fn video_set_quality(quality: impl Into<String>) {
    let q = quality.into();
    let audio_only = q.eq_ignore_ascii_case("Audio Only");
    let mut load_req: Option<VideoLoadRequest> = None;
    video_signal().update(|v| {
        v.player.active_quality = q.clone();
        v.player.audio_only = audio_only;
        v.quality_menu_open = false;
        if !is_fixture_mode()
            && !audio_only
            && let Some(ref detail) = v.active_video
            && let Some(v_stream) = detail.select_video_stream(&q)
        {
            let audio_url = if v_stream.has_audio {
                None
            } else {
                detail.best_audio_stream().map(|a| a.url.clone())
            };
            let caption_url = v.player.active_caption_lang.as_ref().and_then(|code| {
                detail
                    .captions
                    .iter()
                    .find(|c| &c.lang_code == code)
                    .map(|c| c.url.clone())
            });
            let vol = if v.player.muted {
                0
            } else {
                (v.player.volume * 100.0).round() as u8
            };
            load_req = Some(VideoLoadRequest {
                video_id: detail.summary.id.clone(),
                title: detail.summary.title.clone(),
                channel_name: detail.summary.channel_name.clone(),
                video_url: v_stream.url.clone(),
                audio_url,
                caption_url,
                start_position_ms: v.player.position_ms,
                audio_only: false,
                volume: vol,
                rate_centi: (v.player.effective_rate() * 100.0).round() as u16,
            });
        }
    });
    if !is_fixture_mode() {
        if let Some(req) = load_req {
            live_engine::dispatch(EngineCommand::VideoPlayer(VideoPlayerCmd::Load(req)));
        }
        live_engine::dispatch(EngineCommand::VideoPlayer(VideoPlayerCmd::SetAudioOnly(
            audio_only,
        )));
    }
}

pub fn video_toggle_audio_only() {
    let mut audio_only = false;
    video_signal().update(|v| {
        v.player.audio_only = !v.player.audio_only;
        audio_only = v.player.audio_only;
    });
    if !is_fixture_mode() {
        live_engine::dispatch(EngineCommand::VideoPlayer(VideoPlayerCmd::SetAudioOnly(
            audio_only,
        )));
    }
}

pub fn video_stop_background_playback() {
    video_signal().update(|v| {
        v.player.is_playing = false;
        v.player.is_pip = false;
        // Stop means stopped-and-dismissed: the background bar is shown while
        // position > 0, so leaving the position behind keeps it mounted.
        v.player.position_ms = 0;
        v.player.buffered_ms = 0;
    });
    dispatch_player_action(PlayerFsmAction::TogglePlayPause(false));
    dispatch_player_action(PlayerFsmAction::SetPip(false));
}

pub fn video_set_caption(lang_code: Option<String>) {
    let caption_url = video_signal().with(|v| {
        lang_code.as_ref().and_then(|code| {
            v.active_video
                .as_ref()
                .and_then(|d| d.captions.iter().find(|c| &c.lang_code == code))
                .map(|c| c.url.clone())
        })
    });
    video_signal().update(|v| {
        v.player.active_caption_lang = lang_code;
        v.caption_menu_open = false;
    });
    if !is_fixture_mode() {
        live_engine::dispatch(EngineCommand::VideoPlayer(VideoPlayerCmd::SetCaption(
            caption_url,
        )));
    }
}

pub fn video_save_progress_now(video_id: String, position_secs: u64) {
    let summary_opt = video_signal().with(|v| {
        v.active_video
            .as_ref()
            .filter(|d| d.summary.id == video_id)
            .map(|d| d.summary.clone())
    });
    if let Some(summary) = summary_opt {
        video_signal().update(|v| v.record_local_watch_progress(&summary, position_secs));
        if !is_fixture_mode() {
            live_engine::dispatch(EngineCommand::SaveVideoProgress {
                video: summary,
                position_secs,
            });
        }
    }
}

pub fn video_restore_resume_secs(video_id: &str, saved_secs: u64) {
    let now_ms = current_epoch_ms();
    let mut seek_to_ms = None;
    video_signal().update(|v| {
        if v.player.video_id.as_deref() == Some(video_id) {
            seek_to_ms = v.player.apply_resume_position(saved_secs, now_ms);
        }
    });
    if let Some(ms) = seek_to_ms {
        dispatch_player_action(PlayerFsmAction::SeekMs(ms));
    }
}

pub fn video_restart_from_beginning() {
    video_signal().update(|v| {
        v.player.position_ms = 0;
        v.player.dismiss_resume_toast();
        if let Some(ref detail) = v.active_video {
            let summary = detail.summary.clone();
            v.record_local_watch_progress(&summary, 0);
        }
    });
    dispatch_player_action(PlayerFsmAction::SeekMs(0));
}

pub fn video_dismiss_resume_toast() {
    video_signal().update(|v| v.player.dismiss_resume_toast());
}

/// Advances the active video playback position (used by preview/fixture clock),
/// updates transient UI timers (3s mobile controls auto-hide & resume toast expiry),
/// and applies SponsorBlock auto-skip with per-category filtering and Unskip rollback.
pub fn video_tick_advance(elapsed_ms: u64) {
    let sponsor_enabled = super::player_snapshot().sponsorblock_enabled;
    let enabled_categories = sponsorblock_categories();
    let now_ms = current_epoch_ms();
    let is_mobile = std::panic::catch_unwind(crate::ui::tokens::is_desktop_layout)
        .map(|d| !d)
        .unwrap_or(false);
    let mut sponsor_seek_ms = None;
    video_signal().update(|v| {
        v.player.tick_ui_timers(now_ms, is_mobile);
        if !v.player.is_playing || v.player.loading_started_at_ms.is_some() {
            return;
        }
        let scaled = ((elapsed_ms as f64) * f64::from(v.player.effective_rate())).round() as u64;
        let next = v.player.position_ms.saturating_add(scaled);
        if v.player.duration_ms > 0 && next >= v.player.duration_ms {
            v.player.position_ms = v.player.duration_ms;
            v.player.is_playing = false;
            return;
        }
        v.player.position_ms = next;

        if sponsor_enabled && let Some(detail) = v.active_video.as_ref() {
            let pos_secs = next as f64 / 1000.0;
            if let Some(seg) = detail.sponsor_segments.iter().find(|s| {
                enabled_categories
                    .iter()
                    .any(|cat| cat == s.category.api_name())
                    && s.contains_secs(pos_secs)
            }) {
                let target_ms = (seg.end_secs * 1000.0).round() as u64;
                v.skipped_sponsor_undo_secs = Some(seg.start_secs.floor() as u64);
                v.player.skipped_sponsor_label = Some(format!("Skipped {}", seg.category.label()));
                v.player.position_ms = target_ms.min(v.player.duration_ms);
                sponsor_seek_ms = Some(v.player.position_ms);
            }
        }
    });
    if let Some(ms) = sponsor_seek_ms {
        dispatch_player_action(PlayerFsmAction::SeekMs(ms));
    }
}

pub fn video_unskip_sponsor() {
    let mut undo_ms = None;
    video_signal().update(|v| {
        if let Some(secs) = v.skipped_sponsor_undo_secs.take() {
            let ms = secs.saturating_mul(1000);
            v.player.position_ms = ms;
            undo_ms = Some(ms);
        }
        v.player.skipped_sponsor_label = None;
    });
    if let Some(ms) = undo_ms {
        dispatch_player_action(PlayerFsmAction::SeekMs(ms));
    }
}

pub fn video_dismiss_sponsor_toast() {
    video_signal().update(|v| {
        v.player.skipped_sponsor_label = None;
        v.skipped_sponsor_undo_secs = None;
    });
}

pub fn video_set_sidebar_tab(tab: WatchSidebarTab) {
    video_signal().update(|v| v.watch_sidebar_tab = tab);
}

pub fn video_toggle_description() {
    video_signal().update(|v| v.description_expanded = !v.description_expanded);
}

pub fn video_set_comment_sort(sort: CommentSort) {
    let active_id = video_signal().with(|v| v.active_video.as_ref().map(|d| d.summary.id.clone()));
    video_signal().update(|v| v.comment_sort = sort);
    if !is_fixture_mode()
        && let Some(video_id) = active_id
    {
        live_engine::dispatch(EngineCommand::LoadVideoComments { video_id, sort });
    }
}

pub fn toggle_comment_replies(comment_id: String) {
    video_signal().update(|v| {
        if let Some(pos) = v
            .expanded_comment_ids
            .iter()
            .position(|id| id == &comment_id)
        {
            v.expanded_comment_ids.remove(pos);
        } else {
            v.expanded_comment_ids.push(comment_id);
        }
    });
}

pub fn toggle_video_like_for(video_id: String) {
    video_signal().update(|v| {
        let now_liked = if let Some(pos) = v.liked_video_ids.iter().position(|id| id == &video_id) {
            v.liked_video_ids.remove(pos);
            false
        } else {
            v.liked_video_ids.push(video_id.clone());
            v.disliked_video_ids.retain(|id| id != &video_id);
            true
        };
        if v.active_video
            .as_ref()
            .is_some_and(|d| d.summary.id == video_id)
        {
            v.active_video_liked = now_liked;
            if now_liked {
                v.active_video_disliked = false;
            }
        }
    });
}

pub fn toggle_video_dislike_for(video_id: String) {
    video_signal().update(|v| {
        let now_disliked =
            if let Some(pos) = v.disliked_video_ids.iter().position(|id| id == &video_id) {
                v.disliked_video_ids.remove(pos);
                false
            } else {
                v.disliked_video_ids.push(video_id.clone());
                v.liked_video_ids.retain(|id| id != &video_id);
                true
            };
        if v.active_video
            .as_ref()
            .is_some_and(|d| d.summary.id == video_id)
        {
            v.active_video_disliked = now_disliked;
            if now_disliked {
                v.active_video_liked = false;
            }
        }
    });
}

pub fn video_toggle_like() {
    let active_id = video_signal().with(|v| v.active_video.as_ref().map(|d| d.summary.id.clone()));
    if let Some(id) = active_id {
        toggle_video_like_for(id);
    } else {
        video_signal().update(|v| {
            v.active_video_liked = !v.active_video_liked;
            if v.active_video_liked {
                v.active_video_disliked = false;
            }
        });
    }
}

pub fn video_toggle_dislike() {
    let active_id = video_signal().with(|v| v.active_video.as_ref().map(|d| d.summary.id.clone()));
    if let Some(id) = active_id {
        toggle_video_dislike_for(id);
    } else {
        video_signal().update(|v| {
            v.active_video_disliked = !v.active_video_disliked;
            if v.active_video_disliked {
                v.active_video_liked = false;
            }
        });
    }
}

pub fn video_toggle_quality_menu() {
    video_signal().update(|v| {
        v.quality_menu_open = !v.quality_menu_open;
        v.speed_menu_open = false;
        v.caption_menu_open = false;
    });
}

pub fn video_toggle_speed_menu() {
    video_signal().update(|v| {
        v.speed_menu_open = !v.speed_menu_open;
        v.quality_menu_open = false;
        v.caption_menu_open = false;
    });
}

pub fn video_toggle_caption_menu() {
    video_signal().update(|v| {
        v.caption_menu_open = !v.caption_menu_open;
        v.quality_menu_open = false;
        v.speed_menu_open = false;
    });
}

pub fn video_close_menus() {
    video_signal().update(|v| {
        v.quality_menu_open = false;
        v.speed_menu_open = false;
        v.caption_menu_open = false;
    });
}
