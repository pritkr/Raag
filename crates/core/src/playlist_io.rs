//! Playlist & Queue Export / Import (Extended M3U and JSON `PlaylistExportV1`).
//!
//! Supports exporting any queue or playlist to portable `#EXTM3U` or JSON,
//! and importing M3U/JSON back into Resonance [`Track`] lists with strict validation.

use std::fmt::Write as _;

use resonance_contract::{AlbumRef, ArtistRef, Track};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::unix_secs;

pub const MAX_IMPORT_TRACKS: usize = 2_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistExportTrack {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub artists: Vec<String>,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub artwork_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistExportV1 {
    pub schema_version: u32,
    pub title: String,
    pub exported_at_unix_secs: u64,
    pub tracks: Vec<PlaylistExportTrack>,
}

/// Exports `tracks` as an Extended M3U (`#EXTM3U`) playlist with YouTube Music watch URLs
/// (or `raag://track/<id>` for local tracks).
pub fn export_m3u(title: &str, tracks: &[Track]) -> String {
    let mut out = String::new();
    let _ok = writeln!(out, "#EXTM3U").is_ok();
    let clean_title = title.replace(['\r', '\n'], " ");
    if !clean_title.trim().is_empty() {
        let _ok = writeln!(out, "#PLAYLIST:{clean_title}").is_ok();
    }
    for track in tracks {
        let secs = (track.duration_ms / 1000) as i64;
        let artist = track.artist_display().replace(['\r', '\n'], " ");
        let song = track.title.replace(['\r', '\n'], " ");
        let _ok = writeln!(out, "#EXTINF:{secs},{artist} - {song}").is_ok();
        if track.id.starts_with("local:") {
            let _ok = writeln!(out, "raag://track/{}", track.id).is_ok();
        } else {
            let _ok = writeln!(out, "https://music.youtube.com/watch?v={}", track.id).is_ok();
        }
    }
    out
}

/// Exports `tracks` as pretty-printed [`PlaylistExportV1`] JSON.
pub fn export_json(title: &str, tracks: &[Track]) -> Result<String, String> {
    let doc = PlaylistExportV1 {
        schema_version: 1,
        title: title.to_owned(),
        exported_at_unix_secs: unix_secs(),
        tracks: tracks
            .iter()
            .map(|t| PlaylistExportTrack {
                id: t.id.clone(),
                title: t.title.clone(),
                artists: t.artists.iter().map(|a| a.name.clone()).collect(),
                album: t.album.as_ref().map(|a| a.title.clone()),
                duration_ms: t.duration_ms,
                artwork_url: t.artwork_url.clone(),
            })
            .collect(),
    };
    serde_json::to_string_pretty(&doc).map_err(|e| format!("playlist JSON encode failed: {e}"))
}

/// Imports tracks from a JSON [`PlaylistExportV1`] payload (or bare JSON track array).
pub fn import_json(raw: &str) -> Result<(String, Vec<Track>), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty playlist payload".to_owned());
    }
    if let Ok(doc) = serde_json::from_str::<PlaylistExportV1>(trimmed) {
        if doc.schema_version != 1 {
            return Err(format!(
                "unsupported playlist schema_version {}",
                doc.schema_version
            ));
        }
        let tracks = convert_export_tracks(doc.tracks)?;
        return Ok((doc.title, tracks));
    }
    if let Ok(bare) = serde_json::from_str::<Vec<PlaylistExportTrack>>(trimmed) {
        let tracks = convert_export_tracks(bare)?;
        return Ok(("Imported Playlist".to_owned(), tracks));
    }
    Err("invalid playlist JSON format".to_owned())
}

/// Imports tracks from an M3U / Extended M3U text document.
pub fn import_m3u(raw: &str) -> Result<(String, Vec<Track>), String> {
    let mut playlist_title = "Imported Playlist".to_owned();
    let mut tracks = Vec::new();
    let mut pending_meta: Option<(u64, String, String)> = None;

    for raw_line in raw.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(name) = line.strip_prefix("#PLAYLIST:") {
            let clean = name.trim();
            if !clean.is_empty() {
                playlist_title = clean.to_owned();
            }
            continue;
        }
        if let Some(extinf) = line.strip_prefix("#EXTINF:") {
            pending_meta = Some(parse_extinf(extinf));
            continue;
        }
        if line.starts_with('#') {
            continue;
        }

        if let Some(video_id) = extract_track_id(line) {
            let (duration_ms, artist_name, title) = pending_meta
                .take()
                .unwrap_or_else(|| (0, "Unknown Artist".to_owned(), video_id.clone()));
            tracks.push(Track {
                id: video_id,
                title,
                artists: vec![ArtistRef {
                    id: None,
                    name: artist_name,
                }],
                album: None,
                duration_ms,
                artwork_url: None,
                is_explicit: false,
                is_liked: false,
                is_video: false,
            });
            if tracks.len() >= MAX_IMPORT_TRACKS {
                break;
            }
        } else {
            pending_meta = None;
        }
    }

    if tracks.is_empty() {
        return Err("no valid YouTube Music or Raag track entries found in M3U".to_owned());
    }
    Ok((playlist_title, tracks))
}

/// Automatically detects JSON vs M3U and parses into `(playlist_title, tracks)`.
pub fn import_auto(raw: &str) -> Result<(String, Vec<Track>), String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        import_json(trimmed)
    } else {
        import_m3u(trimmed)
    }
}

fn convert_export_tracks(items: Vec<PlaylistExportTrack>) -> Result<Vec<Track>, String> {
    let mut out = Vec::new();
    for item in items.into_iter().take(MAX_IMPORT_TRACKS) {
        let id = item.id.trim().to_owned();
        if id.is_empty() || !is_safe_track_id(&id) {
            continue;
        }
        let title = if item.title.trim().is_empty() {
            id.clone()
        } else {
            item.title.trim().to_owned()
        };
        let artists: Vec<ArtistRef> = if item.artists.is_empty() {
            vec![ArtistRef {
                id: None,
                name: "Unknown Artist".to_owned(),
            }]
        } else {
            item.artists
                .into_iter()
                .filter(|s| !s.trim().is_empty())
                .map(|name| ArtistRef { id: None, name })
                .collect()
        };
        out.push(Track {
            id,
            title,
            artists,
            album: item.album.filter(|a| !a.trim().is_empty()).map(|title| AlbumRef {
                id: None,
                title,
            }),
            duration_ms: item.duration_ms,
            artwork_url: item.artwork_url,
            is_explicit: false,
            is_liked: false,
            is_video: false,
        });
    }
    if out.is_empty() {
        return Err("playlist JSON contained no valid tracks".to_owned());
    }
    Ok(out)
}

fn parse_extinf(extinf: &str) -> (u64, String, String) {
    let (secs_part, label_part) = extinf.split_once(',').unwrap_or((extinf, ""));
    let secs = secs_part
        .split_whitespace()
        .next()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0)
        .max(0) as u64;
    let label = label_part.trim();
    if let Some((artist, title)) = label.split_once(" - ") {
        let a = artist.trim();
        let t = title.trim();
        (
            secs.saturating_mul(1000),
            if a.is_empty() {
                "Unknown Artist".to_owned()
            } else {
                a.to_owned()
            },
            if t.is_empty() {
                "Untitled".to_owned()
            } else {
                t.to_owned()
            },
        )
    } else {
        (
            secs.saturating_mul(1000),
            "Unknown Artist".to_owned(),
            if label.is_empty() {
                "Untitled".to_owned()
            } else {
                label.to_owned()
            },
        )
    }
}

fn extract_track_id(entry: &str) -> Option<String> {
    if let Some(rest) = entry.strip_prefix("raag://track/") {
        let id = rest.trim();
        return is_safe_track_id(id).then(|| id.to_owned());
    }
    if let Ok(parsed) = Url::parse(entry) {
        if let Some(host) = parsed.host_str() {
            let lower = host.to_ascii_lowercase();
            if lower.ends_with("youtube.com") || lower == "youtu.be" {
                if let Some((_, v)) = parsed.query_pairs().find(|(k, _)| k == "v") {
                    let id = v.trim();
                    if is_safe_track_id(id) {
                        return Some(id.to_owned());
                    }
                }
                if lower == "youtu.be"
                    && let Some(seg) = parsed.path_segments().and_then(|mut s| s.next())
                    && is_safe_track_id(seg)
                {
                    return Some(seg.to_owned());
                }
            }
        }
    }
    if is_safe_track_id(entry) && (entry.len() == 11 || entry.starts_with("local:")) {
        return Some(entry.to_owned());
    }
    None
}

fn is_safe_track_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_track() -> Track {
        Track {
            id: "dQw4w9WgXcQ".to_owned(),
            title: "Midnight Echo".to_owned(),
            artists: vec![ArtistRef {
                id: None,
                name: "Nila".to_owned(),
            }],
            album: Some(AlbumRef {
                id: None,
                title: "Nocturne".to_owned(),
            }),
            duration_ms: 215_000,
            artwork_url: None,
            is_explicit: false,
            is_liked: false,
            is_video: false,
        }
    }

    #[test]
    fn m3u_roundtrip_preserves_id_title_artist_and_duration() {
        let exported = export_m3u("Late Night", &[sample_track()]);
        let parsed = import_auto(&exported);
        assert!(parsed.is_ok());
        if let Ok((title, tracks)) = parsed {
            assert_eq!(title, "Late Night");
            assert_eq!(tracks.len(), 1);
            assert_eq!(tracks[0].id, "dQw4w9WgXcQ");
            assert_eq!(tracks[0].title, "Midnight Echo");
            assert_eq!(tracks[0].artist_display(), "Nila");
            assert_eq!(tracks[0].duration_ms, 215_000);
        }
    }

    #[test]
    fn json_roundtrip_preserves_metadata() {
        let exported_res = export_json("Favorites", &[sample_track()]);
        assert!(exported_res.is_ok());
        if let Ok(exported) = exported_res {
            let parsed = import_auto(&exported);
            assert!(parsed.is_ok());
            if let Ok((title, tracks)) = parsed {
                assert_eq!(title, "Favorites");
                assert_eq!(tracks.len(), 1);
                assert_eq!(tracks[0].id, "dQw4w9WgXcQ");
                assert_eq!(
                    tracks[0].album.as_ref().map(|a| a.title.as_str()),
                    Some("Nocturne")
                );
            }
        }
    }
}
