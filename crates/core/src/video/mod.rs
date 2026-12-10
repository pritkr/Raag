//! On-device YouTube Video extraction engine (zero Piped/Invidious API dependency).
//!
//! Uses `rustypipe` (`0.11`) directly on-device with anonymous InnerTube clients,
//! combined with on-device SponsorBlock (SHA-256 prefix), Return YouTube Dislike,
//! description chapter parsing, and deterministic fixture fallback.

pub mod enrich;
pub mod fixture;

#[cfg(feature = "provider-rustypipe")]
use std::sync::Arc;

#[cfg(feature = "provider-rustypipe")]
use resonance_contract::{
    CaptionTrack, CoreError, LocalSubscription, Playlist, ProviderError, StoryboardSpec,
    VideoChapter, VideoComment, VideoDurationFilter, VideoSearchItemType, VideoSearchSort,
    VideoStreamFormat, VideoUploadDateFilter,
};
use resonance_contract::{
    ChannelDetail, CommentSort, CoreResult, TrendingCategory, VideoDetail, VideoSearchFilter,
    VideoSearchResults, VideoSummary,
};

#[cfg(feature = "provider-rustypipe")]
use rustypipe::{
    client::{ClientType, RustyPipe, RustyPipeQuery},
    model::{
        ChannelItem as RpChannelItem, Comment as RpComment, PlaylistItem as RpPlaylistItem,
        Thumbnail as RpThumbnail, VideoItem as RpVideoItem, YouTubeItem, richtext::ToPlaintext,
    },
    param::{
        ChannelVideoTab,
        search_filter::{ItemType, Length, Order, SearchFilter, UploadDate},
    },
};

#[cfg(feature = "provider-rustypipe")]
use crate::providers::rustypipe_adapter::SafeVisitorData;
#[cfg(feature = "provider-rustypipe")]
use crate::unix_secs;
#[cfg(feature = "provider-rustypipe")]
use crate::video::enrich::parse_chapters_from_description;
use crate::video::enrich::{ReturnYouTubeDislikeClient, VideoSponsorBlockClient};

pub use enrich::{
    export_subscriptions_newpipe_json, import_subscriptions_newpipe_json, is_safe_video_id,
};

pub struct OnDeviceYouTubeExtractor {
    #[cfg(feature = "provider-rustypipe")]
    rp: Arc<RustyPipe>,
    #[cfg(feature = "provider-rustypipe")]
    visitor_data: Arc<SafeVisitorData>,
    ryd: ReturnYouTubeDislikeClient,
    sponsorblock: VideoSponsorBlockClient,
    fixture_mode: bool,
}

impl OnDeviceYouTubeExtractor {
    #[cfg(feature = "provider-rustypipe")]
    pub fn new(rp: Arc<RustyPipe>, visitor_data: Arc<SafeVisitorData>, fixture_mode: bool) -> Self {
        Self {
            rp,
            visitor_data,
            ryd: ReturnYouTubeDislikeClient::new(),
            sponsorblock: VideoSponsorBlockClient::new(),
            fixture_mode,
        }
    }

    pub fn new_default(fixture_mode: bool) -> Self {
        Self {
            #[cfg(feature = "provider-rustypipe")]
            rp: Arc::new(RustyPipe::new()),
            #[cfg(feature = "provider-rustypipe")]
            visitor_data: Arc::new(SafeVisitorData::new(None)),
            ryd: ReturnYouTubeDislikeClient::new(),
            sponsorblock: VideoSponsorBlockClient::new(),
            fixture_mode,
        }
    }

    pub fn fixture_only() -> Self {
        Self::new_default(true)
    }

    #[cfg(feature = "provider-rustypipe")]
    async fn query(&self) -> CoreResult<RustyPipeQuery> {
        let vd = self.visitor_data.get().await?;
        Ok(self.rp.query().visitor_data(vd))
    }

    /// Fetches Trending / Home discovery videos on-device without any Piped/Invidious server.
    pub async fn fetch_trending(&self, category: TrendingCategory) -> Vec<VideoSummary> {
        if self.fixture_mode {
            return filter_fixture_trending(category);
        }
        #[cfg(feature = "provider-rustypipe")]
        {
            if let Ok(q) = self.query().await {
                let res = match category {
                    TrendingCategory::Now => q.trending().await,
                    TrendingCategory::Music => q
                        .search::<RpVideoItem, _>("official music video 4k")
                        .await
                        .map(|r| r.items.items),
                    TrendingCategory::Gaming => q
                        .search::<RpVideoItem, _>("gaming showcase 4k60")
                        .await
                        .map(|r| r.items.items),
                    TrendingCategory::Movies => q
                        .search::<RpVideoItem, _>("official trailer 4k")
                        .await
                        .map(|r| r.items.items),
                };
                if let Ok(items) = res {
                    let mapped: Vec<VideoSummary> = items
                        .into_iter()
                        .map(map_rp_video_item)
                        .filter(|v| !v.id.is_empty())
                        .collect();
                    if !mapped.is_empty() {
                        return mapped;
                    }
                }
            }
        }
        filter_fixture_trending(category)
    }

    /// Fetches Home feed videos (curated on-device trending + subscriptions blend).
    pub async fn fetch_home_feed(&self) -> Vec<VideoSummary> {
        self.fetch_trending(TrendingCategory::Now).await
    }

    /// Fetches vertical Shorts feed directly on-device.
    pub async fn fetch_shorts_feed(&self) -> Vec<VideoSummary> {
        if self.fixture_mode {
            return fixture::fixture_shorts();
        }
        #[cfg(feature = "provider-rustypipe")]
        {
            if let Ok(q) = self.query().await
                && let Ok(res) = q.search::<RpVideoItem, _>("#shorts").await
            {
                let shorts: Vec<VideoSummary> = res
                    .items
                    .items
                    .into_iter()
                    .map(|mut item| {
                        item.is_short = true;
                        map_rp_video_item(item)
                    })
                    .filter(|v| v.duration_secs <= 90 || v.is_short)
                    .take(15)
                    .collect();
                if !shorts.is_empty() {
                    return shorts;
                }
            }
        }
        fixture::fixture_shorts()
    }

    /// Searches YouTube videos, channels, and playlists with filters directly on-device.
    pub async fn search_videos(
        &self,
        query: &str,
        filter: VideoSearchFilter,
    ) -> VideoSearchResults {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return VideoSearchResults::default();
        }
        if self.fixture_mode {
            return search_fixture_videos(trimmed, filter);
        }
        #[cfg(feature = "provider-rustypipe")]
        {
            if let Ok(q) = self.query().await {
                let rp_filter = build_rp_search_filter(filter);
                if let Ok(res) = q.search_filter::<YouTubeItem, _>(trimmed, &rp_filter).await {
                    let mut out = VideoSearchResults {
                        query: trimmed.to_owned(),
                        videos: Vec::new(),
                        channels: Vec::new(),
                        playlists: Vec::new(),
                    };
                    for item in res.items.items {
                        match item {
                            YouTubeItem::Video(v) => out.videos.push(map_rp_video_item(v)),
                            YouTubeItem::Channel(c) => out.channels.push(map_rp_channel_item(c)),
                            YouTubeItem::Playlist(p) => out.playlists.push(map_rp_playlist_item(p)),
                        }
                    }
                    if !out.videos.is_empty()
                        || !out.channels.is_empty()
                        || !out.playlists.is_empty()
                    {
                        return out;
                    }
                }
            }
        }
        search_fixture_videos(trimmed, filter)
    }

    /// On-device YouTube autocomplete search suggestions.
    pub async fn search_suggestions(&self, prefix: &str) -> Vec<String> {
        let trimmed = prefix.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        if !self.fixture_mode {
            #[cfg(feature = "provider-rustypipe")]
            {
                if let Ok(q) = self.query().await
                    && let Ok(list) = q.search_suggestion(trimmed).await
                    && !list.is_empty()
                {
                    return list.into_iter().take(8).collect();
                }
            }
        }
        let lower = trimmed.to_lowercase();
        fixture::fixture_videos()
            .into_iter()
            .map(|v| v.title)
            .filter(|t| t.to_lowercase().contains(&lower))
            .take(6)
            .collect()
    }

    /// Fetches full Watch page payload: streams, audio tracks, storyboards, captions,
    /// chapters, related videos, comments, SponsorBlock segments, and Return YouTube Dislike.
    pub async fn fetch_video_detail(
        &self,
        video_id: &str,
        sort: CommentSort,
        ryd_enabled: bool,
        sponsorblock_enabled: bool,
    ) -> CoreResult<VideoDetail> {
        if self.fixture_mode || video_id.starts_with("yt-") {
            return Ok(fixture::fixture_video_detail(video_id));
        }

        #[cfg(feature = "provider-rustypipe")]
        {
            let q = self.query().await?;
            let (player_res, details_res, sb_segs, ryd_votes) = tokio::join!(
                q.player_from_clients(
                    video_id,
                    &[ClientType::Android, ClientType::Desktop, ClientType::Tv],
                ),
                q.video_details(video_id),
                async {
                    if sponsorblock_enabled {
                        self.sponsorblock.fetch_segments(video_id).await
                    } else {
                        Vec::new()
                    }
                },
                async {
                    if ryd_enabled {
                        self.ryd.fetch_votes(video_id).await
                    } else {
                        None
                    }
                }
            );

            let player = player_res
                .map_err(|e| CoreError::Provider(ProviderError::Network(e.to_string())))?;
            let details = details_res.ok();

            let title = details
                .as_ref()
                .map(|d| d.name.clone())
                .or(player.details.name.clone())
                .unwrap_or_else(|| "Untitled Video".to_owned());
            let channel_id = details
                .as_ref()
                .map(|d| d.channel.id.clone())
                .unwrap_or_else(|| player.details.channel_id.clone());
            let channel_name = details
                .as_ref()
                .map(|d| d.channel.name.clone())
                .or(player.details.channel_name.clone())
                .unwrap_or_else(|| "Unknown Channel".to_owned());
            let channel_avatar_url = details
                .as_ref()
                .and_then(|d| best_rp_thumb(&d.channel.avatar));
            let thumbnail_url = best_rp_thumb(&player.details.thumbnail);
            let duration_secs = u64::from(player.details.duration);
            let view_count = details
                .as_ref()
                .map(|d| d.view_count)
                .or(player.details.view_count)
                .unwrap_or(0);
            let published_text = details
                .as_ref()
                .and_then(|d| d.publish_date_txt.clone())
                .unwrap_or_default();

            let description = details
                .as_ref()
                .map(|d| d.description.to_plaintext())
                .or(player.details.description.clone())
                .unwrap_or_default();

            let mut chapters: Vec<VideoChapter> = details
                .as_ref()
                .map(|d| {
                    d.chapters
                        .iter()
                        .map(|c| VideoChapter {
                            start_secs: u64::from(c.position),
                            title: c.name.clone(),
                            thumbnail_url: best_rp_thumb(&c.thumbnail),
                        })
                        .collect()
                })
                .unwrap_or_default();
            if chapters.is_empty() {
                chapters = parse_chapters_from_description(&description, duration_secs);
            }

            let storyboards: Vec<StoryboardSpec> = player
                .preview_frames
                .into_iter()
                .map(|fs| StoryboardSpec {
                    template_url: fs.url_template,
                    frame_width: fs.frame_width,
                    frame_height: fs.frame_height,
                    cols: fs.frames_per_page_x,
                    rows: fs.frames_per_page_y,
                    interval_ms: u64::from(fs.duration_per_frame),
                    frame_count: fs.total_count,
                })
                .collect();

            let map_video_stream =
                |s: rustypipe::model::VideoStream, has_audio: bool| VideoStreamFormat {
                    itag: s.itag,
                    url: s.url,
                    mime_type: s.mime,
                    codec: format!("{:?}", s.codec).to_lowercase(),
                    quality_label: if s.quality.is_empty() {
                        format!("{}p", s.height)
                    } else {
                        s.quality
                    },
                    width: s.width,
                    height: s.height,
                    fps: u32::from(s.fps),
                    bitrate_bps: s.bitrate,
                    content_length: s.size.unwrap_or(0),
                    is_audio_only: false,
                    has_audio,
                };

            let mut video_streams: Vec<VideoStreamFormat> = player
                .video_streams
                .into_iter()
                .filter(|s| !s.url.is_empty() && s.drm_track_type.is_none())
                .map(|s| map_video_stream(s, true))
                .collect();

            // Muxed formats stop at 720p. Desktop backends pair these adaptive
            // video-only streams with `best_audio_stream()`; Android's Media3
            // path does not merge a separate audio source yet, so keep it on the
            // muxed ladder rather than playing silent video.
            if !cfg!(target_os = "android") {
                video_streams.extend(
                    player
                        .video_only_streams
                        .into_iter()
                        .filter(|s| !s.url.is_empty() && s.drm_track_type.is_none())
                        .map(|s| map_video_stream(s, false)),
                );
            }

            let audio_streams: Vec<VideoStreamFormat> = player
                .audio_streams
                .into_iter()
                .filter(|s| !s.url.is_empty() && s.drm_track_type.is_none())
                .map(|s| VideoStreamFormat {
                    itag: s.itag,
                    url: s.url,
                    mime_type: s.mime,
                    codec: format!("{:?}", s.codec).to_lowercase(),
                    quality_label: format!("{} kbps", s.bitrate / 1000),
                    width: 0,
                    height: 0,
                    fps: 0,
                    bitrate_bps: s.bitrate,
                    content_length: s.size,
                    is_audio_only: true,
                    has_audio: true,
                })
                .collect();

            let captions: Vec<CaptionTrack> = player
                .subtitles
                .into_iter()
                .map(|sub| CaptionTrack {
                    lang_code: sub.lang,
                    label: sub.lang_name,
                    url: sub.url,
                    is_auto_generated: sub.auto_generated,
                })
                .collect();

            let related_videos: Vec<VideoSummary> = details
                .as_ref()
                .map(|d| {
                    d.recommended
                        .items
                        .iter()
                        .cloned()
                        .map(map_rp_video_item)
                        .collect()
                })
                .unwrap_or_default();

            let mut comments = Vec::new();
            let mut comment_count_text = String::new();
            if let Some(d) = details.as_ref() {
                let mut paginator = match sort {
                    CommentSort::Top => d.top_comments.clone(),
                    CommentSort::Newest => d.latest_comments.clone(),
                };
                if let Some(cnt) = paginator.count {
                    comment_count_text = resonance_contract::format_compact_count(cnt, "comments");
                }
                if paginator.items.is_empty() {
                    let _ignored = paginator.extend(&q).await.is_ok();
                }
                comments = paginator
                    .items
                    .into_iter()
                    .take(25)
                    .map(map_rp_comment)
                    .collect();
            }

            let likes = details
                .as_ref()
                .and_then(|d| d.like_count.map(u64::from))
                .or_else(|| ryd_votes.and_then(|(l, _)| l))
                .unwrap_or(0);
            let dislikes = ryd_votes.and_then(|(_, d)| d);
            let subscriber_count_text = details
                .as_ref()
                .and_then(|d| d.channel.subscriber_count)
                .map(|n| resonance_contract::format_compact_count(n, "subscribers"))
                .unwrap_or_default();

            return Ok(VideoDetail {
                summary: VideoSummary {
                    id: video_id.to_owned(),
                    title,
                    channel_id,
                    channel_name,
                    channel_avatar_url,
                    thumbnail_url,
                    duration_secs,
                    view_count,
                    published_text,
                    is_short: duration_secs > 0 && duration_secs <= 60,
                    is_live: player.details.is_live,
                    watch_progress_secs: 0,
                },
                description,
                likes,
                dislikes,
                subscriber_count_text,
                chapters,
                storyboards,
                video_streams,
                audio_streams,
                captions,
                related_videos,
                sponsor_segments: sb_segs,
                comments,
                comment_count_text,
            });
        }

        #[cfg(not(feature = "provider-rustypipe"))]
        {
            Ok(fixture::fixture_video_detail(video_id))
        }
    }

    /// Fetches Channel page (Videos, Shorts, Playlists, About) directly on-device.
    pub async fn fetch_channel(&self, channel_id: &str) -> ChannelDetail {
        if self.fixture_mode
            || channel_id.starts_with("UC_raag")
            || channel_id.starts_with("UC_open")
            || channel_id.starts_with("UC_nomad")
            || channel_id.starts_with("UC_interaction")
        {
            return fixture::fixture_channel_detail(channel_id);
        }
        #[cfg(feature = "provider-rustypipe")]
        {
            if let Ok(q) = self.query().await {
                let (vids_res, shorts_res, pls_res) = tokio::join!(
                    q.channel_videos(channel_id),
                    q.channel_videos_tab(channel_id, ChannelVideoTab::Shorts),
                    q.channel_playlists(channel_id),
                );
                if let Ok(ch) = vids_res {
                    let videos = ch
                        .content
                        .items
                        .into_iter()
                        .map(map_rp_video_item)
                        .collect();
                    let shorts = shorts_res
                        .map(|s| s.content.items.into_iter().map(map_rp_video_item).collect())
                        .unwrap_or_default();
                    let playlists = pls_res
                        .map(|p| {
                            p.content
                                .items
                                .into_iter()
                                .map(map_rp_playlist_item)
                                .collect()
                        })
                        .unwrap_or_default();
                    return ChannelDetail {
                        id: ch.id,
                        name: ch.name,
                        handle: ch.handle.unwrap_or_default(),
                        avatar_url: best_rp_thumb(&ch.avatar),
                        banner_url: best_rp_thumb(&ch.banner),
                        subscriber_count_text: ch
                            .subscriber_count
                            .map(|n| resonance_contract::format_compact_count(n, "subscribers"))
                            .unwrap_or_default(),
                        description: ch.description,
                        verified: ch.verification.verified(),
                        videos,
                        shorts,
                        playlists,
                    };
                }
            }
        }
        fixture::fixture_channel_detail(channel_id)
    }

    /// Aggregates latest uploads across locally subscribed channels directly on-device.
    pub async fn fetch_subscriptions_feed(&self, subs: &[LocalSubscription]) -> Vec<VideoSummary> {
        if subs.is_empty() {
            return Vec::new();
        }
        let mut feed = Vec::new();
        for sub in subs.iter().take(12) {
            let ch = self.fetch_channel(&sub.channel_id).await;
            feed.extend(ch.videos.into_iter().take(4));
        }
        feed
    }
}

fn filter_fixture_trending(category: TrendingCategory) -> Vec<VideoSummary> {
    fixture::fixture_trending_videos(category)
}

fn search_fixture_videos(query: &str, filter: VideoSearchFilter) -> VideoSearchResults {
    fixture::fixture_search_videos(query, filter)
}

#[cfg(feature = "provider-rustypipe")]
fn best_rp_thumb(thumbs: &[RpThumbnail]) -> Option<String> {
    thumbs
        .iter()
        .max_by_key(|t| t.width.saturating_mul(t.height))
        .map(|t| t.url.clone())
}

#[cfg(feature = "provider-rustypipe")]
fn map_rp_video_item(v: RpVideoItem) -> VideoSummary {
    let (channel_id, channel_name, channel_avatar_url) = match v.channel {
        Some(ch) => (ch.id, ch.name, best_rp_thumb(&ch.avatar)),
        None => (String::new(), "Unknown Channel".to_owned(), None),
    };
    VideoSummary {
        id: v.id,
        title: v.name,
        channel_id,
        channel_name,
        channel_avatar_url,
        thumbnail_url: best_rp_thumb(&v.thumbnail),
        duration_secs: u64::from(v.duration.unwrap_or(0)),
        view_count: v.view_count.unwrap_or(0),
        published_text: v.publish_date_txt.unwrap_or_default(),
        is_short: v.is_short,
        is_live: v.is_live,
        watch_progress_secs: 0,
    }
}

#[cfg(feature = "provider-rustypipe")]
fn map_rp_channel_item(c: RpChannelItem) -> LocalSubscription {
    LocalSubscription {
        channel_id: c.id,
        name: c.name,
        avatar_url: best_rp_thumb(&c.avatar),
        subscriber_text: c
            .subscriber_count
            .map(|n| resonance_contract::format_compact_count(n, "subscribers"))
            .unwrap_or_default(),
        subscribed_at_unix_secs: unix_secs(),
    }
}

#[cfg(feature = "provider-rustypipe")]
fn map_rp_playlist_item(p: RpPlaylistItem) -> Playlist {
    Playlist {
        id: p.id,
        title: p.name,
        subtitle: p
            .video_count
            .map(|c| format!("{c} videos"))
            .or_else(|| p.channel.map(|ch| ch.name)),
        artwork_url: best_rp_thumb(&p.thumbnail),
        tracks: Vec::new(),
    }
}

#[cfg(feature = "provider-rustypipe")]
fn map_rp_comment(c: RpComment) -> VideoComment {
    let (author, author_channel_id, author_avatar_url) = match c.author {
        Some(a) => (a.name, Some(a.id), best_rp_thumb(&a.avatar)),
        None => ("YouTube User".to_owned(), None, None),
    };
    VideoComment {
        id: c.id,
        author,
        author_channel_id,
        author_avatar_url,
        text: c.text.to_plaintext(),
        published_text: c.publish_date_txt,
        likes: u64::from(c.like_count.unwrap_or(0)),
        reply_count: c.reply_count,
        is_pinned: c.pinned,
        is_hearted: c.hearted,
        replies: c
            .replies
            .items
            .into_iter()
            .take(5)
            .map(map_rp_comment)
            .collect(),
    }
}

#[cfg(feature = "provider-rustypipe")]
fn build_rp_search_filter(filter: VideoSearchFilter) -> SearchFilter {
    let mut f = SearchFilter::new();
    f = match filter.item_type {
        VideoSearchItemType::All => f,
        VideoSearchItemType::Video => f.item_type(ItemType::Video),
        VideoSearchItemType::Channel => f.item_type(ItemType::Channel),
        VideoSearchItemType::Playlist => f.item_type(ItemType::Playlist),
    };
    f = match filter.upload_date {
        VideoUploadDateFilter::Any => f,
        VideoUploadDateFilter::Today => f.date(UploadDate::Day),
        VideoUploadDateFilter::ThisWeek => f.date(UploadDate::Week),
        VideoUploadDateFilter::ThisMonth => f.date(UploadDate::Month),
    };
    f = match filter.duration {
        VideoDurationFilter::Any => f,
        VideoDurationFilter::Short => f.length(Length::Short),
        VideoDurationFilter::Long => f.length(Length::Long),
    };
    f = match filter.sort_by {
        VideoSearchSort::Relevance => f,
        VideoSearchSort::UploadDate => f.sort(Order::Date),
        VideoSearchSort::ViewCount => f.sort(Order::Views),
    };
    f
}
