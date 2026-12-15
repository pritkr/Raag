//! On-device YouTube Video extraction engine (zero Piped/Invidious API dependency).
//!
//! Uses `rustypipe` (`0.11`) directly on-device with anonymous InnerTube clients,
//! combined with on-device SponsorBlock (SHA-256 prefix), Return YouTube Dislike,
//! description chapter parsing, and deterministic fixture fallback.

pub mod enrich;
pub mod fixture;

/// User agent the anonymous ANDROID_VR client presents.
///
/// Googlevideo's redirect targets answer 403 when the player URL is fetched
/// without it, so the staging download for the muxed MP4 must send it too.
#[cfg(any(target_os = "android", target_os = "linux"))]
pub const ANDROID_VR_USER_AGENT: &str = "com.google.android.apps.youtube.vr.oculus/1.65.10 (Linux; U; Android 12; en_US; Quest 3 Build/SQ3A.220605.009.A1) gzip";

#[cfg(feature = "provider-rustypipe")]
use std::sync::Arc;

#[cfg(feature = "provider-rustypipe")]
use resonance_contract::{
    CaptionTrack, CoreError, Playlist, ProviderError, StoryboardSpec, VideoChapter, VideoComment,
    VideoDurationFilter, VideoSearchItemType, VideoSearchSort, VideoStreamFormat,
    VideoUploadDateFilter,
};
use resonance_contract::{
    ChannelDetail, CommentSort, CoreResult, LocalSubscription, TrendingCategory, VideoDetail,
    VideoSearchFilter, VideoSearchResults, VideoSummary,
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

/// visionOS InnerTube client. It is the only anonymous client that still
/// returns an adaptive HLS master (`hlsManifestUrl`) for videos whose iOS
/// payload is DASH-only, and it needs no JS signature solve.
#[cfg(feature = "provider-rustypipe")]
const VISIONOS_CLIENT_VERSION: &str = "1.02";
#[cfg(feature = "provider-rustypipe")]
const VISIONOS_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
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
                    // `FEtrending`/Desktop browse is intermittently rejected with
                    // `BadRequest` by YouTube. Fall back to a search-backed feed so
                    // Home never silently drops to the deterministic fixtures.
                    TrendingCategory::Now => match q.trending().await {
                        Ok(items) => Ok(items),
                        Err(err) => {
                            log::warn!(
                                "rustypipe trending browse failed ({err}); using search fallback"
                            );
                            q.search::<RpVideoItem, _>("trending videos today")
                                .await
                                .map(|r| r.items.items)
                        }
                    },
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

    /// Requests the visionOS player payload for its adaptive HLS master.
    ///
    /// The native `<video>` element on every target can play HLS with a
    /// separate audio rendition, while DASH-only iOS payloads leave the player
    /// with video-only streams. visionOS needs the same visitor identity as a
    /// normal browse request or YouTube answers `LOGIN_REQUIRED`.
    #[cfg(feature = "provider-rustypipe")]
    async fn fetch_visionos_hls(&self, video_id: &str) -> Option<String> {
        let visitor_data = self.visitor_data.get().await.ok()?;
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(12))
            .build()
            .ok()?;
        let body = serde_json::json!({
            "videoId": video_id,
            "contentCheckOk": true,
            "racyCheckOk": true,
            "context": {
                "client": {
                    "clientName": "VISIONOS",
                    "clientVersion": VISIONOS_CLIENT_VERSION,
                    "deviceMake": "Apple",
                    "deviceModel": "RealityDevice17,1",
                    "osName": "visionOS",
                    "osVersion": "26.5.23O471",
                    "platform": "MOBILE",
                    "hl": "en",
                    "gl": "US",
                    "visitorData": visitor_data,
                }
            }
        });
        let response = client
            .post("https://www.youtube.com/youtubei/v1/player")
            .header(reqwest::header::USER_AGENT, VISIONOS_USER_AGENT)
            .header("X-Youtube-Client-Name", "101")
            .header("X-Youtube-Client-Version", VISIONOS_CLIENT_VERSION)
            .header("X-Goog-Visitor-Id", &visitor_data)
            .json(&body)
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            log::debug!(
                "visionOS HLS request for {video_id} returned {}",
                response.status()
            );
            return None;
        }
        let payload: serde_json::Value = response.json().await.ok()?;
        payload
            .pointer("/streamingData/hlsManifestUrl")
            .and_then(|value| value.as_str())
            .filter(|url| !url.is_empty())
            .map(str::to_owned)
    }

    /// Fetches the progressive (muxed) MP4 rungs ANDROID_VR still serves.
    ///
    /// Android's NSH host hands the video URL to `MediaPlayer.setDataSource`
    /// and Linux's GTK element has no streams-aware adaptive demuxer; both play
    /// a local file but cannot open the staged HLS master. iOS, Android, and
    /// visionOS player payloads here expose adaptive-only formats, while the
    /// anonymous ANDROID_VR client returns a muxed 360p MP4 that the platform
    /// decoder plays from disk. The request carries no cookies and no PO token,
    /// as `ANDROID_VR` must stay anonymous.
    #[cfg(any(target_os = "android", target_os = "linux"))]
    async fn fetch_android_vr_muxed(&self, video_id: &str) -> Vec<VideoStreamFormat> {
        const VR_CLIENT_VERSION: &str = "1.65.10";

        let Ok(visitor_data) = self.visitor_data.get().await else {
            return Vec::new();
        };
        let client = match reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(12))
            .build()
        {
            Ok(client) => client,
            Err(err) => {
                log::debug!("ANDROID_VR client build failed for {video_id}: {err}");
                return Vec::new();
            }
        };
        let body = serde_json::json!({
            "videoId": video_id,
            "contentCheckOk": true,
            "racyCheckOk": true,
            "context": {
                "client": {
                    "clientName": "ANDROID_VR",
                    "clientVersion": VR_CLIENT_VERSION,
                    "deviceMake": "Oculus",
                    "deviceModel": "Quest 3",
                    "osName": "Android",
                    "osVersion": "12",
                    "androidSdkVersion": 32,
                    "platform": "MOBILE",
                    "hl": "en",
                    "gl": "US",
                    "visitorData": visitor_data,
                }
            }
        });
        let response = client
            .post("https://www.youtube.com/youtubei/v1/player")
            .header(reqwest::header::USER_AGENT, ANDROID_VR_USER_AGENT)
            .header("X-Youtube-Client-Name", "28")
            .header("X-Youtube-Client-Version", VR_CLIENT_VERSION)
            .header("X-Goog-Visitor-Id", &visitor_data)
            .json(&body)
            .send()
            .await;
        let payload: serde_json::Value = match response {
            Ok(response) if response.status().is_success() => match response.json().await {
                Ok(payload) => payload,
                Err(err) => {
                    log::debug!("ANDROID_VR payload for {video_id} was not JSON: {err}");
                    return Vec::new();
                }
            },
            Ok(response) => {
                log::debug!(
                    "ANDROID_VR player for {video_id} returned {}",
                    response.status()
                );
                return Vec::new();
            }
            Err(err) => {
                log::debug!("ANDROID_VR player for {video_id} failed: {err}");
                return Vec::new();
            }
        };

        let Some(formats) = payload
            .pointer("/streamingData/formats")
            .and_then(|value| value.as_array())
        else {
            return Vec::new();
        };
        formats
            .iter()
            .filter_map(|format| {
                let url = format.get("url")?.as_str().filter(|url| !url.is_empty())?;
                let mime_type = format
                    .get("mimeType")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default();
                if !mime_type.starts_with("video/") {
                    return None;
                }
                let codec = mime_type
                    .split_once("codecs=\"")
                    .map(|(_, rest)| rest.trim_end_matches('"'))
                    .unwrap_or(mime_type)
                    .to_owned();
                let height = format
                    .get("height")
                    .and_then(|value| value.as_u64())
                    .unwrap_or(0);
                Some(VideoStreamFormat {
                    itag: format
                        .get("itag")
                        .and_then(|value| value.as_u64())
                        .unwrap_or(0) as u32,
                    url: url.to_owned(),
                    mime_type: mime_type.to_owned(),
                    codec,
                    quality_label: format
                        .get("qualityLabel")
                        .and_then(|value| value.as_str())
                        .map(str::to_owned)
                        .filter(|label| !label.is_empty())
                        .unwrap_or_else(|| format!("{height}p")),
                    width: format
                        .get("width")
                        .and_then(|value| value.as_u64())
                        .unwrap_or(0) as u32,
                    height: height as u32,
                    fps: format
                        .get("fps")
                        .and_then(|value| value.as_u64())
                        .unwrap_or(0) as u32,
                    bitrate_bps: format
                        .get("bitrate")
                        .and_then(|value| value.as_u64())
                        .unwrap_or(0) as u32,
                    content_length: format
                        .get("contentLength")
                        .and_then(|value| value.as_str())
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0),
                    is_audio_only: false,
                    has_audio: true,
                })
            })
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
            let (player_res, details_res, sb_segs, ryd_votes, visionos_hls) = tokio::join!(
                async {
                    // The IOS player returns pre-signed, byte-rangeable DASH
                    // streams without a JS signature solve. Some videos are
                    // DASH-only there, so a visionOS HLS master is requested
                    // alongside it below.
                    match q.player_from_clients(video_id, &[ClientType::Ios]).await {
                        Ok(player) => Ok(player),
                        Err(ios_err) => {
                            log::warn!(
                                "IOS player failed for {video_id} ({ios_err}); trying adaptive clients"
                            );
                            q.player_from_clients(
                                video_id,
                                &[ClientType::Android, ClientType::Desktop, ClientType::Tv],
                            )
                            .await
                        }
                    }
                },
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
                },
                self.fetch_visionos_hls(video_id)
            );

            let player = player_res
                .map_err(|e| CoreError::Provider(ProviderError::Network(e.to_string())))?;
            let native_hls_url = player
                .hls_manifest_url
                .clone()
                .filter(|url| !url.is_empty())
                .or(visionos_hls);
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

            // Adaptive video rungs feed the quality picker and diagnostics on
            // every platform. Playback itself goes through `native_hls_url`
            // (single muxed-capable URL), never a bare video-only stream.
            video_streams.extend(
                player
                    .video_only_streams
                    .into_iter()
                    .filter(|s| !s.url.is_empty() && s.drm_track_type.is_none())
                    .map(|s| map_video_stream(s, false)),
            );

            // Android and Linux play a local file, so they need a muxed rung:
            // the iOS player payload above is adaptive-only and neither native
            // backend can open the staged HLS master. Merge ANDROID_VR's
            // progressive MP4 formats when no muxed stream is present.
            #[cfg(any(target_os = "android", target_os = "linux"))]
            if !video_streams
                .iter()
                .any(|stream| stream.has_audio && !stream.is_audio_only)
            {
                let muxed = self.fetch_android_vr_muxed(video_id).await;
                if muxed.is_empty() {
                    log::warn!("no muxed MP4 available for {video_id}");
                }
                for stream in muxed {
                    if !video_streams.iter().any(|known| known.itag == stream.itag) {
                        video_streams.push(stream);
                    }
                }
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

            Ok(VideoDetail {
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
                native_hls_url,
                captions,
                related_videos,
                sponsor_segments: sb_segs,
                comments,
                comment_count_text,
            })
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
