//! YouTube Video domain models, deterministic 9-feature Video Player FSM, and `VideoBackend` trait.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::{CoreResult, Playlist};

/// Top-level application workspace mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppMode {
    #[default]
    Video,
    Music,
}

impl AppMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Video => "Video",
            Self::Music => "Music",
        }
    }
}

/// Multi-theme visual presets combining Cinema-First, Raag Amber dynamic ambient,
/// Material Pitch Black (OLED), and Material Clean Light.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoThemePreset {
    /// Cinema-first obsidian canvas + Raag warm amber accent + thumbnail dynamic ambient glow.
    #[default]
    CinemaAmber,
    /// Material pitch-black OLED surface with restrained chrome and dynamic ambient off.
    MaterialBlack,
    /// Material clean light surface with crisp high-contrast cards.
    MaterialLight,
    /// Classic Raag full dynamic artwork ambient mode.
    RaagAmbient,
}

impl VideoThemePreset {
    pub fn all() -> &'static [Self] {
        &[
            Self::CinemaAmber,
            Self::MaterialBlack,
            Self::MaterialLight,
            Self::RaagAmbient,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::CinemaAmber => "Cinema Amber",
            Self::MaterialBlack => "Material Black",
            Self::MaterialLight => "Material Light",
            Self::RaagAmbient => "Raag Ambient",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::CinemaAmber => "Cinema-first obsidian & Raag amber with dynamic ambient glow",
            Self::MaterialBlack => "Pure OLED pitch black with crisp Material surfaces",
            Self::MaterialLight => "Clean daylight Material canvas with high-contrast cards",
            Self::RaagAmbient => "Full artwork-driven Raag ambient glass atmosphere",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::CinemaAmber => "cinema-amber",
            Self::MaterialBlack => "material-black",
            Self::MaterialLight => "material-light",
            Self::RaagAmbient => "raag-ambient",
        }
    }

    pub fn from_key(key: &str) -> Self {
        match key {
            "material-black" => Self::MaterialBlack,
            "material-light" => Self::MaterialLight,
            "raag-ambient" => Self::RaagAmbient,
            _ => Self::CinemaAmber,
        }
    }

    pub fn uses_dynamic_ambient(self) -> bool {
        matches!(self, Self::CinemaAmber | Self::RaagAmbient)
    }

    pub fn forced_scheme(self) -> Option<&'static str> {
        match self {
            Self::CinemaAmber | Self::MaterialBlack => Some("dark"),
            Self::MaterialLight => Some("light"),
            Self::RaagAmbient => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoSummary {
    pub id: String,
    pub title: String,
    pub channel_id: String,
    pub channel_name: String,
    pub channel_avatar_url: Option<String>,
    pub thumbnail_url: Option<String>,
    pub duration_secs: u64,
    pub view_count: u64,
    pub published_text: String,
    pub is_short: bool,
    pub is_live: bool,
    #[serde(default)]
    pub watch_progress_secs: u64,
}

impl VideoSummary {
    pub fn duration_label(&self) -> String {
        if self.is_live {
            return "LIVE".to_owned();
        }
        format_video_secs(self.duration_secs)
    }

    pub fn views_label(&self) -> String {
        format_compact_count(self.view_count, "views")
    }

    pub fn progress_ratio(&self) -> f32 {
        if self.duration_secs == 0 || self.watch_progress_secs == 0 {
            return 0.0;
        }
        (self.watch_progress_secs as f32 / self.duration_secs as f32).clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoChapter {
    pub start_secs: u64,
    pub title: String,
    pub thumbnail_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryboardSpec {
    /// Template URL containing `$M` (sheet index) or direct sprite sheet URL.
    pub template_url: String,
    pub frame_width: u32,
    pub frame_height: u32,
    pub cols: u32,
    pub rows: u32,
    pub interval_ms: u64,
    pub frame_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryboardFrameRect {
    pub sheet_url: String,
    pub sheet_index: u32,
    pub col: u32,
    pub row: u32,
    pub x_px: u32,
    pub y_px: u32,
    pub width_px: u32,
    pub height_px: u32,
    pub frame_index: u32,
}

impl StoryboardSpec {
    /// Resolves the exact storyboard sprite sheet URL and tile crop coordinates for `position_ms`.
    pub fn resolve_frame(&self, position_ms: u64) -> Option<StoryboardFrameRect> {
        if self.cols == 0 || self.rows == 0 || self.frame_width == 0 || self.frame_height == 0 {
            return None;
        }
        let interval = self.interval_ms.max(1000);
        let max_idx = self.frame_count.saturating_sub(1);
        let frame_index = ((position_ms / interval) as u32).min(max_idx);
        let frames_per_sheet = (self.cols.saturating_mul(self.rows)).max(1);
        let sheet_index = frame_index / frames_per_sheet;
        let in_sheet = frame_index % frames_per_sheet;
        let col = in_sheet % self.cols;
        let row = in_sheet / self.cols;
        let sheet_url = self.template_url.replace("$M", &sheet_index.to_string());
        Some(StoryboardFrameRect {
            sheet_url,
            sheet_index,
            col,
            row,
            x_px: col.saturating_mul(self.frame_width),
            y_px: row.saturating_mul(self.frame_height),
            width_px: self.frame_width,
            height_px: self.frame_height,
            frame_index,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoStreamFormat {
    pub itag: u32,
    pub url: String,
    pub mime_type: String,
    pub codec: String,
    pub quality_label: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_bps: u32,
    pub content_length: u64,
    pub is_audio_only: bool,
    pub has_audio: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptionTrack {
    pub lang_code: String,
    pub label: String,
    pub url: String,
    pub is_auto_generated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoSponsorCategory {
    Sponsor,
    Intro,
    Outro,
    SelfPromo,
    Interaction,
    Preview,
    Filler,
    MusicOfftopic,
}

impl VideoSponsorCategory {
    pub fn all() -> &'static [Self] {
        &[
            Self::Sponsor,
            Self::Intro,
            Self::Outro,
            Self::SelfPromo,
            Self::Interaction,
            Self::Preview,
            Self::Filler,
            Self::MusicOfftopic,
        ]
    }

    pub fn api_name(self) -> &'static str {
        match self {
            Self::Sponsor => "sponsor",
            Self::Intro => "intro",
            Self::Outro => "outro",
            Self::SelfPromo => "selfpromo",
            Self::Interaction => "interaction",
            Self::Preview => "preview",
            Self::Filler => "filler",
            Self::MusicOfftopic => "music_offtopic",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Sponsor => "Sponsor",
            Self::Intro => "Intro",
            Self::Outro => "Outro",
            Self::SelfPromo => "Self-Promo",
            Self::Interaction => "Interaction",
            Self::Preview => "Preview",
            Self::Filler => "Filler",
            Self::MusicOfftopic => "Non-Music",
        }
    }

    pub fn from_api_name(s: &str) -> Self {
        match s {
            "intro" => Self::Intro,
            "outro" => Self::Outro,
            "selfpromo" => Self::SelfPromo,
            "interaction" => Self::Interaction,
            "preview" => Self::Preview,
            "filler" => Self::Filler,
            "music_offtopic" => Self::MusicOfftopic,
            _ => Self::Sponsor,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoSponsorSegment {
    pub category: VideoSponsorCategory,
    pub start_secs: f64,
    pub end_secs: f64,
    pub video_duration_secs: f64,
}

impl VideoSponsorSegment {
    pub fn contains_secs(&self, secs: f64) -> bool {
        secs >= self.start_secs && secs < (self.end_secs - 0.15)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoComment {
    pub id: String,
    pub author: String,
    pub author_channel_id: Option<String>,
    pub author_avatar_url: Option<String>,
    pub text: String,
    pub published_text: String,
    pub likes: u64,
    pub reply_count: u32,
    pub is_pinned: bool,
    pub is_hearted: bool,
    #[serde(default)]
    pub replies: Vec<VideoComment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommentSort {
    #[default]
    Top,
    Newest,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoDetail {
    pub summary: VideoSummary,
    pub description: String,
    pub likes: u64,
    pub dislikes: Option<u64>,
    pub subscriber_count_text: String,
    pub chapters: Vec<VideoChapter>,
    pub storyboards: Vec<StoryboardSpec>,
    pub video_streams: Vec<VideoStreamFormat>,
    pub audio_streams: Vec<VideoStreamFormat>,
    /// Adaptive HLS master playlist (video variants + separate audio rendition).
    ///
    /// This is the single URL the native video element can hand to
    /// AVPlayer / MediaPlayer / GStreamer: each of them muxes the audio
    /// rendition itself, so in-app video works without a JS signature solver.
    #[serde(default)]
    pub native_hls_url: Option<String>,
    pub captions: Vec<CaptionTrack>,
    pub related_videos: Vec<VideoSummary>,
    pub sponsor_segments: Vec<VideoSponsorSegment>,
    pub comments: Vec<VideoComment>,
    pub comment_count_text: String,
}

impl VideoDetail {
    /// Finds the active chapter title for `position_secs`.
    pub fn chapter_at(&self, position_secs: u64) -> Option<&VideoChapter> {
        let mut current = None;
        for ch in &self.chapters {
            if position_secs >= ch.start_secs {
                current = Some(ch);
            } else {
                break;
            }
        }
        current
    }

    /// Selects the highest-resolution storyboard spec for scrubbing previews.
    pub fn best_storyboard(&self) -> Option<&StoryboardSpec> {
        self.storyboards
            .iter()
            .max_by_key(|s| s.frame_width.saturating_mul(s.frame_height))
    }

    /// Resolves the best matching video format for a preferred quality label (e.g. `"1080p"` or `"Auto"`).
    pub fn select_video_stream(&self, quality_label: &str) -> Option<&VideoStreamFormat> {
        let target_height: u32 = match quality_label {
            "2160p" | "4K" => 2160,
            "1440p" => 1440,
            "1080p" => 1080,
            "720p" => 720,
            "480p" => 480,
            "360p" => 360,
            _ => 1080,
        };
        self.video_streams
            .iter()
            .filter(|s| !s.is_audio_only && s.height <= target_height)
            .max_by_key(|s| (s.height, s.fps, s.bitrate_bps))
            .or_else(|| self.video_streams.first())
    }

    /// Resolves the best *muxed* stream (video and audio in one file) for the native
    /// NSH `<video>` element, which plays a single URL on every platform.
    ///
    /// YouTube's muxed ladder stops at 720p; adaptive video-only streams are skipped
    /// here because a native video element cannot merge a separate audio track.
    pub fn native_muxed_stream(&self, quality_label: &str) -> Option<&VideoStreamFormat> {
        if quality_label.eq_ignore_ascii_case("Audio Only") {
            return None;
        }
        let target_height: u32 = match quality_label {
            "2160p" | "4K" => 2160,
            "1440p" => 1440,
            "1080p" => 1080,
            "720p" => 720,
            "480p" => 480,
            "360p" => 360,
            _ => u32::MAX,
        };
        self.video_streams
            .iter()
            .filter(|s| !s.is_audio_only && s.has_audio && s.height > 0)
            .filter(|s| s.height <= target_height)
            .max_by_key(|s| (s.height, s.fps, s.bitrate_bps))
            .or_else(|| {
                self.video_streams
                    .iter()
                    .filter(|s| !s.is_audio_only && s.has_audio)
                    .max_by_key(|s| (s.height, s.fps, s.bitrate_bps))
            })
    }

    /// URL the native video element should load.
    ///
    /// Prefers the adaptive HLS master playlist (it carries its own audio
    /// rendition); falls back to a progressive muxed format for servers that
    /// only expose one.
    pub fn native_video_url(&self, quality_label: &str) -> Option<String> {
        if quality_label.eq_ignore_ascii_case("Audio Only") {
            return None;
        }
        self.native_hls_url
            .clone()
            .filter(|url| !url.is_empty())
            .or_else(|| {
                self.native_muxed_stream(quality_label)
                    .map(|s| s.url.clone())
            })
    }

    /// Resolves the best audio stream to pair with adaptive video or Audio-Only playback.
    pub fn best_audio_stream(&self) -> Option<&VideoStreamFormat> {
        self.audio_streams
            .iter()
            .max_by_key(|s| s.bitrate_bps)
            .or_else(|| self.video_streams.iter().find(|s| s.has_audio))
    }

    /// Available distinct quality choices for the quality picker menu.
    pub fn quality_labels(&self) -> Vec<String> {
        let mut labels: Vec<(u32, String)> = self
            .video_streams
            .iter()
            .filter(|s| !s.is_audio_only && s.height > 0)
            .map(|s| (s.height, s.quality_label.clone()))
            .collect();
        labels.sort_by_key(|a| std::cmp::Reverse(a.0));
        labels.dedup_by(|a, b| a.1 == b.1);
        let mut out = vec!["Auto".to_owned()];
        out.extend(labels.into_iter().map(|(_, l)| l));
        out.push("Audio Only".to_owned());
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelTab {
    #[default]
    Videos,
    Shorts,
    Playlists,
    About,
}

impl ChannelTab {
    pub fn all() -> &'static [Self] {
        &[Self::Videos, Self::Shorts, Self::Playlists, Self::About]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Videos => "Videos",
            Self::Shorts => "Shorts",
            Self::Playlists => "Playlists",
            Self::About => "About",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelDetail {
    pub id: String,
    pub name: String,
    pub handle: String,
    pub avatar_url: Option<String>,
    pub banner_url: Option<String>,
    pub subscriber_count_text: String,
    pub description: String,
    pub verified: bool,
    pub videos: Vec<VideoSummary>,
    pub shorts: Vec<VideoSummary>,
    pub playlists: Vec<Playlist>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalSubscription {
    pub channel_id: String,
    pub name: String,
    pub avatar_url: Option<String>,
    pub subscriber_text: String,
    pub subscribed_at_unix_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchHistoryItem {
    pub video: VideoSummary,
    pub position_secs: u64,
    pub duration_secs: u64,
    pub watched_at_unix_secs: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoDownloadKind {
    VideoMuxed,
    AudioOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoDownloadRecord {
    pub video_id: String,
    pub title: String,
    pub channel_name: String,
    pub thumbnail_url: Option<String>,
    pub quality_label: String,
    pub kind: VideoDownloadKind,
    pub status: crate::DownloadStatus,
    pub relative_path: Option<String>,
    pub bytes_downloaded: u64,
    pub total_bytes: u64,
    pub duration_secs: u64,
    pub updated_at_unix_secs: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrendingCategory {
    #[default]
    Now,
    Music,
    Gaming,
    Movies,
}

impl TrendingCategory {
    pub fn all() -> &'static [Self] {
        &[Self::Now, Self::Music, Self::Gaming, Self::Movies]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Now => "Now",
            Self::Music => "Music",
            Self::Gaming => "Gaming",
            Self::Movies => "Movies",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoSearchItemType {
    #[default]
    All,
    Video,
    Channel,
    Playlist,
}

impl VideoSearchItemType {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Video => "Videos",
            Self::Channel => "Channels",
            Self::Playlist => "Playlists",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoUploadDateFilter {
    #[default]
    Any,
    Today,
    ThisWeek,
    ThisMonth,
}

impl VideoUploadDateFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::Any => "Any time",
            Self::Today => "Today",
            Self::ThisWeek => "This week",
            Self::ThisMonth => "This month",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoDurationFilter {
    #[default]
    Any,
    Short,
    Long,
}

impl VideoDurationFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::Any => "Any length",
            Self::Short => "Under 4m",
            Self::Long => "Over 20m",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoSearchSort {
    #[default]
    Relevance,
    UploadDate,
    ViewCount,
}

impl VideoSearchSort {
    pub fn label(self) -> &'static str {
        match self {
            Self::Relevance => "Relevance",
            Self::UploadDate => "Upload date",
            Self::ViewCount => "View count",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct VideoSearchFilter {
    pub item_type: VideoSearchItemType,
    pub upload_date: VideoUploadDateFilter,
    pub duration: VideoDurationFilter,
    pub sort_by: VideoSearchSort,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct VideoSearchResults {
    pub query: String,
    pub videos: Vec<VideoSummary>,
    pub channels: Vec<LocalSubscription>,
    pub playlists: Vec<Playlist>,
}

// ---------------------------------------------------------------------------
// Deterministic 9-Feature YouTube-Inspired Video Player State Machine
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TouchSide {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoPlayerFsm {
    pub video_id: Option<String>,
    pub is_playing: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub buffered_ms: u64,
    /// User-selected base speed (`0.25..=2.5`).
    pub base_rate: f32,
    /// Feature 1: Hold video / Space for temporary 2x playback.
    pub hold_2x_pressed_at_ms: Option<u64>,
    pub is_holding_2x: bool,
    /// Feature 2: Volume (`0.0..=1.0`) + on-screen HUD deadline.
    pub volume: f32,
    pub muted: bool,
    pub volume_hud_until_ms: u64,
    /// Feature 3: Arrow Left/Right 5s skip accumulating up to +/-15s within 700ms window.
    pub skip_accum_secs: i32,
    pub last_skip_event_ms: u64,
    pub skip_hud_until_ms: u64,
    /// Feature 4 & 5: Scrubbing frame preview & chapter title next to hovered timestamp.
    pub scrub_hover_ms: Option<u64>,
    pub scrub_chapter_title: Option<String>,
    pub scrub_frame: Option<StoryboardFrameRect>,
    /// Feature 7: Mobile tap toggles controls; double-tap left/right skips 10s.
    pub controls_visible: bool,
    pub controls_hide_at_ms: u64,
    pub last_touch_tap_ms: u64,
    pub last_touch_side: Option<TouchSide>,
    pub touch_skip_accum_secs: i32,
    pub touch_skip_side: Option<TouchSide>,
    pub touch_skip_until_ms: u64,
    /// Feature 8: Fullscreen & Picture-in-Picture (`i`).
    pub is_fullscreen: bool,
    pub is_pip: bool,
    /// Feature 9: Spinner shows strictly when loading takes > 300ms.
    pub loading_started_at_ms: Option<u64>,
    /// Active media options.
    pub active_quality: String,
    pub audio_only: bool,
    pub active_caption_lang: Option<String>,
    /// Feature 6: Automatic resume toast notice (`"Resumed at MM:SS"`).
    pub resumed_from_secs: Option<u64>,
    pub resume_toast_until_ms: u64,
    /// SponsorBlock toast notice.
    pub skipped_sponsor_label: Option<String>,
}

impl Default for VideoPlayerFsm {
    fn default() -> Self {
        Self {
            video_id: None,
            is_playing: false,
            position_ms: 0,
            duration_ms: 0,
            buffered_ms: 0,
            base_rate: 1.0,
            hold_2x_pressed_at_ms: None,
            is_holding_2x: false,
            volume: 0.85,
            muted: false,
            volume_hud_until_ms: 0,
            skip_accum_secs: 0,
            last_skip_event_ms: 0,
            skip_hud_until_ms: 0,
            scrub_hover_ms: None,
            scrub_chapter_title: None,
            scrub_frame: None,
            controls_visible: true,
            controls_hide_at_ms: 0,
            last_touch_tap_ms: 0,
            last_touch_side: None,
            touch_skip_accum_secs: 0,
            touch_skip_side: None,
            touch_skip_until_ms: 0,
            is_fullscreen: false,
            is_pip: false,
            loading_started_at_ms: None,
            active_quality: "Auto".to_owned(),
            audio_only: false,
            active_caption_lang: None,
            resumed_from_secs: None,
            resume_toast_until_ms: 0,
            skipped_sponsor_label: None,
        }
    }
}

/// Action emitted by [`VideoPlayerFsm`] for the playback backend (`libmpv`, Media3, or web preview).
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerFsmAction {
    None,
    TogglePlayPause(bool),
    SetRate(f32),
    SeekMs(u64),
    SetVolume(f32),
    SetFullscreen(bool),
    SetPip(bool),
    ControlsToggled(bool),
}

impl VideoPlayerFsm {
    pub const HOLD_2X_THRESHOLD_MS: u64 = 220;
    pub const ARROW_SKIP_STEP_SECS: i32 = 5;
    pub const ARROW_SKIP_MAX_SECS: i32 = 15;
    pub const ARROW_SKIP_COMBO_WINDOW_MS: u64 = 700;
    pub const VOLUME_STEP: f32 = 0.05;
    pub const VOLUME_HUD_DURATION_MS: u64 = 1200;
    pub const SKIP_HUD_DURATION_MS: u64 = 950;
    pub const DOUBLE_TAP_WINDOW_MS: u64 = 300;
    pub const TOUCH_DOUBLE_TAP_SKIP_SECS: i32 = 10;
    pub const SPINNER_DELAY_MS: u64 = 300;
    pub const CONTROLS_AUTO_HIDE_MS: u64 = 3000;
    pub const RESUME_TOAST_DURATION_MS: u64 = 4500;

    /// Effective playback rate accounting for temporary hold-to-2x boost.
    pub fn effective_rate(&self) -> f32 {
        if self.is_holding_2x {
            2.0
        } else {
            self.base_rate
        }
    }

    /// Feature 6: Computes resume timestamp (resumes between 5s and 95% completion).
    pub fn compute_resume_position_secs(saved_secs: u64, duration_secs: u64) -> u64 {
        if duration_secs == 0 || saved_secs < 5 {
            return 0;
        }
        let max_resume = (duration_secs.saturating_mul(95)) / 100;
        if saved_secs >= max_resume {
            0
        } else {
            saved_secs
        }
    }

    /// Returns `true` when video is near completion and saved resume position should clear.
    pub fn should_clear_resume(position_secs: u64, duration_secs: u64) -> bool {
        duration_secs > 0 && position_secs.saturating_mul(100) >= duration_secs.saturating_mul(95)
    }

    /// Starts loading a new video with optional saved resume timestamp.
    pub fn open_video(
        &mut self,
        video_id: String,
        duration_secs: u64,
        saved_secs: u64,
        now_ms: u64,
    ) {
        let resume_secs = Self::compute_resume_position_secs(saved_secs, duration_secs);
        self.video_id = Some(video_id);
        self.duration_ms = duration_secs.saturating_mul(1000);
        self.position_ms = resume_secs.saturating_mul(1000);
        self.buffered_ms = self.position_ms;
        self.is_playing = true;
        self.is_holding_2x = false;
        self.hold_2x_pressed_at_ms = None;
        self.skip_accum_secs = 0;
        self.touch_skip_accum_secs = 0;
        self.loading_started_at_ms = Some(now_ms);
        self.controls_visible = true;
        self.controls_hide_at_ms = now_ms.saturating_add(Self::CONTROLS_AUTO_HIDE_MS);
        self.resumed_from_secs = (resume_secs >= 5).then_some(resume_secs);
        self.resume_toast_until_ms = if resume_secs >= 5 {
            now_ms.saturating_add(Self::RESUME_TOAST_DURATION_MS)
        } else {
            0
        };
        self.skipped_sponsor_label = None;
    }

    /// Feature 6: Applies an external saved resume timestamp (e.g. from localStorage) and arms the brief indicator.
    pub fn apply_resume_position(&mut self, saved_secs: u64, now_ms: u64) -> Option<u64> {
        let dur_secs = self.duration_ms / 1000;
        let resume_secs = Self::compute_resume_position_secs(saved_secs, dur_secs);
        if resume_secs < 5 {
            return None;
        }
        let target_ms = resume_secs.saturating_mul(1000);
        self.position_ms = target_ms;
        self.resumed_from_secs = Some(resume_secs);
        self.resume_toast_until_ms = now_ms.saturating_add(Self::RESUME_TOAST_DURATION_MS);
        Some(target_ms)
    }

    /// Dismisses the automatic resume toast immediately.
    pub fn dismiss_resume_toast(&mut self) {
        self.resumed_from_secs = None;
        self.resume_toast_until_ms = 0;
    }

    /// Advances ephemeral overlay timers (mobile controls 3s auto-hide + resume toast expiry).
    pub fn tick_ui_timers(&mut self, now_ms: u64, auto_hide_controls: bool) {
        if auto_hide_controls
            && self.controls_visible
            && self.is_playing
            && self.scrub_hover_ms.is_none()
            && self.controls_hide_at_ms > 0
            && now_ms >= self.controls_hide_at_ms
        {
            self.controls_visible = false;
        }
        if self.resumed_from_secs.is_some() && now_ms >= self.resume_toast_until_ms {
            self.resumed_from_secs = None;
            self.resume_toast_until_ms = 0;
        }
    }

    /// Feature 1: Pointer-down or Space keydown begins hold-for-2x tracking.
    pub fn on_hold_press_start(&mut self, now_ms: u64) {
        if self.hold_2x_pressed_at_ms.is_none() {
            self.hold_2x_pressed_at_ms = Some(now_ms);
        }
    }

    /// Feature 1: Tick/check whether hold threshold (`220ms`) has been reached -> engage `2.0x`.
    pub fn check_hold_2x_engage(&mut self, now_ms: u64) -> PlayerFsmAction {
        if !self.is_holding_2x
            && let Some(start) = self.hold_2x_pressed_at_ms
            && now_ms.saturating_sub(start) >= Self::HOLD_2X_THRESHOLD_MS
        {
            self.is_holding_2x = true;
            return PlayerFsmAction::SetRate(2.0);
        }
        PlayerFsmAction::None
    }

    /// Feature 1: Pointer-up or Space keyup restores previous speed (or short-press toggle play/pause).
    pub fn on_hold_press_end(&mut self, now_ms: u64, toggle_on_short_tap: bool) -> PlayerFsmAction {
        let was_holding = self.is_holding_2x;
        let started = self.hold_2x_pressed_at_ms.take();
        self.is_holding_2x = false;
        if was_holding {
            return PlayerFsmAction::SetRate(self.base_rate);
        }
        if toggle_on_short_tap
            && started.is_some_and(|s| now_ms.saturating_sub(s) < Self::HOLD_2X_THRESHOLD_MS)
        {
            self.is_playing = !self.is_playing;
            return PlayerFsmAction::TogglePlayPause(self.is_playing);
        }
        PlayerFsmAction::None
    }

    /// Feature 2: Arrow Up/Down changes volume in 5% increments and shows on-screen volume HUD.
    pub fn on_volume_arrow(&mut self, increase: bool, now_ms: u64) -> PlayerFsmAction {
        let delta = if increase {
            Self::VOLUME_STEP
        } else {
            -Self::VOLUME_STEP
        };
        let next = ((self.volume + delta) * 100.0).round() / 100.0;
        self.volume = next.clamp(0.0, 1.0);
        self.muted = self.volume <= 0.001;
        self.volume_hud_until_ms = now_ms.saturating_add(Self::VOLUME_HUD_DURATION_MS);
        PlayerFsmAction::SetVolume(self.volume)
    }

    /// Feature 2: Whether the volume level HUD is currently visible.
    pub fn is_volume_hud_visible(&self, now_ms: u64) -> bool {
        now_ms < self.volume_hud_until_ms
    }

    /// Feature 3: Arrow Left/Right skips 5s; rapid presses accumulate up to 15s total burst.
    pub fn on_arrow_skip(&mut self, forward: bool, now_ms: u64) -> PlayerFsmAction {
        let dir = if forward { 1 } else { -1 };
        let within_combo = now_ms.saturating_sub(self.last_skip_event_ms)
            <= Self::ARROW_SKIP_COMBO_WINDOW_MS
            && self.skip_accum_secs.signum() == dir;

        let next_accum = if within_combo {
            (self.skip_accum_secs + dir * Self::ARROW_SKIP_STEP_SECS)
                .clamp(-Self::ARROW_SKIP_MAX_SECS, Self::ARROW_SKIP_MAX_SECS)
        } else {
            dir * Self::ARROW_SKIP_STEP_SECS
        };

        let delta_secs = if within_combo {
            next_accum - self.skip_accum_secs
        } else {
            next_accum
        };

        self.skip_accum_secs = next_accum;
        self.last_skip_event_ms = now_ms;
        self.skip_hud_until_ms = now_ms.saturating_add(Self::SKIP_HUD_DURATION_MS);

        if delta_secs != 0 {
            let delta_ms = (delta_secs as i64) * 1000;
            let next_pos = if delta_ms >= 0 {
                self.position_ms.saturating_add(delta_ms as u64)
            } else {
                self.position_ms.saturating_sub(delta_ms.unsigned_abs())
            };
            self.position_ms = if self.duration_ms > 0 {
                next_pos.min(self.duration_ms)
            } else {
                next_pos
            };
        }
        PlayerFsmAction::SeekMs(self.position_ms)
    }

    /// Feature 3: Whether the directional skip HUD is visible.
    pub fn is_skip_hud_visible(&self, now_ms: u64) -> bool {
        self.skip_accum_secs != 0 && now_ms < self.skip_hud_until_ms
    }

    /// Feature 4 & 5: Updates scrub hover timestamp, active chapter title, and storyboard frame crop.
    pub fn on_scrub_hover(
        &mut self,
        hover_ms: Option<u64>,
        chapters: &[VideoChapter],
        storyboard: Option<&StoryboardSpec>,
    ) {
        self.scrub_hover_ms = hover_ms;
        let Some(ms) = hover_ms else {
            self.scrub_chapter_title = None;
            self.scrub_frame = None;
            return;
        };
        let secs = ms / 1000;
        self.scrub_chapter_title = chapters
            .iter()
            .rfind(|c| secs >= c.start_secs)
            .map(|c| c.title.clone());
        self.scrub_frame = storyboard.and_then(|sb| sb.resolve_frame(ms));
    }

    /// Feature 7: Mobile touch tap toggles controls (never pauses); double-tap left/right skips 10s.
    pub fn on_mobile_tap(&mut self, side: TouchSide, now_ms: u64) -> PlayerFsmAction {
        let is_double_tap = self.last_touch_side == Some(side)
            && now_ms.saturating_sub(self.last_touch_tap_ms) <= Self::DOUBLE_TAP_WINDOW_MS;

        self.last_touch_tap_ms = now_ms;
        self.last_touch_side = Some(side);

        if is_double_tap && side != TouchSide::Center {
            let dir = if side == TouchSide::Right { 1 } else { -1 };
            let accum = if self.touch_skip_side == Some(side) && now_ms < self.touch_skip_until_ms {
                self.touch_skip_accum_secs + dir * Self::TOUCH_DOUBLE_TAP_SKIP_SECS
            } else {
                dir * Self::TOUCH_DOUBLE_TAP_SKIP_SECS
            };
            self.touch_skip_accum_secs = accum;
            self.touch_skip_side = Some(side);
            self.touch_skip_until_ms = now_ms.saturating_add(Self::SKIP_HUD_DURATION_MS);

            let step_ms = (Self::TOUCH_DOUBLE_TAP_SKIP_SECS as u64) * 1000;
            self.position_ms = if side == TouchSide::Right {
                let next = self.position_ms.saturating_add(step_ms);
                if self.duration_ms > 0 {
                    next.min(self.duration_ms)
                } else {
                    next
                }
            } else {
                self.position_ms.saturating_sub(step_ms)
            };
            return PlayerFsmAction::SeekMs(self.position_ms);
        }

        // Single tap on phones toggles controls visibility instead of pausing.
        self.controls_visible = !self.controls_visible;
        if self.controls_visible {
            self.controls_hide_at_ms = now_ms.saturating_add(Self::CONTROLS_AUTO_HIDE_MS);
        }
        PlayerFsmAction::ControlsToggled(self.controls_visible)
    }

    /// Feature 8: Double-click toggles fullscreen.
    pub fn on_toggle_fullscreen(&mut self) -> PlayerFsmAction {
        self.is_fullscreen = !self.is_fullscreen;
        PlayerFsmAction::SetFullscreen(self.is_fullscreen)
    }

    /// Feature 8: Pressing `i` toggles Picture-in-Picture.
    pub fn on_toggle_pip(&mut self) -> PlayerFsmAction {
        self.is_pip = !self.is_pip;
        PlayerFsmAction::SetPip(self.is_pip)
    }

    /// Feature 9: Marks loading/buffering state and records start timestamp.
    pub fn set_buffering(&mut self, buffering: bool, now_ms: u64) {
        if buffering {
            if self.loading_started_at_ms.is_none() {
                self.loading_started_at_ms = Some(now_ms);
            }
        } else {
            self.loading_started_at_ms = None;
        }
    }

    /// Feature 9: Spinner appears strictly if loading/buffering takes MORE than 300ms.
    pub fn should_show_spinner(&self, now_ms: u64) -> bool {
        self.loading_started_at_ms
            .is_some_and(|start| now_ms.saturating_sub(start) > Self::SPINNER_DELAY_MS)
    }
}

/// Request payload passed to [`VideoBackend::load_video`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoLoadRequest {
    pub video_id: String,
    pub title: String,
    pub channel_name: String,
    pub video_url: String,
    pub audio_url: Option<String>,
    pub caption_url: Option<String>,
    pub start_position_ms: u64,
    pub audio_only: bool,
    pub volume: u8,
    pub rate_centi: u16,
}

/// Snapshot emitted by a [`VideoBackend`] (`libmpv`, Android Media3, or preview clock).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoBackendSnapshot {
    pub backend_name: String,
    pub video_id: Option<String>,
    pub is_playing: bool,
    pub is_buffering: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub rate: f32,
    pub volume: f32,
    pub is_fullscreen: bool,
    pub is_pip: bool,
    pub audio_only: bool,
    pub hwdec_active: bool,
}

impl Default for VideoBackendSnapshot {
    fn default() -> Self {
        Self {
            backend_name: "libmpv".to_owned(),
            video_id: None,
            is_playing: false,
            is_buffering: false,
            position_ms: 0,
            duration_ms: 0,
            rate: 1.0,
            volume: 0.85,
            is_fullscreen: false,
            is_pip: false,
            audio_only: false,
            hwdec_active: false,
        }
    }
}

/// Platform-agnostic embedded video playback trait (implemented by Desktop `libmpv`,
/// Android Media3 ExoPlayer JNI bridge, and deterministic test/preview backends).
#[async_trait]
pub trait VideoBackend: Send + Sync {
    fn backend_name(&self) -> &'static str;
    async fn load_video(&self, req: VideoLoadRequest) -> CoreResult<()>;
    async fn play(&self) -> CoreResult<()>;
    async fn pause(&self) -> CoreResult<()>;
    async fn stop(&self) -> CoreResult<()>;
    async fn seek_ms(&self, position_ms: u64) -> CoreResult<()>;
    async fn set_rate(&self, rate: f32) -> CoreResult<()>;
    async fn set_volume(&self, volume: f32) -> CoreResult<()>;
    async fn set_audio_only(&self, audio_only: bool) -> CoreResult<()>;
    async fn set_caption_track(&self, caption_url: Option<String>) -> CoreResult<()>;
    async fn set_fullscreen(&self, fullscreen: bool) -> CoreResult<()>;
    async fn set_pip(&self, pip: bool) -> CoreResult<()>;
    async fn snapshot(&self) -> VideoBackendSnapshot;
}

/// Formats seconds into `M:SS` or `H:MM:SS`.
pub fn format_video_secs(total_secs: u64) -> String {
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

/// Formats large counts cleanly (`1.2M views`, `42K likes`, `850 views`).
pub fn format_compact_count(count: u64, unit: &str) -> String {
    let suffix = if unit.is_empty() {
        String::new()
    } else {
        format!(" {unit}")
    };
    if count >= 1_000_000_000 {
        format!("{:.1}B{suffix}", count as f64 / 1_000_000_000.0)
    } else if count >= 1_000_000 {
        format!("{:.1}M{suffix}", count as f64 / 1_000_000.0)
    } else if count >= 1_000 {
        format!("{:.1}K{suffix}", count as f64 / 1_000.0)
    } else {
        format!("{count}{suffix}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_stream(itag: u32, height: u32, has_audio: bool, audio_only: bool) -> VideoStreamFormat {
        VideoStreamFormat {
            itag,
            url: format!("https://example.invalid/{itag}"),
            mime_type: if audio_only {
                "audio/mp4".to_owned()
            } else {
                "video/mp4".to_owned()
            },
            codec: "avc1".to_owned(),
            quality_label: if audio_only {
                "Audio Only".to_owned()
            } else {
                format!("{height}p")
            },
            width: height.saturating_mul(16) / 9,
            height,
            fps: 30,
            bitrate_bps: 1_000_000,
            content_length: 1,
            is_audio_only: audio_only,
            has_audio,
        }
    }

    fn test_detail(streams: Vec<VideoStreamFormat>) -> VideoDetail {
        VideoDetail {
            summary: VideoSummary {
                id: "vid".to_owned(),
                title: "Video".to_owned(),
                channel_id: "chan".to_owned(),
                channel_name: "Channel".to_owned(),
                channel_avatar_url: None,
                thumbnail_url: None,
                duration_secs: 60,
                view_count: 0,
                published_text: String::new(),
                is_short: false,
                is_live: false,
                watch_progress_secs: 0,
            },
            description: String::new(),
            likes: 0,
            dislikes: None,
            subscriber_count_text: String::new(),
            chapters: Vec::new(),
            storyboards: Vec::new(),
            video_streams: streams,
            audio_streams: Vec::new(),
            native_hls_url: None,
            captions: Vec::new(),
            related_videos: Vec::new(),
            sponsor_segments: Vec::new(),
            comments: Vec::new(),
            comment_count_text: String::new(),
        }
    }

    #[test]
    fn native_muxed_stream_never_selects_video_only_or_audio_formats() {
        let detail = test_detail(vec![
            test_stream(137, 1080, false, false),
            test_stream(22, 720, true, false),
            test_stream(18, 360, true, false),
            test_stream(140, 0, true, true),
        ]);

        // Auto picks the best muxed rung, not adaptive 1080p.
        let auto = detail.native_muxed_stream("Auto").expect("muxed stream");
        assert_eq!(auto.itag, 22);
        assert!(auto.has_audio);

        // Explicit 1080p cannot use adaptive-only video: it degrades to 720p.
        let hd = detail.native_muxed_stream("1080p").expect("muxed stream");
        assert_eq!(hd.itag, 22);

        // Lower demand picks the 360p muxed rung.
        let sd = detail.native_muxed_stream("360p").expect("muxed stream");
        assert_eq!(sd.itag, 18);

        // Audio-Only never hands a URL to the video element.
        assert!(detail.native_muxed_stream("Audio Only").is_none());
    }

    #[test]
    fn native_muxed_stream_returns_none_when_every_format_is_adaptive() {
        let detail = test_detail(vec![test_stream(137, 1080, false, false)]);
        assert!(detail.native_muxed_stream("Auto").is_none());
    }

    #[test]
    fn native_video_url_prefers_adaptive_hls_manifest() {
        let mut detail = test_detail(vec![test_stream(22, 720, true, false)]);
        detail.native_hls_url = Some("https://manifest.invalid/hls_variant".to_owned());

        assert_eq!(
            detail.native_video_url("Auto").as_deref(),
            Some("https://manifest.invalid/hls_variant")
        );
        // The master playlist adapts itself, so every quality uses it.
        assert_eq!(
            detail.native_video_url("1080p").as_deref(),
            Some("https://manifest.invalid/hls_variant")
        );
        assert!(detail.native_video_url("Audio Only").is_none());
    }

    #[test]
    fn native_video_url_falls_back_to_progressive_muxed_stream() {
        let detail = test_detail(vec![
            test_stream(137, 1080, false, false),
            test_stream(22, 720, true, false),
            test_stream(18, 360, true, false),
        ]);

        assert_eq!(
            detail.native_video_url("Auto").as_deref(),
            Some("https://example.invalid/22")
        );
        assert_eq!(
            detail.native_video_url("360p").as_deref(),
            Some("https://example.invalid/18")
        );
        assert!(detail.native_video_url("Audio Only").is_none());
    }

    #[test]
    fn hold_for_2x_engages_after_220ms_and_restores_previous_speed() {
        let mut fsm = VideoPlayerFsm {
            base_rate: 1.25,
            is_playing: true,
            ..VideoPlayerFsm::default()
        };
        fsm.on_hold_press_start(1000);
        assert_eq!(fsm.check_hold_2x_engage(1150), PlayerFsmAction::None);
        assert!(!fsm.is_holding_2x);
        assert_eq!(fsm.effective_rate(), 1.25);

        assert_eq!(
            fsm.check_hold_2x_engage(1220),
            PlayerFsmAction::SetRate(2.0)
        );
        assert!(fsm.is_holding_2x);
        assert_eq!(fsm.effective_rate(), 2.0);

        assert_eq!(
            fsm.on_hold_press_end(2000, true),
            PlayerFsmAction::SetRate(1.25)
        );
        assert!(!fsm.is_holding_2x);
        assert_eq!(fsm.effective_rate(), 1.25);
        assert!(fsm.is_playing);
    }

    #[test]
    fn short_space_tap_toggles_play_pause() {
        let mut fsm = VideoPlayerFsm {
            is_playing: true,
            ..VideoPlayerFsm::default()
        };
        fsm.on_hold_press_start(500);
        assert_eq!(
            fsm.on_hold_press_end(620, true),
            PlayerFsmAction::TogglePlayPause(false)
        );
        assert!(!fsm.is_playing);
    }

    #[test]
    fn arrow_left_right_skips_5s_and_accumulates_up_to_15s() {
        let mut fsm = VideoPlayerFsm {
            position_ms: 30_000,
            duration_ms: 300_000,
            ..VideoPlayerFsm::default()
        };
        assert_eq!(
            fsm.on_arrow_skip(true, 1000),
            PlayerFsmAction::SeekMs(35_000)
        );
        assert_eq!(fsm.skip_accum_secs, 5);
        assert_eq!(
            fsm.on_arrow_skip(true, 1250),
            PlayerFsmAction::SeekMs(40_000)
        );
        assert_eq!(fsm.skip_accum_secs, 10);
        assert_eq!(
            fsm.on_arrow_skip(true, 1500),
            PlayerFsmAction::SeekMs(45_000)
        );
        assert_eq!(fsm.skip_accum_secs, 15);
        // Capped at +15s in the same rapid burst
        assert_eq!(
            fsm.on_arrow_skip(true, 1700),
            PlayerFsmAction::SeekMs(45_000)
        );
        assert_eq!(fsm.skip_accum_secs, 15);
        assert!(fsm.is_skip_hud_visible(2000));
    }

    #[test]
    fn volume_arrows_adjust_and_show_hud() {
        let mut fsm = VideoPlayerFsm {
            volume: 0.50,
            ..VideoPlayerFsm::default()
        };
        assert_eq!(
            fsm.on_volume_arrow(true, 1000),
            PlayerFsmAction::SetVolume(0.55)
        );
        assert!(fsm.is_volume_hud_visible(1500));
        assert!(!fsm.is_volume_hud_visible(2500));
    }

    #[test]
    fn mobile_tap_toggles_controls_and_double_tap_skips_10s() {
        let mut fsm = VideoPlayerFsm {
            is_playing: true,
            position_ms: 40_000,
            duration_ms: 120_000,
            controls_visible: true,
            ..VideoPlayerFsm::default()
        };
        // Single tap hides controls without pausing
        assert_eq!(
            fsm.on_mobile_tap(TouchSide::Right, 1000),
            PlayerFsmAction::ControlsToggled(false)
        );
        assert!(fsm.is_playing);
        // Second tap within 300ms on Right skips +10s
        assert_eq!(
            fsm.on_mobile_tap(TouchSide::Right, 1180),
            PlayerFsmAction::SeekMs(50_000)
        );
        assert_eq!(fsm.touch_skip_accum_secs, 10);
    }

    #[test]
    fn spinner_only_shows_after_300ms() {
        let mut fsm = VideoPlayerFsm::default();
        fsm.set_buffering(true, 1000);
        assert!(!fsm.should_show_spinner(1000));
        assert!(!fsm.should_show_spinner(1300));
        assert!(fsm.should_show_spinner(1301));
        fsm.set_buffering(false, 1500);
        assert!(!fsm.should_show_spinner(1600));
    }

    #[test]
    fn storyboard_and_chapter_scrub_hover_resolve_accurately() {
        let mut fsm = VideoPlayerFsm::default();
        let chapters = vec![
            VideoChapter {
                start_secs: 0,
                title: "Intro".into(),
                thumbnail_url: None,
            },
            VideoChapter {
                start_secs: 45,
                title: "libmpv Pipeline".into(),
                thumbnail_url: None,
            },
        ];
        let sb = StoryboardSpec {
            template_url: "https://i.ytimg.com/sb/demo/M$M.jpg".into(),
            frame_width: 160,
            frame_height: 90,
            cols: 5,
            rows: 5,
            interval_ms: 2000,
            frame_count: 60,
        };
        fsm.on_scrub_hover(Some(54_000), &chapters, Some(&sb));
        assert_eq!(fsm.scrub_chapter_title.as_deref(), Some("libmpv Pipeline"));
        let frame = fsm.scrub_frame.as_ref().cloned();
        assert!(frame.is_some());
        if let Some(f) = frame {
            assert_eq!(f.frame_index, 27);
            assert_eq!(f.sheet_index, 1);
            assert_eq!(f.col, 2);
            assert_eq!(f.row, 0);
            assert_eq!(f.sheet_url, "https://i.ytimg.com/sb/demo/M1.jpg");
        }
    }

    #[test]
    fn resume_toast_and_controls_auto_hide_follow_ui_timers() {
        let mut fsm = VideoPlayerFsm::default();
        fsm.open_video("vid-resume".into(), 600, 125, 1_000);
        assert_eq!(fsm.position_ms, 125_000);
        assert_eq!(fsm.resumed_from_secs, Some(125));
        assert!(fsm.controls_visible);

        // Before 3s: controls remain visible and resume toast stays up
        fsm.tick_ui_timers(3_500, true);
        assert!(fsm.controls_visible);
        assert_eq!(fsm.resumed_from_secs, Some(125));

        // After 3s: mobile controls auto-hide while playing
        fsm.tick_ui_timers(4_001, true);
        assert!(!fsm.controls_visible);
        assert_eq!(fsm.resumed_from_secs, Some(125));

        // After 4.5s: resume toast expires cleanly
        fsm.tick_ui_timers(5_600, true);
        assert_eq!(fsm.resumed_from_secs, None);
    }
}
