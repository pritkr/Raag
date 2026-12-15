//! Deterministic high-craft YouTube Video, Shorts, and Channel fixture dataset.
//!
//! Used in `--fixture` QA mode and as resilient offline fallback when YouTube
//! network extraction is unreachable, guaranteeing rich chapters, storyboard specs,
//! comments, SponsorBlock segments, captions, and Shorts out of the box.

use resonance_contract::{
    CaptionTrack, ChannelDetail, LocalSubscription, Playlist, StoryboardSpec, TrendingCategory,
    VideoChapter, VideoComment, VideoDetail, VideoDurationFilter, VideoSearchFilter,
    VideoSearchItemType, VideoSearchResults, VideoSearchSort, VideoSponsorCategory,
    VideoSponsorSegment, VideoStreamFormat, VideoSummary,
};

pub fn fixture_videos() -> Vec<VideoSummary> {
    vec![
        VideoSummary {
            id: "yt-cinema-01".into(),
            title: "Inside Embedded libmpv: Zero-Copy HDR Video Decoding in Pure Rust".into(),
            channel_id: "UC_raag_systems".into(),
            channel_name: "Systems Craft Lab".into(),
            channel_avatar_url: None,
            thumbnail_url: None,
            duration_secs: 1124,
            view_count: 482_900,
            published_text: "2 days ago".into(),
            is_short: false,
            is_live: false,
            watch_progress_secs: 184,
        },
        VideoSummary {
            id: "yt-cinema-02".into(),
            title: "How YouTube's Adaptive DASH, Storyboards & InnerTube Protocol Really Work"
                .into(),
            channel_id: "UC_open_media".into(),
            channel_name: "Open Media Engineering".into(),
            channel_avatar_url: None,
            thumbnail_url: None,
            duration_secs: 865,
            view_count: 1_240_000,
            published_text: "5 days ago".into(),
            is_short: false,
            is_live: false,
            watch_progress_secs: 0,
        },
        VideoSummary {
            id: "yt-cinema-03".into(),
            title: "Midnight in Kyoto — 4K60 Handheld Cinema Walkthrough (Ambient Sound)".into(),
            channel_id: "UC_nomad_frames".into(),
            channel_name: "Nomad Frames 4K".into(),
            channel_avatar_url: None,
            thumbnail_url: None,
            duration_secs: 1640,
            view_count: 2_890_000,
            published_text: "1 week ago".into(),
            is_short: false,
            is_live: false,
            watch_progress_secs: 420,
        },
        VideoSummary {
            id: "yt-cinema-04".into(),
            title: "Designing Tactile Video Players: Hold-to-2x, Scrub Previews & Micro-Gestures"
                .into(),
            channel_id: "UC_interaction_craft".into(),
            channel_name: "Interaction Craft".into(),
            channel_avatar_url: None,
            thumbnail_url: None,
            duration_secs: 742,
            view_count: 315_400,
            published_text: "3 days ago".into(),
            is_short: false,
            is_live: false,
            watch_progress_secs: 0,
        },
        VideoSummary {
            id: "yt-cinema-05".into(),
            title: "Building a Local-First Media Vault with SQLite WAL & Resumable Chunks".into(),
            channel_id: "UC_raag_systems".into(),
            channel_name: "Systems Craft Lab".into(),
            channel_avatar_url: None,
            thumbnail_url: None,
            duration_secs: 980,
            view_count: 194_200,
            published_text: "2 weeks ago".into(),
            is_short: false,
            is_live: false,
            watch_progress_secs: 0,
        },
        VideoSummary {
            id: "yt-cinema-06".into(),
            title: "Acoustic Studio Session: Monsoon Raga Live (24-bit Lossless Capture)".into(),
            channel_id: "UC_raag_studio".into(),
            channel_name: "Raag Acoustic Sessions".into(),
            channel_avatar_url: None,
            thumbnail_url: None,
            duration_secs: 618,
            view_count: 874_000,
            published_text: "4 days ago".into(),
            is_short: false,
            is_live: false,
            watch_progress_secs: 92,
        },
        VideoSummary {
            id: "yt-cinema-07".into(),
            title: "Why On-Device Extraction Beats Third-Party Proxy Instances in 2026".into(),
            channel_id: "UC_open_media".into(),
            channel_name: "Open Media Engineering".into(),
            channel_avatar_url: None,
            thumbnail_url: None,
            duration_secs: 695,
            view_count: 540_100,
            published_text: "6 days ago".into(),
            is_short: false,
            is_live: false,
            watch_progress_secs: 0,
        },
        VideoSummary {
            id: "yt-cinema-08".into(),
            title: "OLED Pitch Black vs Warm Amber Cinema Color Grading Explained".into(),
            channel_id: "UC_interaction_craft".into(),
            channel_name: "Interaction Craft".into(),
            channel_avatar_url: None,
            thumbnail_url: None,
            duration_secs: 548,
            view_count: 229_500,
            published_text: "1 week ago".into(),
            is_short: false,
            is_live: false,
            watch_progress_secs: 0,
        },
    ]
}

pub fn fixture_shorts() -> Vec<VideoSummary> {
    vec![
        VideoSummary {
            id: "yt-short-01".into(),
            title: "Hold Space for 2x Speed — Instant Player Gesture Trick".into(),
            channel_id: "UC_interaction_craft".into(),
            channel_name: "Interaction Craft".into(),
            channel_avatar_url: None,
            thumbnail_url: None,
            duration_secs: 38,
            view_count: 1_940_000,
            published_text: "1 day ago".into(),
            is_short: true,
            is_live: false,
            watch_progress_secs: 0,
        },
        VideoSummary {
            id: "yt-short-02".into(),
            title: "Rainy Shibuya Crossing at 2AM in 60fps".into(),
            channel_id: "UC_nomad_frames".into(),
            channel_name: "Nomad Frames 4K".into(),
            channel_avatar_url: None,
            thumbnail_url: None,
            duration_secs: 45,
            view_count: 3_420_000,
            published_text: "3 days ago".into(),
            is_short: true,
            is_live: false,
            watch_progress_secs: 0,
        },
        VideoSummary {
            id: "yt-short-03".into(),
            title: "Zero-Allocation Ring Buffer Explained in 50 Seconds".into(),
            channel_id: "UC_raag_systems".into(),
            channel_name: "Systems Craft Lab".into(),
            channel_avatar_url: None,
            thumbnail_url: None,
            duration_secs: 52,
            view_count: 618_000,
            published_text: "5 days ago".into(),
            is_short: true,
            is_live: false,
            watch_progress_secs: 0,
        },
        VideoSummary {
            id: "yt-short-04".into(),
            title: "Midnight Sitar & Analog Tape Echo Loop".into(),
            channel_id: "UC_raag_studio".into(),
            channel_name: "Raag Acoustic Sessions".into(),
            channel_avatar_url: None,
            thumbnail_url: None,
            duration_secs: 41,
            view_count: 925_000,
            published_text: "2 days ago".into(),
            is_short: true,
            is_live: false,
            watch_progress_secs: 0,
        },
    ]
}

pub fn fixture_default_subscriptions() -> Vec<LocalSubscription> {
    vec![
        LocalSubscription {
            channel_id: "UC_raag_systems".into(),
            name: "Systems Craft Lab".into(),
            avatar_url: None,
            subscriber_text: "642K subscribers".into(),
            subscribed_at_unix_secs: 1_760_000_000,
        },
        LocalSubscription {
            channel_id: "UC_open_media".into(),
            name: "Open Media Engineering".into(),
            avatar_url: None,
            subscriber_text: "1.18M subscribers".into(),
            subscribed_at_unix_secs: 1_760_000_100,
        },
        LocalSubscription {
            channel_id: "UC_nomad_frames".into(),
            name: "Nomad Frames 4K".into(),
            avatar_url: None,
            subscriber_text: "2.45M subscribers".into(),
            subscribed_at_unix_secs: 1_760_000_200,
        },
    ]
}

/// Neutral placeholder rendered while a real video's metadata is being fetched.
/// It intentionally contains no fixture content, so the Watch screen never
/// masquerades an unrelated demo video as the one the user opened.
pub fn pending_video_detail(video_id: &str) -> VideoDetail {
    VideoDetail {
        summary: VideoSummary {
            id: video_id.to_owned(),
            title: "Loading video…".to_owned(),
            channel_id: String::new(),
            channel_name: String::new(),
            channel_avatar_url: None,
            thumbnail_url: None,
            duration_secs: 0,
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
        video_streams: Vec::new(),
        audio_streams: Vec::new(),
        native_hls_url: None,
        captions: Vec::new(),
        related_videos: Vec::new(),
        sponsor_segments: Vec::new(),
        comments: Vec::new(),
        comment_count_text: String::new(),
    }
}

pub fn fixture_video_detail(video_id: &str) -> VideoDetail {
    let all = fixture_videos();
    let shorts = fixture_shorts();
    let summary = all
        .iter()
        .chain(shorts.iter())
        .find(|v| v.id == video_id)
        .cloned()
        .unwrap_or_else(|| all[0].clone());

    let dur = summary.duration_secs.max(120);
    let chapters = vec![
        VideoChapter {
            start_secs: 0,
            title: "Opening & Cinema Framing".into(),
            thumbnail_url: None,
        },
        VideoChapter {
            start_secs: (dur / 6).max(30),
            title: "On-Device InnerTube Extraction".into(),
            thumbnail_url: None,
        },
        VideoChapter {
            start_secs: (dur / 3).max(90),
            title: "Embedded libmpv Decode Pipeline".into(),
            thumbnail_url: None,
        },
        VideoChapter {
            start_secs: (dur / 2).max(160),
            title: "Tactile Player Gestures & Storyboards".into(),
            thumbnail_url: None,
        },
        VideoChapter {
            start_secs: ((dur * 3) / 4).max(240),
            title: "Benchmarks & Production Verification".into(),
            thumbnail_url: None,
        },
    ];

    let related_videos = all
        .into_iter()
        .filter(|v| v.id != summary.id)
        .collect::<Vec<_>>();

    VideoDetail {
        summary: summary.clone(),
        description: format!(
            "{}\n\n0:00 Opening & Cinema Framing\n0:30 On-Device InnerTube Extraction\n1:30 Embedded libmpv Decode Pipeline\n2:40 Tactile Player Gestures & Storyboards\n4:00 Benchmarks & Production Verification\n\nExtracted directly on-device with zero third-party proxy servers. Supports SponsorBlock, Return YouTube Dislike, chapters, storyboards, captions, and offline downloads.",
            summary.title
        ),
        likes: 42_800,
        dislikes: Some(612),
        subscriber_count_text: "642K subscribers".into(),
        chapters,
        storyboards: vec![StoryboardSpec {
            template_url: format!("/api/nsh/storyboard/{}/$M", summary.id),
            frame_width: 160,
            frame_height: 90,
            cols: 5,
            rows: 5,
            interval_ms: 5000,
            frame_count: ((dur / 5).max(12)) as u32,
        }],
        video_streams: vec![
            VideoStreamFormat {
                itag: 313,
                url: format!("http://127.0.0.1:0/video/{}?itag=313", summary.id),
                mime_type: "video/webm".into(),
                codec: "vp9".into(),
                quality_label: "2160p".into(),
                width: 3840,
                height: 2160,
                fps: 60,
                bitrate_bps: 18_500_000,
                content_length: 245_000_000,
                is_audio_only: false,
                has_audio: false,
            },
            VideoStreamFormat {
                itag: 299,
                url: format!("http://127.0.0.1:0/video/{}?itag=299", summary.id),
                mime_type: "video/mp4".into(),
                codec: "avc1".into(),
                quality_label: "1080p".into(),
                width: 1920,
                height: 1080,
                fps: 60,
                bitrate_bps: 6_400_000,
                content_length: 84_000_000,
                is_audio_only: false,
                has_audio: false,
            },
            VideoStreamFormat {
                itag: 22,
                url: format!("http://127.0.0.1:0/video/{}?itag=22", summary.id),
                mime_type: "video/mp4".into(),
                codec: "avc1".into(),
                quality_label: "720p".into(),
                width: 1280,
                height: 720,
                fps: 30,
                bitrate_bps: 2_800_000,
                content_length: 36_000_000,
                is_audio_only: false,
                has_audio: true,
            },
            VideoStreamFormat {
                itag: 18,
                url: format!("http://127.0.0.1:0/video/{}?itag=18", summary.id),
                mime_type: "video/mp4".into(),
                codec: "avc1".into(),
                quality_label: "360p".into(),
                width: 640,
                height: 360,
                fps: 30,
                bitrate_bps: 850_000,
                content_length: 14_000_000,
                is_audio_only: false,
                has_audio: true,
            },
        ],
        audio_streams: vec![
            VideoStreamFormat {
                itag: 251,
                url: format!("http://127.0.0.1:0/stream/{}?itag=251", summary.id),
                mime_type: "audio/webm".into(),
                codec: "opus".into(),
                quality_label: "160 kbps Opus".into(),
                width: 0,
                height: 0,
                fps: 0,
                bitrate_bps: 160_000,
                content_length: 12_000_000,
                is_audio_only: true,
                has_audio: true,
            },
            VideoStreamFormat {
                itag: 140,
                url: format!("http://127.0.0.1:0/stream/{}?itag=140", summary.id),
                mime_type: "audio/mp4".into(),
                codec: "mp4a".into(),
                quality_label: "128 kbps AAC".into(),
                width: 0,
                height: 0,
                fps: 0,
                bitrate_bps: 128_000,
                content_length: 9_600_000,
                is_audio_only: true,
                has_audio: true,
            },
        ],
        native_hls_url: None,
        captions: vec![
            CaptionTrack {
                lang_code: "en".into(),
                label: "English".into(),
                url: format!("/api/nsh/captions/{}/en", summary.id),
                is_auto_generated: false,
            },
            CaptionTrack {
                lang_code: "ja".into(),
                label: "Japanese (Auto)".into(),
                url: format!("/api/nsh/captions/{}/ja", summary.id),
                is_auto_generated: true,
            },
        ],
        related_videos,
        sponsor_segments: vec![
            VideoSponsorSegment {
                category: VideoSponsorCategory::Intro,
                start_secs: 4.0,
                end_secs: 14.0,
                video_duration_secs: dur as f64,
            },
            VideoSponsorSegment {
                category: VideoSponsorCategory::Sponsor,
                start_secs: 145.0,
                end_secs: 185.0,
                video_duration_secs: dur as f64,
            },
        ],
        comments: vec![
            VideoComment {
                id: "cmt-1".into(),
                author: "Elena Vance".into(),
                author_channel_id: Some("UC_elena".into()),
                author_avatar_url: None,
                text: "Hold-for-2x with instant snap back and chapter hover previews feel just as responsive as native desktop players — and zero third-party Piped proxy errors.".into(),
                published_text: "6 hours ago".into(),
                likes: 1_420,
                reply_count: 2,
                is_pinned: true,
                is_hearted: true,
                replies: vec![VideoComment {
                    id: "cmt-1-r1".into(),
                    author: summary.channel_name.clone(),
                    author_channel_id: Some(summary.channel_id.clone()),
                    author_avatar_url: None,
                    text: "Thank you! Running libmpv directly against the local loopback chunk proxy eliminated almost all seek jitter.".into(),
                    published_text: "4 hours ago".into(),
                    likes: 318,
                    reply_count: 0,
                    is_pinned: false,
                    is_hearted: false,
                    replies: Vec::new(),
                }],
            },
            VideoComment {
                id: "cmt-2".into(),
                author: "Kenji Takahashi".into(),
                author_channel_id: Some("UC_kenji".into()),
                author_avatar_url: None,
                text: "Love the Cinema Amber theme combined with the option to switch straight into pure OLED Material Black or Light mode.".into(),
                published_text: "1 day ago".into(),
                likes: 486,
                reply_count: 0,
                is_pinned: false,
                is_hearted: false,
                replies: Vec::new(),
            },
            VideoComment {
                id: "cmt-3".into(),
                author: "Aarav Mehta".into(),
                author_channel_id: Some("UC_aarav".into()),
                author_avatar_url: None,
                text: "2:40 the 300ms spinner delay is such an underrated detail. Fast seeks feel instantaneous without flashing a loader.".into(),
                published_text: "1 day ago".into(),
                likes: 215,
                reply_count: 0,
                is_pinned: false,
                is_hearted: false,
                replies: Vec::new(),
            },
        ],
        comment_count_text: "1,284 comments".into(),
    }
}

pub fn fixture_channel_detail(channel_id: &str) -> ChannelDetail {
    let all_videos = fixture_videos();
    let all_shorts = fixture_shorts();
    let matched_videos: Vec<VideoSummary> = all_videos
        .iter()
        .filter(|v| v.channel_id == channel_id)
        .cloned()
        .collect();
    let videos = if matched_videos.is_empty() {
        all_videos.into_iter().take(4).collect()
    } else {
        matched_videos
    };
    let shorts: Vec<VideoSummary> = all_shorts
        .into_iter()
        .filter(|s| s.channel_id == channel_id)
        .collect();
    let (name, handle, subs, desc) = match channel_id {
        "UC_open_media" => (
            "Open Media Engineering",
            "@openmediaeng",
            "1.18M subscribers",
            "Deep dives into adaptive media streaming, DASH/HLS internals, codecs, and local-first open video clients.",
        ),
        "UC_nomad_frames" => (
            "Nomad Frames 4K",
            "@nomadframes",
            "2.45M subscribers",
            "4K60 HDR cinema walkthroughs and ambient cityscapes filmed around the world.",
        ),
        "UC_interaction_craft" => (
            "Interaction Craft",
            "@interactioncraft",
            "410K subscribers",
            "Designing zero-latency media interfaces, tactile gestures, and accessible multi-theme systems.",
        ),
        "UC_raag_studio" => (
            "Raag Acoustic Sessions",
            "@raagacoustic",
            "890K subscribers",
            "Live acoustic recordings, Indian classical fusions, and spatial studio performances.",
        ),
        _ => (
            "Systems Craft Lab",
            "@systemscraftlab",
            "642K subscribers",
            "Pure Rust architecture, embedded libmpv video engines, SQLite WAL vaults, and native cross-platform engineering.",
        ),
    };

    ChannelDetail {
        id: channel_id.to_owned(),
        name: name.to_owned(),
        handle: handle.to_owned(),
        avatar_url: None,
        banner_url: None,
        subscriber_count_text: subs.to_owned(),
        description: desc.to_owned(),
        verified: true,
        videos,
        shorts,
        playlists: vec![Playlist {
            id: format!("PL_{channel_id}_essentials"),
            title: format!("{name} — Complete Series"),
            subtitle: Some("Curated playlist • 12 videos".into()),
            artwork_url: None,
            tracks: Vec::new(),
        }],
    }
}

pub fn fixture_home_videos() -> Vec<VideoSummary> {
    fixture_videos()
}

pub fn fixture_shorts_videos() -> Vec<VideoSummary> {
    fixture_shorts()
}

pub fn fixture_subscriptions() -> Vec<LocalSubscription> {
    fixture_default_subscriptions()
}

pub fn fixture_trending_videos(category: TrendingCategory) -> Vec<VideoSummary> {
    let mut vids = fixture_videos();
    match category {
        TrendingCategory::Now => vids,
        TrendingCategory::Music => {
            vids.retain(|v| {
                v.channel_id == "UC_raag_studio"
                    || v.title.contains("Raga")
                    || v.title.contains("Sound")
            });
            if vids.is_empty() {
                fixture_videos()
            } else {
                vids
            }
        }
        TrendingCategory::Gaming => {
            vids.retain(|v| {
                v.title.contains("60") || v.title.contains("HDR") || v.title.contains("Player")
            });
            if vids.is_empty() {
                fixture_videos()
            } else {
                vids
            }
        }
        TrendingCategory::Movies => {
            vids.retain(|v| {
                v.title.contains("Cinema") || v.title.contains("Kyoto") || v.title.contains("OLED")
            });
            if vids.is_empty() {
                fixture_videos()
            } else {
                vids
            }
        }
    }
}

pub fn fixture_search_videos(query: &str, filter: VideoSearchFilter) -> VideoSearchResults {
    let lower = query.to_lowercase();
    let mut videos: Vec<VideoSummary> = fixture_videos()
        .into_iter()
        .chain(fixture_shorts())
        .filter(|v| {
            lower.is_empty()
                || v.title.to_lowercase().contains(&lower)
                || v.channel_name.to_lowercase().contains(&lower)
        })
        .filter(|v| match filter.duration {
            VideoDurationFilter::Any => true,
            VideoDurationFilter::Short => v.duration_secs <= 240,
            VideoDurationFilter::Long => v.duration_secs >= 1200,
        })
        .collect();
    if filter.sort_by == VideoSearchSort::ViewCount {
        videos.sort_by_key(|a| std::cmp::Reverse(a.view_count));
    }
    let channels: Vec<LocalSubscription> = fixture_default_subscriptions()
        .into_iter()
        .filter(|c| lower.is_empty() || c.name.to_lowercase().contains(&lower))
        .collect();
    let playlists: Vec<Playlist> = channels
        .iter()
        .map(|c| Playlist {
            id: format!("PL_{}_essentials", c.channel_id),
            title: format!("{} — Complete Series", c.name),
            subtitle: Some("Curated playlist · 12 videos".into()),
            artwork_url: None,
            tracks: Vec::new(),
        })
        .collect();

    VideoSearchResults {
        query: query.to_owned(),
        videos: if matches!(
            filter.item_type,
            VideoSearchItemType::All | VideoSearchItemType::Video
        ) {
            videos
        } else {
            Vec::new()
        },
        channels: if matches!(
            filter.item_type,
            VideoSearchItemType::All | VideoSearchItemType::Channel
        ) {
            channels
        } else {
            Vec::new()
        },
        playlists: if matches!(
            filter.item_type,
            VideoSearchItemType::All | VideoSearchItemType::Playlist
        ) {
            playlists
        } else {
            Vec::new()
        },
    }
}
