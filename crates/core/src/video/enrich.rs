//! On-device video enrichment services:
//! - Return YouTube Dislike (`returnyoutubedislikeapi.com`)
//! - Full-category SponsorBlock (`sponsor.ajay.app`, 4-char SHA-256 prefix)
//! - Description chapter timestamp parser (`00:00`, `1:04:22`)
//! - NewPipe JSON subscription import/export

use std::time::Duration;

use resonance_contract::{
    LocalSubscription, VideoChapter, VideoSponsorCategory, VideoSponsorSegment,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::unix_secs;

const RYD_API: &str = "https://returnyoutubedislikeapi.com/votes";
const SPONSORBLOCK_VIDEO_API: &str = "https://sponsor.ajay.app/api/skipSegments";
const ALL_VIDEO_SB_CATEGORIES: &str =
    r#"["sponsor","intro","outro","selfpromo","interaction","preview","filler","music_offtopic"]"#;

/// Validates a YouTube video ID (`[A-Za-z0-9_-]{6,32}`) before outbound query construction.
pub fn is_safe_video_id(video_id: &str) -> bool {
    let len = video_id.len();
    (6..=32).contains(&len)
        && video_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[derive(Debug, Clone, Deserialize)]
struct RydResponse {
    likes: Option<u64>,
    dislikes: Option<u64>,
}

/// Direct on-device Return YouTube Dislike lookup client.
pub struct ReturnYouTubeDislikeClient {
    http: reqwest::Client,
}

impl ReturnYouTubeDislikeClient {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(4))
            .build()
            .unwrap_or_default();
        Self { http }
    }

    pub async fn fetch_votes(&self, video_id: &str) -> Option<(Option<u64>, Option<u64>)> {
        if !is_safe_video_id(video_id) {
            return None;
        }
        let resp = self
            .http
            .get(RYD_API)
            .query(&[("videoId", video_id)])
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let parsed: RydResponse = resp.json().await.ok()?;
        Some((parsed.likes, parsed.dislikes))
    }
}

impl Default for ReturnYouTubeDislikeClient {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct SbVideoEntry {
    #[serde(rename = "videoID")]
    video_id: String,
    segments: Vec<SbSegmentEntry>,
}

#[derive(Deserialize)]
struct SbSegmentEntry {
    category: String,
    segment: [f64; 2],
    #[serde(rename = "actionType")]
    action_type: String,
    #[serde(rename = "videoDuration", default)]
    video_duration: f64,
}

/// Privacy-preserving 4-hex SHA-256 prefix SponsorBlock client supporting all 8 video categories.
pub struct VideoSponsorBlockClient {
    http: reqwest::Client,
}

impl VideoSponsorBlockClient {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(4))
            .build()
            .unwrap_or_default();
        Self { http }
    }

    pub fn hash_prefix(video_id: &str) -> String {
        let digest = Sha256::digest(video_id.as_bytes());
        format!("{:02x}{:02x}", digest[0], digest[1])
    }

    pub fn parse_json(video_id: &str, body: &str) -> Vec<VideoSponsorSegment> {
        let Ok(videos) = serde_json::from_str::<Vec<SbVideoEntry>>(body) else {
            return Vec::new();
        };
        let mut out: Vec<VideoSponsorSegment> = videos
            .into_iter()
            .filter(|v| v.video_id == video_id)
            .flat_map(|v| v.segments)
            .filter(|s| s.action_type == "skip" && s.segment[1] > s.segment[0] + 0.5)
            .map(|s| VideoSponsorSegment {
                category: VideoSponsorCategory::from_api_name(&s.category),
                start_secs: s.segment[0],
                end_secs: s.segment[1],
                video_duration_secs: s.video_duration,
            })
            .collect();
        out.sort_by(|a, b| a.start_secs.total_cmp(&b.start_secs));
        out
    }

    pub async fn fetch_segments(&self, video_id: &str) -> Vec<VideoSponsorSegment> {
        if !is_safe_video_id(video_id) {
            return Vec::new();
        }
        let prefix = Self::hash_prefix(video_id);
        let url = format!("{SPONSORBLOCK_VIDEO_API}/{prefix}");
        let Ok(resp) = self
            .http
            .get(&url)
            .query(&[
                ("categories", ALL_VIDEO_SB_CATEGORIES),
                ("actionType", "skip"),
            ])
            .send()
            .await
        else {
            return Vec::new();
        };
        if !resp.status().is_success() {
            return Vec::new();
        }
        let body = resp.text().await.unwrap_or_default();
        Self::parse_json(video_id, &body)
    }
}

impl Default for VideoSponsorBlockClient {
    fn default() -> Self {
        Self::new()
    }
}

/// Parses YouTube chapter markers from a video description (`0:00 Intro`, `04:15 - Architecture`, `[1:02:10] Q&A`).
pub fn parse_chapters_from_description(description: &str, duration_secs: u64) -> Vec<VideoChapter> {
    let mut chapters = Vec::new();
    for raw_line in description.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let cleaned = line.trim_start_matches(['[', '(']).trim_start();
        let first_token = cleaned.split_whitespace().next().unwrap_or_default();
        let ts_token = first_token.trim_end_matches([']', ')', '-', ':', '—', '–']);
        let Some(secs) = parse_timestamp_secs(ts_token) else {
            continue;
        };
        if duration_secs > 0 && secs >= duration_secs {
            continue;
        }
        let rest = cleaned[first_token.len()..]
            .trim()
            .trim_start_matches(['-', '—', '–', ':', '|', '•', '·'])
            .trim();
        if rest.is_empty() {
            continue;
        }
        chapters.push(VideoChapter {
            start_secs: secs,
            title: rest.to_owned(),
            thumbnail_url: None,
        });
    }
    chapters.sort_by_key(|c| c.start_secs);
    chapters.dedup_by_key(|c| c.start_secs);
    if chapters.len() < 2 {
        return Vec::new();
    }
    chapters
}

fn parse_timestamp_secs(token: &str) -> Option<u64> {
    let parts: Vec<&str> = token.split(':').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return None;
    }
    let mut nums = Vec::with_capacity(parts.len());
    for part in parts {
        if part.is_empty() || part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        nums.push(part.parse::<u64>().ok()?);
    }
    if nums.len() == 2 {
        if nums[1] >= 60 {
            return None;
        }
        Some(nums[0].saturating_mul(60).saturating_add(nums[1]))
    } else {
        if nums[1] >= 60 || nums[2] >= 60 {
            return None;
        }
        Some(
            nums[0]
                .saturating_mul(3600)
                .saturating_add(nums[1].saturating_mul(60))
                .saturating_add(nums[2]),
        )
    }
}

/// Extracts all clickable timestamped lines from a video description (including single timestamps).
pub fn extract_description_timestamps(description: &str, duration_secs: u64) -> Vec<VideoChapter> {
    let mut jumps = Vec::new();
    for raw_line in description.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let cleaned = line.trim_start_matches(['[', '(']).trim_start();
        let first_token = cleaned.split_whitespace().next().unwrap_or_default();
        let ts_token = first_token.trim_end_matches([']', ')', '-', ':', '—', '–']);
        let Some(secs) = parse_timestamp_secs(ts_token) else {
            continue;
        };
        if duration_secs > 0 && secs >= duration_secs {
            continue;
        }
        let rest = cleaned[first_token.len()..]
            .trim()
            .trim_start_matches(['-', '—', '–', ':', '|', '•', '·'])
            .trim();
        let title = if rest.is_empty() {
            format!("Jump to {ts_token}")
        } else {
            rest.to_owned()
        };
        jumps.push(VideoChapter {
            start_secs: secs,
            title,
            thumbnail_url: None,
        });
    }
    jumps.sort_by_key(|c| c.start_secs);
    jumps.dedup_by_key(|c| c.start_secs);
    jumps
}

#[derive(Serialize, Deserialize)]
struct NewPipeExport {
    app_version: String,
    app_version_int: u32,
    subscriptions: Vec<NewPipeSubEntry>,
}

#[derive(Serialize, Deserialize)]
struct NewPipeSubEntry {
    service_id: u32,
    url: String,
    name: String,
}

/// Exports local subscriptions in NewPipe-compatible JSON format.
pub fn export_subscriptions_newpipe_json(subs: &[LocalSubscription]) -> String {
    let payload = NewPipeExport {
        app_version: "0.27.0".to_owned(),
        app_version_int: 997,
        subscriptions: subs
            .iter()
            .map(|s| NewPipeSubEntry {
                service_id: 0,
                url: format!("https://www.youtube.com/channel/{}", s.channel_id),
                name: s.name.clone(),
            })
            .collect(),
    };
    serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_owned())
}

/// Imports NewPipe-compatible subscription JSON into local subscriptions.
pub fn import_subscriptions_newpipe_json(json: &str) -> Vec<LocalSubscription> {
    let Ok(parsed) = serde_json::from_str::<NewPipeExport>(json) else {
        return Vec::new();
    };
    let now = unix_secs();
    parsed
        .subscriptions
        .into_iter()
        .filter_map(|entry| {
            let channel_id = extract_channel_id_from_url(&entry.url)?;
            let name = entry.name.trim();
            Some(LocalSubscription {
                channel_id: channel_id.clone(),
                name: if name.is_empty() {
                    channel_id
                } else {
                    name.to_owned()
                },
                avatar_url: None,
                subscriber_text: String::new(),
                subscribed_at_unix_secs: now,
            })
        })
        .collect()
}

fn xml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn xml_unescape(raw: &str) -> String {
    raw.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn extract_channel_id_from_url(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if let Some((_, after)) = trimmed.split_once("channel_id=") {
        let id = after
            .split(['&', '#', ' '])
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        return Some(id.to_owned());
    }
    if let Some((_, after)) = trimmed.split_once("/channel/") {
        let id = after
            .split(['/', '?', '#', ' '])
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        return Some(id.to_owned());
    }
    let last = trimmed
        .rsplit('/')
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    Some(last.to_owned())
}

fn extract_xml_attr(tag: &str, attr: &str) -> Option<String> {
    let lower_tag = tag.to_ascii_lowercase();
    let needle = format!("{}=", attr.to_ascii_lowercase());
    let mut search_from = 0usize;
    while let Some(rel_idx) = lower_tag[search_from..].find(&needle) {
        let idx = search_from + rel_idx;
        let boundary_ok = idx == 0
            || tag
                .as_bytes()
                .get(idx.saturating_sub(1))
                .is_some_and(|b| b.is_ascii_whitespace() || *b == b'<');
        let value_start = idx + needle.len();
        if boundary_ok && value_start < tag.len() {
            let bytes = tag.as_bytes();
            let quote = bytes[value_start];
            if quote == b'"' || quote == b'\'' {
                let inner_start = value_start + 1;
                if let Some(end_rel) = tag[inner_start..].find(quote as char) {
                    return Some(xml_unescape(&tag[inner_start..inner_start + end_rel]));
                }
            }
        }
        search_from = value_start;
    }
    None
}

/// Exports local subscriptions as standard YouTube-compatible OPML 1.1 XML.
pub fn export_subscriptions_opml(subs: &[LocalSubscription]) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<opml version=\"1.1\">\n  <head>\n    <title>Raag YouTube Subscriptions</title>\n  </head>\n  <body>\n    <outline text=\"YouTube Subscriptions\" title=\"YouTube Subscriptions\">\n",
    );
    for sub in subs {
        let title = xml_escape(&sub.name);
        let id = xml_escape(&sub.channel_id);
        xml.push_str(&format!(
            "      <outline type=\"rss\" text=\"{title}\" title=\"{title}\" xmlUrl=\"https://www.youtube.com/feeds/videos.xml?channel_id={id}\" htmlUrl=\"https://www.youtube.com/channel/{id}\" />\n"
        ));
    }
    xml.push_str("    </outline>\n  </body>\n</opml>\n");
    xml
}

/// Imports YouTube / NewPipe / FreeTube OPML XML into local subscriptions.
pub fn import_subscriptions_opml(xml: &str) -> Vec<LocalSubscription> {
    let now = unix_secs();
    let mut imported = Vec::new();
    let lower = xml.to_ascii_lowercase();
    let mut cursor = 0usize;

    while let Some(rel_start) = lower[cursor..].find("<outline") {
        let start = cursor + rel_start;
        let Some(rel_end) = xml[start..].find('>') else {
            break;
        };
        let end = start + rel_end + 1;
        let tag = &xml[start..end];
        cursor = end;

        let url = extract_xml_attr(tag, "xmlUrl")
            .or_else(|| extract_xml_attr(tag, "htmlUrl"))
            .or_else(|| extract_xml_attr(tag, "url"));
        let Some(raw_url) = url else {
            continue;
        };
        let Some(channel_id) = extract_channel_id_from_url(&raw_url) else {
            continue;
        };
        let name = extract_xml_attr(tag, "title")
            .or_else(|| extract_xml_attr(tag, "text"))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| channel_id.clone());

        if !imported
            .iter()
            .any(|existing: &LocalSubscription| existing.channel_id == channel_id)
        {
            imported.push(LocalSubscription {
                channel_id,
                name,
                avatar_url: None,
                subscriber_text: String::new(),
                subscribed_at_unix_secs: now,
            });
        }
    }
    imported
}

/// Auto-detects and imports either NewPipe JSON or standard OPML XML subscription payloads.
pub fn import_subscriptions_auto(raw: &str) -> Vec<LocalSubscription> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.starts_with('{') {
        let from_json = import_subscriptions_newpipe_json(trimmed);
        if !from_json.is_empty() {
            return from_json;
        }
    }
    let from_opml = import_subscriptions_opml(trimmed);
    if !from_opml.is_empty() {
        return from_opml;
    }
    import_subscriptions_newpipe_json(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opml_export_and_auto_import_roundtrip() {
        let subs = vec![
            LocalSubscription {
                channel_id: "UC_raag_systems".into(),
                name: "Systems & Craft <Lab>".into(),
                avatar_url: None,
                subscriber_text: "642K".into(),
                subscribed_at_unix_secs: 100,
            },
            LocalSubscription {
                channel_id: "UC_open_media".into(),
                name: "Open Media".into(),
                avatar_url: None,
                subscriber_text: "1M".into(),
                subscribed_at_unix_secs: 101,
            },
        ];
        let opml = export_subscriptions_opml(&subs);
        assert!(opml.contains("channel_id=UC_raag_systems"));
        assert!(opml.contains("Systems &amp; Craft &lt;Lab&gt;"));

        let parsed = import_subscriptions_auto(&opml);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].channel_id, "UC_raag_systems");
        assert_eq!(parsed[0].name, "Systems & Craft <Lab>");
        assert_eq!(parsed[1].channel_id, "UC_open_media");
    }

    #[test]
    fn description_timestamps_parse_single_and_multi_entries() {
        let desc = "Intro notes\n0:45 Audio pipeline\n12:10 Benchmarks";
        let jumps = extract_description_timestamps(desc, 1200);
        assert_eq!(jumps.len(), 2);
        assert_eq!(jumps[0].start_secs, 45);
        assert_eq!(jumps[0].title, "Audio pipeline");
        assert_eq!(jumps[1].start_secs, 730);
    }
}
