//! Reactive YouTube Video state slice (`VideoSlice`) powering Home, Subscriptions,
//! Shorts, Trending, Watch, Channel, Search, and Video Library screens.

use resonance_contract::{
    ChannelDetail, ChannelTab, CommentSort, LocalSubscription, TrendingCategory, VideoDetail,
    VideoDownloadRecord, VideoPlayerFsm, VideoSearchFilter, VideoSearchResults, VideoSummary,
    WatchHistoryItem,
};
use resonance_core::video::fixture::{
    fixture_channel_detail, fixture_home_videos, fixture_shorts_videos, fixture_subscriptions,
    fixture_trending_videos, fixture_video_detail,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WatchSidebarTab {
    #[default]
    UpNext,
    Chapters,
    Comments,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VideoLibrarySubTab {
    #[default]
    History,
    WatchLater,
    Downloads,
    Playlists,
}

impl VideoLibrarySubTab {
    pub fn all() -> &'static [Self] {
        &[
            Self::History,
            Self::WatchLater,
            Self::Downloads,
            Self::Playlists,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::History => "History",
            Self::WatchLater => "Watch Later",
            Self::Downloads => "Downloads",
            Self::Playlists => "Playlists",
        }
    }
}

#[derive(Debug, Clone)]
pub struct VideoSlice {
    pub home_videos: Vec<VideoSummary>,
    pub home_category: String,
    pub trending_category: TrendingCategory,
    pub trending_videos: Vec<VideoSummary>,
    pub shorts: Vec<VideoSummary>,
    pub active_short_index: usize,
    pub shorts_comments_open: bool,
    pub search_query: String,
    pub search_filter: VideoSearchFilter,
    pub search_results: VideoSearchResults,
    pub search_suggestions: Vec<String>,
    pub search_loading: bool,
    pub subscriptions: Vec<LocalSubscription>,
    pub subscriptions_feed: Vec<VideoSummary>,
    pub selected_subscription_channel: Option<String>,
    pub watch_history: Vec<WatchHistoryItem>,
    pub watch_later: Vec<VideoSummary>,
    pub video_downloads: Vec<VideoDownloadRecord>,
    pub library_subtab: VideoLibrarySubTab,
    pub exported_subs_json: Option<String>,
    pub active_video: Option<VideoDetail>,
    /// True once the user has actually opened a video. Fixture defaults preload
    /// an `active_video`/player for previews, so this is the only reliable
    /// "watch session exists" signal for transport routing.
    pub watch_opened: bool,
    pub active_channel: Option<ChannelDetail>,
    pub channel_tab: ChannelTab,
    pub comment_sort: CommentSort,
    pub expanded_comment_ids: Vec<String>,
    pub watch_sidebar_tab: WatchSidebarTab,
    pub description_expanded: bool,
    pub active_video_liked: bool,
    pub active_video_disliked: bool,
    pub liked_video_ids: Vec<String>,
    pub disliked_video_ids: Vec<String>,
    pub quality_menu_open: bool,
    pub speed_menu_open: bool,
    pub caption_menu_open: bool,
    pub skipped_sponsor_undo_secs: Option<u64>,
    pub player: VideoPlayerFsm,
    pub backend_status: String,
    pub hwdec_active: bool,
    pub loading_feed: bool,
    pub loading_watch: bool,
    pub loading_channel: bool,
    pub video_error: Option<String>,
    /// Failure scoped to the video currently open on the Watch screen.
    pub watch_error: Option<String>,
}

impl Default for VideoSlice {
    fn default() -> Self {
        let home_videos = fixture_home_videos();
        let trending_videos = fixture_trending_videos(TrendingCategory::Now);
        let shorts = fixture_shorts_videos();
        let subscriptions = fixture_subscriptions();
        let subscriptions_feed = home_videos
            .iter()
            .filter(|v| subscriptions.iter().any(|s| s.channel_id == v.channel_id))
            .cloned()
            .collect();
        let detail = fixture_video_detail("yt-cinema-01");
        let active_channel = Some(fixture_channel_detail("UC_raag_systems"));
        let player = VideoPlayerFsm {
            video_id: Some(detail.summary.id.clone()),
            duration_ms: detail.summary.duration_secs.saturating_mul(1000),
            position_ms: 74_000,
            buffered_ms: 240_000,
            is_playing: false,
            active_quality: "1080p".to_owned(),
            ..VideoPlayerFsm::default()
        };

        let watch_history = home_videos
            .iter()
            .take(3)
            .enumerate()
            .map(|(idx, v)| {
                let pos = match idx {
                    0 => 184,
                    1 => 420,
                    _ => 92,
                };
                let mut vid = v.clone();
                vid.watch_progress_secs = pos;
                WatchHistoryItem {
                    video: vid,
                    position_secs: pos,
                    duration_secs: v.duration_secs,
                    watched_at_unix_secs: 1_760_000_000_u64.saturating_sub((idx as u64) * 3600),
                }
            })
            .collect();

        let watch_later = home_videos.iter().skip(2).take(2).cloned().collect();

        Self {
            home_videos,
            home_category: "All".to_owned(),
            trending_category: TrendingCategory::Now,
            trending_videos,
            shorts,
            active_short_index: 0,
            shorts_comments_open: false,
            search_query: String::new(),
            search_filter: VideoSearchFilter::default(),
            search_results: VideoSearchResults::default(),
            search_suggestions: Vec::new(),
            search_loading: false,
            subscriptions,
            subscriptions_feed,
            selected_subscription_channel: None,
            watch_history,
            watch_later,
            video_downloads: Vec::new(),
            library_subtab: VideoLibrarySubTab::History,
            exported_subs_json: None,
            active_video: Some(detail),
            watch_opened: false,
            active_channel,
            channel_tab: ChannelTab::Videos,
            comment_sort: CommentSort::Top,
            expanded_comment_ids: Vec::new(),
            watch_sidebar_tab: WatchSidebarTab::UpNext,
            description_expanded: false,
            active_video_liked: false,
            active_video_disliked: false,
            liked_video_ids: Vec::new(),
            disliked_video_ids: Vec::new(),
            quality_menu_open: false,
            speed_menu_open: false,
            caption_menu_open: false,
            skipped_sponsor_undo_secs: None,
            player,
            backend_status: "NSH native video".to_owned(),
            hwdec_active: false,
            loading_feed: false,
            loading_watch: false,
            loading_channel: false,
            video_error: None,
            watch_error: None,
        }
    }
}

impl VideoSlice {
    pub fn home_categories() -> &'static [&'static str] {
        &[
            "All",
            "Engineering",
            "Music & Audio",
            "Cinematography",
            "Systems",
            "Design",
            "Live",
        ]
    }

    pub fn filtered_home_videos(&self) -> Vec<VideoSummary> {
        let base = if self.home_category == "All" {
            self.home_videos.clone()
        } else {
            let needle = self.home_category.to_ascii_lowercase();
            let keyword = match needle.as_str() {
                "engineering" => "innertube",
                "music & audio" => "raga",
                "cinematography" => "kyoto",
                "systems" => "rust",
                "design" => "player",
                "live" => "live",
                _ => needle.as_str(),
            };
            let matched: Vec<VideoSummary> = self
                .home_videos
                .iter()
                .filter(|v| {
                    v.title.to_ascii_lowercase().contains(keyword)
                        || v.channel_name.to_ascii_lowercase().contains(keyword)
                        || (keyword == "live" && v.is_live)
                })
                .cloned()
                .collect();
            if matched.is_empty() {
                self.home_videos.clone()
            } else {
                matched
            }
        };
        // Attach latest watch progress from watch_history so progress bars stay live.
        base.into_iter()
            .map(|mut v| {
                let saved = self.resume_secs_for(&v.id);
                if saved > 0 {
                    v.watch_progress_secs = saved;
                }
                v
            })
            .collect()
    }

    pub fn filtered_subscriptions_feed(&self) -> Vec<VideoSummary> {
        match self.selected_subscription_channel.as_deref() {
            Some(ch_id) => self
                .subscriptions_feed
                .iter()
                .filter(|v| v.channel_id == ch_id)
                .cloned()
                .collect(),
            None => self.subscriptions_feed.clone(),
        }
    }

    pub fn is_subscribed(&self, channel_id: &str) -> bool {
        self.subscriptions
            .iter()
            .any(|s| s.channel_id == channel_id)
    }

    pub fn resume_secs_for(&self, video_id: &str) -> u64 {
        self.watch_history
            .iter()
            .find(|h| h.video.id == video_id)
            .map(|h| h.position_secs)
            .unwrap_or(0)
    }

    pub fn record_local_watch_progress(&mut self, video: &VideoSummary, position_secs: u64) {
        let now = resonance_core::unix_secs();
        let stored_pos = if VideoPlayerFsm::should_clear_resume(position_secs, video.duration_secs)
        {
            0
        } else {
            position_secs
        };
        if let Some(existing) = self
            .watch_history
            .iter_mut()
            .find(|h| h.video.id == video.id)
        {
            existing.position_secs = stored_pos;
            existing.video.watch_progress_secs = stored_pos;
            existing.duration_secs = video.duration_secs;
            existing.watched_at_unix_secs = now;
        } else {
            let mut v = video.clone();
            v.watch_progress_secs = stored_pos;
            self.watch_history.insert(
                0,
                WatchHistoryItem {
                    video: v,
                    position_secs: stored_pos,
                    duration_secs: video.duration_secs,
                    watched_at_unix_secs: now,
                },
            );
            if self.watch_history.len() > 200 {
                self.watch_history.truncate(200);
            }
        }
        // Sync progress indicator onto home_videos feed cards as well.
        if let Some(card) = self.home_videos.iter_mut().find(|v| v.id == video.id) {
            card.watch_progress_secs = stored_pos;
        }
    }
}
