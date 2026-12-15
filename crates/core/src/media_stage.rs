//! On-disk staging for platform media elements that cannot stream http(s).
//!
//! NSH 0.9's Android host hands every media URL to
//! `MediaPlayer.setDataSource(Context, Uri)`, an overload that only understands
//! `content:` and `file:` URIs — an `http(s)` source fails with
//! `No content provider` before any byte is read, and a staged HLS master
//! fails inside MediaPlayer. Linux's GTK element attaches neither a remote
//! HLS stream nor the staged master (`Adaptive demuxer is not streams-aware`
//! / `Failed to pause`). Both therefore play a single local media file.
//!
//! Googlevideo refuses progressive files past ~3 MiB without a PO token
//! (plain GETs, open-ended ranges and large ranges all answer 403), but
//! HLS segment URLs are authorized without one. The watch pipeline thus
//! downloads the visionOS HLS video+audio segment slices and remuxes them
//! into one local MPEG-TS ([`stage_hls_ts`]): video packets pass through,
//! AAC frames are packetized into TS and interleaved by PTS. macOS streams
//! https directly and never stages.

use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use resonance_contract::{CacheError, CoreError, CoreResult, ProviderError};

/// Largest HLS master accepted when staging (YouTube masters are ~30 KB).
pub const MAX_PLAYLIST_BYTES: u64 = 2 * 1024 * 1024;
/// Largest audio track accepted when staging a single track.
pub const MAX_AUDIO_BYTES: u64 = 512 * 1024 * 1024;
/// Largest muxed video accepted when staging a single track.
///
/// Android's `MediaPlayer` cannot open a remote HLS master, so the watch
/// pipeline downloads the progressive 360p MP4 first. An hour of that rung is
/// roughly 80 MB; the cap leaves room for long videos without unbounded disk use.
pub const MAX_VIDEO_BYTES: u64 = 512 * 1024 * 1024;

fn network_err(err: impl std::fmt::Display) -> CoreError {
    CoreError::Provider(ProviderError::Network(err.to_string()))
}

fn io_err(err: impl std::fmt::Display) -> CoreError {
    CoreError::Cache(CacheError::Io(err.to_string()))
}

fn http_client(timeout: Duration) -> CoreResult<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(timeout)
        .build()
        .map_err(network_err)
}

/// Keeps only URL-safe ASCII in a staged file name.
fn sanitize_key(key: &str) -> String {
    let mut safe: String = key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if safe.is_empty() {
        safe.push_str("media");
    }
    safe
}

async fn fetch_bytes(url: &str, max_bytes: u64, timeout: Duration) -> CoreResult<Vec<u8>> {
    let client = http_client(timeout)?;
    let response = client.get(url).send().await.map_err(network_err)?;
    let status = response.status();
    if !status.is_success() {
        return Err(CoreError::Provider(ProviderError::Http {
            status: status.as_u16(),
            message: format!("staging {url}"),
        }));
    }
    if let Some(length) = response.content_length()
        && length > max_bytes
    {
        return Err(CoreError::Provider(ProviderError::Network(format!(
            "staged source too large ({length} > {max_bytes} bytes)"
        ))));
    }
    let body = response.bytes().await.map_err(network_err)?;
    if body.len() as u64 > max_bytes {
        return Err(CoreError::Provider(ProviderError::Network(format!(
            "staged source too large ({} > {max_bytes} bytes)",
            body.len()
        ))));
    }
    Ok(body.to_vec())
}

async fn write_atomic(dir: &Path, name: &str, data: &[u8]) -> CoreResult<PathBuf> {
    tokio::fs::create_dir_all(dir).await.map_err(io_err)?;
    let dest = dir.join(name);
    let tmp = dir.join(format!("{name}.tmp"));
    tokio::fs::write(&tmp, data).await.map_err(io_err)?;
    tokio::fs::rename(&tmp, &dest).await.map_err(io_err)?;
    Ok(dest)
}

/// Downloads an HLS master playlist and returns the local `.m3u8` path.
///
/// The master is rewritten only if it contains relative URIs; YouTube's master
/// uses absolute https variant URLs, which the platform HLS parser fetches
/// itself.
pub async fn stage_playlist(dir: &Path, key: &str, url: &str) -> CoreResult<PathBuf> {
    let name = format!("{}.m3u8", sanitize_key(key));
    let body = fetch_bytes(url, MAX_PLAYLIST_BYTES, Duration::from_secs(30)).await?;
    let text = String::from_utf8_lossy(&body).into_owned();
    let rewritten = absolutize_playlist(&text, url);
    write_atomic(dir, &name, rewritten.as_bytes()).await
}

/// Downloads a full media track and returns the local path.
///
/// Used for muxed video on Android/Linux and audio on Android: the native
/// elements only play local files. The body streams straight to disk so a
/// long video never has to fit in memory.
pub async fn stage_media(
    dir: &Path,
    key: &str,
    url: &str,
    extension: &str,
    max_bytes: u64,
    user_agent: Option<&str>,
) -> CoreResult<PathBuf> {
    let ext = extension.trim_start_matches('.');
    let name = if ext.is_empty() {
        sanitize_key(key)
    } else {
        format!("{}.{}", sanitize_key(key), sanitize_key(ext))
    };
    let client = http_client(Duration::from_secs(600))?;
    tokio::fs::create_dir_all(dir).await.map_err(io_err)?;
    let dest = dir.join(&name);
    let tmp = dir.join(format!("{name}.tmp"));
    let mut file = tokio::fs::File::create(&tmp).await.map_err(io_err)?;
    // Googlevideo answers plain GETs and open-ended or large ranges with
    // 403; small bounded ranges succeed, but cumulative delivery of one
    // signed progressive URL stops after ~3 MiB without a PO token.
    // Fetch sequentially in 1 MiB ranges so short tracks stage completely;
    // longer ones fail cleanly here instead of truncating silently.
    const CHUNK: u64 = 1024 * 1024;
    let mut written: u64 = 0;
    'download: loop {
        let offset = written;
        let end = offset.saturating_add(CHUNK - 1);
        let mut request = client
            .get(url)
            .header(reqwest::header::RANGE, format!("bytes={offset}-{end}"));
        if let Some(user_agent) = user_agent {
            request = request.header(reqwest::header::USER_AGENT, user_agent);
        }
        let mut response = request.send().await.map_err(network_err)?;
        let status = response.status();
        if offset == 0 && status == reqwest::StatusCode::OK {
            // Range ignored: stream the whole body in this one response.
            if let Some(length) = response.content_length()
                && length > max_bytes
            {
                drop(file);
                let _ = tokio::fs::remove_file(&tmp).await;
                return Err(CoreError::Provider(ProviderError::Network(format!(
                    "staged source too large ({length} > {max_bytes} bytes)"
                ))));
            }
            while let Some(chunk) = response.chunk().await.map_err(network_err)? {
                written += chunk.len() as u64;
                if written > max_bytes {
                    drop(file);
                    let _ = tokio::fs::remove_file(&tmp).await;
                    return Err(CoreError::Provider(ProviderError::Network(format!(
                        "staged source too large ({written} > {max_bytes} bytes)"
                    ))));
                }
                tokio::io::AsyncWriteExt::write_all(&mut file, &chunk)
                    .await
                    .map_err(io_err)?;
            }
            break 'download;
        }
        if !status.is_success() {
            drop(file);
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(CoreError::Provider(ProviderError::Http {
                status: status.as_u16(),
                message: format!("staging {url}"),
            }));
        }
        let total = content_range_total(response.headers());
        if let Some(total) = total
            && total > max_bytes
        {
            drop(file);
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(CoreError::Provider(ProviderError::Network(format!(
                "staged source too large ({total} > {max_bytes} bytes)"
            ))));
        }
        let mut got: u64 = 0;
        while let Some(chunk) = response.chunk().await.map_err(network_err)? {
            got += chunk.len() as u64;
            written += chunk.len() as u64;
            if written > max_bytes {
                drop(file);
                let _ = tokio::fs::remove_file(&tmp).await;
                return Err(CoreError::Provider(ProviderError::Network(format!(
                    "staged source too large ({written} > {max_bytes} bytes)"
                ))));
            }
            tokio::io::AsyncWriteExt::write_all(&mut file, &chunk)
                .await
                .map_err(io_err)?;
        }
        if got == 0 {
            drop(file);
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(CoreError::Provider(ProviderError::Network(
                "staged source returned an empty range".to_owned(),
            )));
        }
        if total.is_some_and(|t| written >= t) || got < CHUNK {
            break 'download;
        }
    }
    tokio::io::AsyncWriteExt::flush(&mut file)
        .await
        .map_err(io_err)?;
    drop(file);
    tokio::fs::rename(&tmp, &dest).await.map_err(io_err)?;
    Ok(dest)
}

//
// ---------------------------------------------------------------------------
// HLS segment staging + MPEG-TS remux
//
// Googlevideo caps cumulative progressive delivery at ~3 MiB per signed URL
// without a PO token (verified: 1 MiB ranged chunks succeed for the first
// three chunks, then 403), which makes the old muxed-MP4 staging unusable
// for full videos. HLS segment URLs (the visionOS master's slices) are
// authorized without a PO token and fetch cleanly to the last segment.
// The demuxed renditions are an H.264 TS stream plus a raw AAC (ADTS)
// stream, so staging downloads both and remuxes them into one local .ts
// file that Android MediaPlayer and GTK/GStreamer both decode directly.

const HLS_FETCH_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
/// Largest variant (media) playlist accepted when staging segments.
pub const MAX_VARIANT_PLAYLIST_BYTES: u64 = 16 * 1024 * 1024;
const TS_PACKET_LEN: usize = 188;
const ADTS_SAMPLE_RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];

/// One playable rendition picked out of an HLS master playlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HlsRendition {
    /// URL of the video variant (media playlist).
    pub video_url: String,
    /// URL of the matching audio rendition playlist, when the variant
    /// declares an AUDIO group.
    pub audio_url: Option<String>,
}

fn hls_attr_value(tag: &str, key: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i] == b',' || bytes[i] == b' ') {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && bytes[i] != b'=' && bytes[i] != b',' {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            break;
        }
        let name = &tag[start..i];
        i += 1;
        let value: &str = if i < bytes.len() && bytes[i] == b'"' {
            i += 1;
            let value_start = i;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            let value = &tag[value_start..i];
            if i < bytes.len() {
                i += 1;
            }
            value
        } else {
            let value_start = i;
            while i < bytes.len() && bytes[i] != b',' {
                i += 1;
            }
            &tag[value_start..i]
        };
        if name == key {
            return Some(value.to_owned());
        }
    }
    None
}

/// Picks the most watchable rendition from an HLS master: an AVC variant
/// closest to 360p and, from its AUDIO group, the English-original audio
/// rendition when present. Returns None when the master has no AVC
/// variant (the platform decoders need H.264 in MPEG-TS).
pub fn parse_hls_master(text: &str) -> Option<HlsRendition> {
    use std::cmp::Reverse;

    struct MediaRendition {
        uri: String,
        group: String,
        language: String,
        name: String,
    }
    struct Variant {
        uri: String,
        codecs: String,
        height: u64,
        bandwidth: u64,
        audio_group: Option<String>,
    }

    let mut medias: Vec<MediaRendition> = Vec::new();
    let mut variants: Vec<Variant> = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let line = line.trim();
        if let Some(attrs) = line.strip_prefix("#EXT-X-MEDIA:") {
            if hls_attr_value(attrs, "TYPE").as_deref() == Some("AUDIO")
                && let Some(uri) = hls_attr_value(attrs, "URI")
            {
                medias.push(MediaRendition {
                    uri,
                    group: hls_attr_value(attrs, "GROUP-ID").unwrap_or_default(),
                    language: hls_attr_value(attrs, "LANGUAGE").unwrap_or_default(),
                    name: hls_attr_value(attrs, "NAME").unwrap_or_default(),
                });
            }
        } else if let Some(attrs) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let uri = lines
                .by_ref()
                .find(|next| {
                    let trimmed = next.trim();
                    !trimmed.is_empty() && !trimmed.starts_with('#')
                })?
                .trim()
                .to_owned();
            let resolution = hls_attr_value(attrs, "RESOLUTION").unwrap_or_default();
            variants.push(Variant {
                uri,
                codecs: hls_attr_value(attrs, "CODECS").unwrap_or_default(),
                height: resolution
                    .rsplit('x')
                    .next()
                    .and_then(|h| h.parse::<u64>().ok())
                    .unwrap_or(0),
                bandwidth: hls_attr_value(attrs, "BANDWIDTH")
                    .and_then(|b| b.parse::<u64>().ok())
                    .unwrap_or(0),
                audio_group: hls_attr_value(attrs, "AUDIO"),
            });
        }
    }

    let video = variants
        .into_iter()
        .filter(|variant| variant.codecs.contains("avc1"))
        .max_by_key(|variant| (Reverse(variant.height.abs_diff(360)), variant.bandwidth))?;
    let audio_url = video.audio_group.as_ref().and_then(|group| {
        let mut candidates: Vec<&MediaRendition> = medias
            .iter()
            .filter(|media| &media.group == group)
            .collect();
        candidates.sort_by_key(|media| {
            let english = media.language.eq_ignore_ascii_case("en");
            let original = media.name.to_ascii_lowercase().contains("original");
            if english && original {
                0
            } else if english {
                1
            } else {
                2
            }
        });
        candidates.first().map(|media| media.uri.clone())
    });
    Some(HlsRendition {
        video_url: video.uri,
        audio_url,
    })
}

fn resolve_url(base: &str, candidate: &str) -> String {
    url::Url::parse(base)
        .ok()
        .and_then(|base_url| base_url.join(candidate).ok())
        .map(|url| url.to_string())
        .unwrap_or_else(|| candidate.to_owned())
}

fn playlist_segments(text: &str, base: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| resolve_url(base, line))
        .collect()
}

async fn fetch_playlist_text(
    client: &reqwest::Client,
    url: &str,
    max_bytes: u64,
) -> CoreResult<String> {
    let response = client
        .get(url)
        .header(reqwest::header::USER_AGENT, HLS_FETCH_UA)
        .send()
        .await
        .map_err(network_err)?;
    let status = response.status();
    if !status.is_success() {
        return Err(CoreError::Provider(ProviderError::Http {
            status: status.as_u16(),
            message: "staging HLS playlist".to_owned(),
        }));
    }
    let body = response.bytes().await.map_err(network_err)?;
    if body.len() as u64 > max_bytes {
        return Err(CoreError::Provider(ProviderError::Network(format!(
            "staged playlist too large ({} > {max_bytes} bytes)",
            body.len()
        ))));
    }
    Ok(String::from_utf8_lossy(&body).into_owned())
}

async fn download_segments(
    client: &reqwest::Client,
    urls: &[String],
    dest: &Path,
    budget: &mut u64,
) -> CoreResult<()> {
    let mut file = tokio::fs::File::create(dest).await.map_err(io_err)?;
    for url in urls {
        let mut response = client
            .get(url)
            .header(reqwest::header::USER_AGENT, HLS_FETCH_UA)
            .send()
            .await
            .map_err(network_err)?;
        let status = response.status();
        if !status.is_success() {
            return Err(CoreError::Provider(ProviderError::Http {
                status: status.as_u16(),
                message: "staging HLS segment".to_owned(),
            }));
        }
        while let Some(chunk) = response.chunk().await.map_err(network_err)? {
            if chunk.len() as u64 > *budget {
                return Err(CoreError::Provider(ProviderError::Network(
                    "staged HLS segments too large".to_owned(),
                )));
            }
            *budget -= chunk.len() as u64;
            tokio::io::AsyncWriteExt::write_all(&mut file, &chunk)
                .await
                .map_err(io_err)?;
        }
    }
    tokio::io::AsyncWriteExt::flush(&mut file)
        .await
        .map_err(io_err)?;
    Ok(())
}

/// Downloads the HLS video+audio segment slices for `master_url` and
/// remuxes them into one local MPEG-TS file the platform decoders play
/// directly. Falls back to a video-only TS when the master declares no
/// audio rendition.
pub async fn stage_hls_ts(
    dir: &Path,
    key: &str,
    master_url: &str,
    max_bytes: u64,
) -> CoreResult<PathBuf> {
    let client = http_client(Duration::from_secs(60))?;
    let master = fetch_playlist_text(&client, master_url, MAX_PLAYLIST_BYTES).await?;
    let Some(rendition) = parse_hls_master(&master) else {
        return Err(CoreError::Provider(ProviderError::Network(
            "no AVC rendition in HLS master".to_owned(),
        )));
    };
    let video_url = resolve_url(master_url, &rendition.video_url);
    let video_playlist =
        fetch_playlist_text(&client, &video_url, MAX_VARIANT_PLAYLIST_BYTES).await?;
    let video_segments = playlist_segments(&video_playlist, &video_url);
    if video_segments.is_empty() {
        return Err(CoreError::Provider(ProviderError::Network(
            "HLS video playlist has no segments".to_owned(),
        )));
    }
    let audio_segments = match &rendition.audio_url {
        Some(audio) => {
            let audio_url = resolve_url(master_url, audio);
            let playlist =
                fetch_playlist_text(&client, &audio_url, MAX_VARIANT_PLAYLIST_BYTES).await?;
            let segments = playlist_segments(&playlist, &audio_url);
            if segments.is_empty() {
                None
            } else {
                Some(segments)
            }
        }
        None => None,
    };

    tokio::fs::create_dir_all(dir).await.map_err(io_err)?;
    let name = sanitize_key(key);
    let video_part = dir.join(format!("{name}.hls-video.part"));
    let audio_part = dir.join(format!("{name}.hls-audio.part"));
    let tmp = dir.join(format!("{name}.ts.tmp"));
    let dest = dir.join(format!("{name}.ts"));

    let mut budget = max_bytes;
    let downloaded = async {
        download_segments(&client, &video_segments, &video_part, &mut budget).await?;
        if let Some(segments) = &audio_segments {
            download_segments(&client, segments, &audio_part, &mut budget).await?;
        }
        Ok::<(), CoreError>(())
    }
    .await;
    if let Err(err) = downloaded {
        let _ = tokio::fs::remove_file(&video_part).await;
        let _ = tokio::fs::remove_file(&audio_part).await;
        return Err(err);
    }

    let remuxed = if audio_segments.is_some() {
        let (video, audio, out) = (video_part.clone(), audio_part.clone(), tmp.clone());
        match tokio::task::spawn_blocking(move || remux_ts(&video, &audio, &out)).await {
            Ok(result) => result,
            Err(err) => Err(io_err(format!("remux task failed: {err}"))),
        }
    } else {
        tokio::fs::rename(&video_part, &tmp).await.map_err(io_err)
    };
    let _ = tokio::fs::remove_file(&video_part).await;
    let _ = tokio::fs::remove_file(&audio_part).await;
    if let Err(err) = remuxed {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(err);
    }
    tokio::fs::rename(&tmp, &dest).await.map_err(io_err)?;
    Ok(dest)
}

fn packet_pid(packet: &[u8; TS_PACKET_LEN]) -> u16 {
    (((packet[1] & 0x1F) as u16) << 8) | packet[2] as u16
}

fn payload_offset(packet: &[u8; TS_PACKET_LEN]) -> usize {
    match (packet[3] >> 4) & 0x03 {
        2 | 3 => 5 + packet[4] as usize,
        _ => 4,
    }
}

fn section_start(packet: &[u8; TS_PACKET_LEN]) -> Option<usize> {
    let offset = payload_offset(packet);
    let start = offset
        .checked_add(1)?
        .checked_add(*packet.get(offset)? as usize)?;
    (start < TS_PACKET_LEN).then_some(start)
}

fn section_length(packet: &[u8; TS_PACKET_LEN], start: usize) -> Option<usize> {
    Some((((packet[start + 1] & 0x0F) as usize) << 8) | packet[start + 2] as usize)
}

fn parse_pat(packet: &[u8; TS_PACKET_LEN]) -> Option<u16> {
    let start = section_start(packet)?;
    if start + 8 > TS_PACKET_LEN || packet[start] != 0x00 {
        return None;
    }
    let entries_end = (start + 3 + section_length(packet, start)?)
        .saturating_sub(4)
        .min(TS_PACKET_LEN);
    let mut i = start + 8;
    while i + 4 <= entries_end {
        let program = ((packet[i] as u16) << 8) | packet[i + 1] as u16;
        let pid = (((packet[i + 2] & 0x1F) as u16) << 8) | packet[i + 3] as u16;
        if program != 0 {
            return Some(pid);
        }
        i += 4;
    }
    None
}

fn parse_pmt(packet: &[u8; TS_PACKET_LEN]) -> Option<(u16, Vec<(u8, u16)>)> {
    let start = section_start(packet)?;
    if start + 12 > TS_PACKET_LEN || packet[start] != 0x02 {
        return None;
    }
    let section_end = (start + 3 + section_length(packet, start)?).min(TS_PACKET_LEN);
    let pcr_pid = (((packet[start + 8] & 0x1F) as u16) << 8) | packet[start + 9] as u16;
    let info_len = (((packet[start + 10] & 0x0F) as usize) << 8) | packet[start + 11] as usize;
    let streams_end = section_end.saturating_sub(4);
    let mut streams = Vec::new();
    let mut i = start + 12 + info_len;
    while i + 5 <= streams_end {
        let stream_type = packet[i];
        let pid = (((packet[i + 1] & 0x1F) as u16) << 8) | packet[i + 2] as u16;
        let es_info_len = (((packet[i + 3] & 0x0F) as usize) << 8) | packet[i + 4] as usize;
        streams.push((stream_type, pid));
        i += 5 + es_info_len;
    }
    Some((pcr_pid, streams))
}

fn decode_timestamp(bytes: &[u8]) -> u64 {
    (((bytes[0] >> 1) & 0x07) as u64) << 30
        | (bytes[1] as u64) << 22
        | (((bytes[2] >> 1) & 0x7F) as u64) << 15
        | (bytes[3] as u64) << 7
        | ((bytes[4] >> 1) & 0x7F) as u64
}

fn encode_timestamp(out: &mut [u8; 5], prefix: u8, value: u64) {
    out[0] = (prefix << 4) | (((value >> 30) & 0x07) as u8) << 1 | 1;
    out[1] = (value >> 22) as u8;
    out[2] = (((value >> 15) & 0x7F) as u8) << 1 | 1;
    out[3] = (value >> 7) as u8;
    out[4] = ((value & 0x7F) as u8) << 1 | 1;
}

fn pes_pts(payload: &[u8]) -> Option<u64> {
    if payload.len() < 14 || payload[0] != 0 || payload[1] != 0 || payload[2] != 1 {
        return None;
    }
    if (payload[7] >> 6) & 0x03 == 0 {
        return None;
    }
    Some(decode_timestamp(&payload[9..14]))
}

fn mpeg_crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &byte in data {
        crc ^= (byte as u32) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04C1_1DB7
            } else {
                crc << 1
            };
        }
    }
    crc
}

fn section_packet(pid: u16, cc: &mut u8, section: &[u8]) -> [u8; TS_PACKET_LEN] {
    let mut packet = [0xFFu8; TS_PACKET_LEN];
    packet[0] = 0x47;
    packet[1] = 0x40 | (((pid >> 8) & 0x1F) as u8);
    packet[2] = (pid & 0xFF) as u8;
    // Adaptation-field control 01 = payload only (00 is reserved and
    // strict demuxers drop the packet).
    packet[3] = 0x10 | (*cc & 0x0F);
    *cc = cc.wrapping_add(1);
    packet[4] = 0x00;
    let body_len = section.len().min(TS_PACKET_LEN - 5);
    packet[5..5 + body_len].copy_from_slice(&section[..body_len]);
    packet
}

fn pat_section_bytes(pmt_pid: u16) -> Vec<u8> {
    let mut section = vec![
        0x00,
        0xB0,
        0x0D,
        0x00,
        0x01,
        0xC1,
        0x00,
        0x00,
        0x00,
        0x01,
        0xE0 | ((pmt_pid >> 8) as u8),
        (pmt_pid & 0xFF) as u8,
    ];
    section.extend_from_slice(&mpeg_crc32(&section).to_be_bytes());
    section
}

fn pmt_section_bytes(pcr_pid: u16, streams: &[(u8, u16)]) -> Vec<u8> {
    let section_length = 9 + 5 * streams.len() + 4;
    let mut section = vec![
        0x02,
        0xB0 | ((section_length >> 8) as u8),
        (section_length & 0xFF) as u8,
        0x00,
        0x01,
        0xC1,
        0x00,
        0x00,
        0xE0 | ((pcr_pid >> 8) as u8),
        (pcr_pid & 0xFF) as u8,
        0xF0,
        0x00,
    ];
    for (stream_type, pid) in streams {
        section.push(*stream_type);
        section.push(0xE0 | ((pid >> 8) as u8));
        section.push((pid & 0xFF) as u8);
        section.extend_from_slice(&[0xF0, 0x00]);
    }
    section.extend_from_slice(&mpeg_crc32(&section).to_be_bytes());
    section
}

fn write_tables<W: std::io::Write>(
    writer: &mut W,
    pat_cc: &mut u8,
    pmt_cc: &mut u8,
    pmt_pid: u16,
    video_pid: u16,
    audio_pid: u16,
) -> CoreResult<()> {
    let pat = section_packet(0, pat_cc, &pat_section_bytes(pmt_pid));
    let pmt = section_packet(
        pmt_pid,
        pmt_cc,
        &pmt_section_bytes(video_pid, &[(0x1B, video_pid), (0x0F, audio_pid)]),
    );
    writer.write_all(&pat).map_err(io_err)?;
    writer.write_all(&pmt).map_err(io_err)?;
    Ok(())
}

fn audio_pes(frame: &[u8], pts: u64) -> Vec<u8> {
    let mut pes = Vec::with_capacity(frame.len() + 19);
    pes.extend_from_slice(&[0, 0, 1, 0xC0]);
    let pes_len = 3 + 5 + frame.len();
    pes.push((pes_len >> 8) as u8);
    pes.push((pes_len & 0xFF) as u8);
    pes.extend_from_slice(&[0x80, 0x80, 5]);
    let mut stamp = [0u8; 5];
    encode_timestamp(&mut stamp, 0b0010, pts);
    pes.extend_from_slice(&stamp);
    pes.extend_from_slice(frame);
    pes
}

fn pes_to_ts_packets(
    pes: &[u8],
    pid: u16,
    pts: u64,
    cc: &mut u8,
    out: &mut Vec<[u8; TS_PACKET_LEN]>,
) {
    let mut offset = 0;
    let mut first = true;
    loop {
        let remaining = pes.len() - offset;
        if !first && remaining == 0 {
            break;
        }
        let mut packet = [0xFFu8; TS_PACKET_LEN];
        packet[0] = 0x47;
        packet[1] = (((pid >> 8) & 0x1F) as u8) | if first { 0x40 } else { 0x00 };
        packet[2] = (pid & 0xFF) as u8;
        if first {
            packet[3] = 0x30 | (*cc & 0x0F);
            packet[4] = 7;
            packet[5] = 0x10;
            let base = pts & 0x1_FFFF_FFFF;
            packet[6] = (base >> 25) as u8;
            packet[7] = (base >> 17) as u8;
            packet[8] = (base >> 9) as u8;
            packet[9] = (base >> 1) as u8;
            packet[10] = (((base & 1) as u8) << 7) | 0x7E;
            packet[11] = 0;
            let take = remaining.min(TS_PACKET_LEN - 12);
            packet[12..12 + take].copy_from_slice(&pes[offset..offset + take]);
            offset += take;
        } else if remaining > TS_PACKET_LEN - 4 {
            packet[3] = 0x10 | (*cc & 0x0F);
            let take = TS_PACKET_LEN - 4;
            packet[4..].copy_from_slice(&pes[offset..offset + take]);
            offset += take;
        } else if remaining == TS_PACKET_LEN - 4 {
            packet[3] = 0x10 | (*cc & 0x0F);
            packet[4..].copy_from_slice(&pes[offset..]);
            offset = pes.len();
        } else {
            let adaptation_len = (TS_PACKET_LEN - 5) - remaining;
            packet[3] = 0x30 | (*cc & 0x0F);
            packet[4] = adaptation_len as u8;
            packet[5] = 0x00;
            let start = 5 + adaptation_len;
            packet[start..TS_PACKET_LEN].copy_from_slice(&pes[offset..]);
            offset = pes.len();
        }
        *cc = cc.wrapping_add(1);
        out.push(packet);
        first = false;
        if offset >= pes.len() {
            break;
        }
    }
}

struct AdtsReader<R: Read> {
    inner: R,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
    primed: bool,
}

impl<R: Read> AdtsReader<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            buf: Vec::with_capacity(1 << 16),
            pos: 0,
            eof: false,
            primed: false,
        }
    }

    fn fill_more(&mut self) -> bool {
        if self.eof {
            return false;
        }
        if self.pos > 0 {
            self.buf.drain(..self.pos);
            self.pos = 0;
        }
        let mut tmp = [0u8; 65_536];
        match self.inner.read(&mut tmp) {
            Ok(0) => {
                self.eof = true;
                false
            }
            Ok(n) => {
                self.buf.extend_from_slice(&tmp[..n]);
                true
            }
            Err(_) => {
                self.eof = true;
                false
            }
        }
    }

    fn ensure(&mut self) -> bool {
        while self.buf.len() - self.pos < 7 && !self.eof {
            if !self.fill_more() {
                break;
            }
        }
        self.buf.len() - self.pos >= 7
    }

    fn ensure_frame(&mut self, len: usize) -> bool {
        while self.buf.len() - self.pos < len && !self.eof {
            if !self.fill_more() {
                break;
            }
        }
        self.buf.len() - self.pos >= len
    }

    fn prime(&mut self) {
        if self.primed {
            return;
        }
        self.primed = true;
        if self.ensure() && self.buf[self.pos..self.pos + 3] == *b"ID3" {
            let size = (((self.buf[self.pos + 6] & 0x7F) as usize) << 21)
                | (((self.buf[self.pos + 7] & 0x7F) as usize) << 14)
                | (((self.buf[self.pos + 8] & 0x7F) as usize) << 7)
                | ((self.buf[self.pos + 9] & 0x7F) as usize);
            let footer = if self.buf[self.pos + 5] & 0x10 != 0 {
                10
            } else {
                0
            };
            self.pos += 10 + size + footer;
        }
    }

    fn next_frame(&mut self) -> Option<(Vec<u8>, u32)> {
        self.prime();
        loop {
            let mut found: Option<usize> = None;
            let mut i = self.pos;
            while i + 1 < self.buf.len() {
                if self.buf[i] == 0xFF && self.buf[i + 1] & 0xF0 == 0xF0 {
                    found = Some(i);
                    break;
                }
                i += 1;
            }
            let Some(sync) = found else {
                if self.eof {
                    return None;
                }
                self.pos = self.buf.len().saturating_sub(1);
                if !self.fill_more() {
                    return None;
                }
                continue;
            };
            self.pos = sync;
            if !self.ensure() {
                return None;
            }
            // Refills may have compacted the buffer and reset `pos`;
            // the frame starts at the current `pos`, not the old `sync`.
            let start = self.pos;
            let header = [
                self.buf[start],
                self.buf[start + 1],
                self.buf[start + 2],
                self.buf[start + 3],
                self.buf[start + 4],
                self.buf[start + 5],
                self.buf[start + 6],
            ];
            let frame_len = (((header[3] & 0x03) as usize) << 11)
                | ((header[4] as usize) << 3)
                | ((header[5] as usize) >> 5);
            if frame_len < 7 {
                self.pos = start + 1;
                continue;
            }
            if !self.ensure_frame(frame_len) {
                return None;
            }
            let sample_index = ((header[2] >> 2) & 0x0F) as usize;
            let start = self.pos;
            let frame = self.buf[start..start + frame_len].to_vec();
            self.pos = start + frame_len;
            let sample_rate = ADTS_SAMPLE_RATES
                .get(sample_index)
                .copied()
                .unwrap_or(44_100);
            return Some((frame, sample_rate));
        }
    }
}

fn scan_video_ts<R: Read + Seek>(reader: &mut R) -> CoreResult<(u16, u16, u64)> {
    let mut pmt_pid: Option<u16> = None;
    let mut video_pid: Option<u16> = None;
    let mut first_pts: Option<u64> = None;
    let mut packet = [0u8; TS_PACKET_LEN];
    loop {
        match reader.read_exact(&mut packet) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(err) => return Err(io_err(err)),
        }
        if packet[0] != 0x47 {
            continue;
        }
        let pid = packet_pid(&packet);
        if pid == 0 && pmt_pid.is_none() {
            pmt_pid = parse_pat(&packet);
        }
        if pmt_pid == Some(pid) && video_pid.is_none() {
            if let Some((_, streams)) = parse_pmt(&packet) {
                video_pid = streams
                    .iter()
                    .find(|(stream_type, _)| *stream_type == 0x1B)
                    .or_else(|| streams.iter().find(|(stream_type, _)| *stream_type == 0x10))
                    .map(|(_, pid)| *pid);
            }
        }
        if let Some(video) = video_pid
            && pid == video
            && packet[1] & 0x40 != 0
            && first_pts.is_none()
        {
            let offset = payload_offset(&packet);
            if offset < TS_PACKET_LEN {
                first_pts = pes_pts(&packet[offset..]);
            }
        }
        if pmt_pid.is_some() && video_pid.is_some() && first_pts.is_some() {
            break;
        }
    }
    let (Some(pmt_pid), Some(video_pid), Some(first_pts)) = (pmt_pid, video_pid, first_pts) else {
        return Err(io_err("video TS carries no PAT/PMT or video PTS"));
    };
    reader.seek(SeekFrom::Start(0)).map_err(io_err)?;
    Ok((pmt_pid, video_pid, first_pts))
}

pub fn remux_ts(video_ts: &Path, audio_raw: &Path, out: &Path) -> CoreResult<()> {
    let video_file = std::fs::File::open(video_ts).map_err(io_err)?;
    let mut reader = BufReader::with_capacity(1 << 20, video_file);
    let (pmt_pid, video_pid, first_pts) = scan_video_ts(&mut reader)?;
    let audio_pid = [0x101u16, 0x102, 0x103, 0x104]
        .into_iter()
        .find(|pid| *pid != video_pid && *pid != pmt_pid)
        .unwrap_or(0x105);

    let out_file = std::fs::File::create(out).map_err(io_err)?;
    let mut writer = BufWriter::with_capacity(1 << 20, out_file);
    let mut pat_cc: u8 = 0;
    let mut pmt_cc: u8 = 0;
    let mut audio_cc: u8 = 0;
    write_tables(
        &mut writer,
        &mut pat_cc,
        &mut pmt_cc,
        pmt_pid,
        video_pid,
        audio_pid,
    )?;

    let audio_file = std::fs::File::open(audio_raw).map_err(io_err)?;
    let mut adts = AdtsReader::new(BufReader::with_capacity(1 << 16, audio_file));
    let mut samples: u64 = 0;
    let mut pending: Vec<[u8; TS_PACKET_LEN]> = Vec::new();
    let mut pending_pts: Option<u64> = None;
    let mut audio_done = false;
    let mut packets_since_tables: u64 = 0;

    macro_rules! next_audio_frame {
        () => {
            match adts.next_frame() {
                Some((frame, sample_rate)) => {
                    let pts = first_pts + (samples * 90_000) / sample_rate as u64;
                    samples += 1024;
                    let pes = audio_pes(&frame, pts);
                    pending_pts = Some(pts);
                    pes_to_ts_packets(&pes, audio_pid, pts, &mut audio_cc, &mut pending);
                    true
                }
                None => {
                    audio_done = true;
                    false
                }
            }
        };
    }

    let mut packet = [0u8; TS_PACKET_LEN];
    loop {
        if reader.read_exact(&mut packet).is_err() {
            break;
        }
        if packet[0] != 0x47 {
            continue;
        }
        let pid = packet_pid(&packet);
        if pid == 0 || pid == pmt_pid || pid == audio_pid {
            continue;
        }
        if pid == video_pid && packet[1] & 0x40 != 0 {
            let offset = payload_offset(&packet);
            if offset < TS_PACKET_LEN
                && let Some(video_pts) = pes_pts(&packet[offset..])
            {
                loop {
                    if pending_pts.is_none() && !audio_done {
                        next_audio_frame!();
                    }
                    match pending_pts {
                        Some(audio_pts) if audio_pts < video_pts => {
                            for pending_packet in pending.drain(..) {
                                writer.write_all(&pending_packet).map_err(io_err)?;
                            }
                            pending_pts = None;
                        }
                        _ => break,
                    }
                }
            }
            if packets_since_tables >= 1_000 {
                write_tables(
                    &mut writer,
                    &mut pat_cc,
                    &mut pmt_cc,
                    pmt_pid,
                    video_pid,
                    audio_pid,
                )?;
                packets_since_tables = 0;
            }
        }
        writer.write_all(&packet).map_err(io_err)?;
        packets_since_tables += 1;
    }

    loop {
        if pending_pts.is_none() {
            if audio_done || !next_audio_frame!() {
                break;
            }
        }
        let Some(_audio_pts) = pending_pts else {
            break;
        };
        for pending_packet in pending.drain(..) {
            writer.write_all(&pending_packet).map_err(io_err)?;
        }
        pending_pts = None;
    }
    writer.flush().map_err(io_err)?;
    Ok(())
}

fn content_range_total(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let value = headers.get(reqwest::header::CONTENT_RANGE)?.to_str().ok()?;
    value.rsplit('/').next()?.trim().parse::<u64>().ok()
}

/// Resolves playlist URIs against the manifest URL so a staged master keeps
/// working from `file://` when the source mixed relative and absolute URIs.
fn absolutize_playlist(text: &str, base: &str) -> String {
    let Ok(base_url) = url::Url::parse(base) else {
        return text.to_owned();
    };
    let mut out = String::with_capacity(text.len() + 64);
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("#EXT-X-MEDIA:") && trimmed.contains("URI=\"") {
            out.push_str(&rewrite_media_uri(trimmed, &base_url));
        } else if !trimmed.is_empty() && !trimmed.starts_with('#') {
            match base_url.join(trimmed) {
                Ok(resolved) => out.push_str(resolved.as_str()),
                Err(_) => out.push_str(trimmed),
            }
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

fn rewrite_media_uri(line: &str, base: &url::Url) -> String {
    let Some(start) = line.find("URI=\"") else {
        return line.to_owned();
    };
    let value_start = start + 5;
    let Some(end_rel) = line[value_start..].find('"') else {
        return line.to_owned();
    };
    let value_end = value_start + end_rel;
    let uri = &line[value_start..value_end];
    if uri.starts_with("http://") || uri.starts_with("https://") {
        return line.to_owned();
    }
    match base.join(uri) {
        Ok(resolved) => format!("{}{}{}", &line[..value_start], resolved, &line[value_end..]),
        Err(_) => line.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mpeg_crc32_matches_standard_check_value() {
        assert_eq!(mpeg_crc32(b"123456789"), 0x0376_E6E7);
    }

    #[test]
    fn timestamp_encoding_round_trips() {
        for value in [0u64, 1, 3003, 90_000, 0x1_FFFF_FFFF, 8_000_000_000] {
            let mut encoded = [0u8; 5];
            encode_timestamp(&mut encoded, 0b0010, value);
            assert_eq!(decode_timestamp(&encoded), value);
        }
    }

    #[test]
    fn parse_hls_master_picks_avc_360_and_english_original_audio() {
        let master = "#EXTM3U\n#EXT-X-MEDIA:URI=\"https://example.com/a_ar.m3u8\",TYPE=AUDIO,GROUP-ID=\"234\",LANGUAGE=\"ar\",NAME=\"Arabic - dubbed\"\n#EXT-X-MEDIA:URI=\"https://example.com/a_en.m3u8\",TYPE=AUDIO,GROUP-ID=\"234\",LANGUAGE=\"en\",NAME=\"English - original\"\n#EXT-X-STREAM-INF:BANDWIDTH=800000,CODECS=\"avc1.64002A,mp4a.40.2\",RESOLUTION=1920x1080,AUDIO=\"234\"\nhttps://example.com/v1080.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=488508,CODECS=\"avc1.4D401E,mp4a.40.2\",RESOLUTION=640x360,AUDIO=\"234\"\nhttps://example.com/v360.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=2000000,CODECS=\"vp09.00.41.08,mp4a.40.2\",RESOLUTION=1920x1080,AUDIO=\"234\"\nhttps://example.com/vp9.m3u8\n";
        let rendition = parse_hls_master(master).expect("rendition");
        assert_eq!(rendition.video_url, "https://example.com/v360.m3u8");
        assert_eq!(
            rendition.audio_url.as_deref(),
            Some("https://example.com/a_en.m3u8")
        );
    }

    #[test]
    fn adts_reader_skips_id3_and_yields_frames() {
        fn frame(payload_len: usize, fill: u8) -> Vec<u8> {
            let total = 7 + payload_len;
            let mut frame = vec![fill; total];
            frame[0] = 0xFF;
            frame[1] = 0xF1;
            frame[2] = 0x50;
            frame[3] = 0x80 | (((total >> 11) & 0x03) as u8);
            frame[4] = ((total >> 3) & 0xFF) as u8;
            frame[5] = ((total & 0x07) as u8) << 5 | 0x1F;
            frame[6] = 0xFC;
            frame
        }
        let mut data = b"ID3".to_vec();
        data.extend_from_slice(&[3, 0, 0, 0, 0, 0, 8]);
        data.extend_from_slice(&[0u8; 8]);
        let first = frame(10, 0xAB);
        let second = frame(5, 0xCD);
        data.extend_from_slice(&first);
        data.extend_from_slice(&second);
        let mut reader = AdtsReader::new(std::io::Cursor::new(data));
        let (got_first, rate) = reader.next_frame().expect("first frame");
        assert_eq!(rate, 44_100);
        assert_eq!(got_first, first);
        let (got_second, _) = reader.next_frame().expect("second frame");
        assert_eq!(got_second, second);
        assert!(reader.next_frame().is_none());
    }

    #[test]
    fn pes_packetization_reassembles() {
        let pes = audio_pes(&vec![0x5Au8; 500], 90_000);
        let mut packets = Vec::new();
        let mut cc = 0u8;
        pes_to_ts_packets(&pes, 0x101, 90_000, &mut cc, &mut packets);
        assert!(packets.len() >= 3);
        let mut reassembled = Vec::new();
        for packet in &packets {
            assert_eq!(packet[0], 0x47);
            assert_eq!(packet_pid(packet), 0x101);
            let offset = payload_offset(packet);
            reassembled.extend_from_slice(&packet[offset..]);
        }
        assert_eq!(reassembled, pes);
    }

    #[test]
    #[ignore = "needs downloaded HLS segment fixtures via RAAG_REMUX_VIDEO_TS / RAAG_REMUX_AUDIO_AAC / RAAG_REMUX_OUT"]
    fn remux_real_segment_fixtures() {
        let video = std::env::var("RAAG_REMUX_VIDEO_TS").expect("RAAG_REMUX_VIDEO_TS");
        let audio = std::env::var("RAAG_REMUX_AUDIO_AAC").expect("RAAG_REMUX_AUDIO_AAC");
        let out = std::env::var("RAAG_REMUX_OUT").expect("RAAG_REMUX_OUT");
        remux_ts(Path::new(&video), Path::new(&audio), Path::new(&out)).expect("remux");
        let metadata = std::fs::metadata(&out).expect("output metadata");
        assert!(metadata.len() > 1_000_000);
    }
}
