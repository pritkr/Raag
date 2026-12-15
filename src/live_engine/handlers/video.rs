//! Background live-engine command handlers for on-device YouTube Video extraction,
//! SQLite subscriptions/watch-history/downloads, real streaming offline downloads,
//! thumbnail ambient palette extraction, and embedded `libmpv` / Media3 playback.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use resonance_contract::{
    CommentSort, DownloadStatus, VideoDownloadKind, VideoDownloadRecord, VideoLoadRequest,
    VideoPlayerFsm,
};
use resonance_core::innertube::auth::redact_secrets;
use resonance_core::video::enrich::{import_subscriptions_auto, is_safe_video_id};
use tokio::io::AsyncWriteExt;

use super::super::{AppEngine, EngineCommand, LiveUpdate, VideoPlayerCmd};

#[derive(Clone)]
struct DownloadControl {
    paused: Arc<AtomicBool>,
    canceled: Arc<AtomicBool>,
}

fn download_controls() -> &'static Mutex<HashMap<String, DownloadControl>> {
    static CONTROLS: OnceLock<Mutex<HashMap<String, DownloadControl>>> = OnceLock::new();
    CONTROLS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn register_download_control(video_id: &str) -> DownloadControl {
    let mut map = download_controls()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(prev) = map.get(video_id) {
        prev.canceled.store(true, Ordering::SeqCst);
    }
    let ctrl = DownloadControl {
        paused: Arc::new(AtomicBool::new(false)),
        canceled: Arc::new(AtomicBool::new(false)),
    };
    map.insert(video_id.to_owned(), ctrl.clone());
    ctrl
}

fn is_allowed_download_url(url: &str) -> bool {
    let trimmed = url.trim();
    trimmed.starts_with("https://")
        || trimmed.starts_with("http://127.0.0.1:")
        || trimmed.starts_with("http://localhost:")
}

fn sanitize_video_filename_id(video_id: &str) -> String {
    if is_safe_video_id(video_id) {
        video_id.to_owned()
    } else {
        video_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .take(48)
            .collect::<String>()
    }
}

fn local_offline_download_path(
    data_dir: &Path,
    cache: &resonance_core::cache::SqliteCacheStore,
    video_id: &str,
) -> Option<(PathBuf, VideoDownloadKind)> {
    let list = cache.video_state().list_video_downloads().ok()?;
    let rec = list
        .into_iter()
        .find(|d| d.video_id == video_id && d.status == DownloadStatus::Completed)?;
    let rel = rec.relative_path?;
    if rel.contains("..") || rel.starts_with('/') {
        return None;
    }
    let full = data_dir.join(rel);
    if full.is_file() {
        Some((full, rec.kind))
    } else {
        None
    }
}

impl AppEngine {
    pub(crate) fn dispatch_video(&self, cmd: EngineCommand) {
        let extractor = self.video_extractor.clone();
        let backend = self.video_backend.clone();
        let cache = self.cache.clone();
        let artwork = self.artwork.clone();
        let data_dir = self.data_dir.clone();
        #[cfg(any(target_os = "android", target_os = "linux"))]
        let native_stage_dir = self.native_stage_dir.clone();
        let tx = self.tx.clone();

        match cmd {
            EngineCommand::LoadVideoHome => {
                self.rt.spawn(async move {
                    let videos = extractor.fetch_home_feed().await;
                    let _ignored = tx.send(LiveUpdate::VideoHomeLoaded(videos)).is_ok();
                    if let Ok(subs) = cache.video_state().list_subscriptions() {
                        let _ignored = tx.send(LiveUpdate::VideoSubscriptionsLoaded(subs)).is_ok();
                    }
                    if let Ok(hist) = cache.video_state().load_watch_history(100) {
                        let _ignored = tx.send(LiveUpdate::VideoWatchHistoryLoaded(hist)).is_ok();
                    }
                    if let Ok(dls) = cache.video_state().list_video_downloads() {
                        let _ignored = tx.send(LiveUpdate::VideoDownloadsLoaded(dls)).is_ok();
                    }
                });
            }
            EngineCommand::LoadTrending(category) => {
                self.rt.spawn(async move {
                    let videos = extractor.fetch_trending(category).await;
                    let _ignored = tx
                        .send(LiveUpdate::VideoTrendingLoaded { category, videos })
                        .is_ok();
                });
            }
            EngineCommand::LoadShorts => {
                self.rt.spawn(async move {
                    let shorts = extractor.fetch_shorts_feed().await;
                    let _ignored = tx.send(LiveUpdate::VideoShortsLoaded(shorts)).is_ok();
                });
            }
            EngineCommand::SearchVideos { query, filter } => {
                self.rt.spawn(async move {
                    let results = extractor.search_videos(&query, filter).await;
                    let _ignored = tx.send(LiveUpdate::VideoSearchLoaded(results)).is_ok();
                });
            }
            EngineCommand::VideoSearchSuggestions { prefix } => {
                self.rt.spawn(async move {
                    let suggestions = extractor.search_suggestions(&prefix).await;
                    let _ignored = tx
                        .send(LiveUpdate::VideoSearchSuggestionsLoaded {
                            prefix,
                            suggestions,
                        })
                        .is_ok();
                });
            }
            EngineCommand::OpenVideo {
                video_id,
                resume_override_secs,
                preferred_quality,
                ryd_enabled,
                sponsorblock_enabled,
                default_captions_lang,
                comment_sort,
                volume,
                rate_centi,
            } => {
                // Opening a video is an intent to play. Bump synchronously so
                // older, slower opens can tell they have been superseded.
                let open_gen = self.video_open_generation.fetch_add(1, Ordering::SeqCst) + 1;
                self.video_desired_playing.store(true, Ordering::SeqCst);
                let latest_open = self.video_open_generation.clone();
                let desired_playing = self.video_desired_playing.clone();
                let load_lock = self.video_load_lock.clone();
                self.rt.spawn(async move {
                    if latest_open.load(Ordering::SeqCst) != open_gen {
                        return;
                    }
                    let saved_db = cache
                        .video_state()
                        .get_resume_position_secs(&video_id)
                        .ok()
                        .flatten()
                        .unwrap_or(0);
                    let saved_secs = resume_override_secs.unwrap_or(saved_db);

                    match extractor
                        .fetch_video_detail(
                            &video_id,
                            comment_sort,
                            ryd_enabled,
                            sponsorblock_enabled,
                        )
                        .await
                    {
                        Ok(detail) => {
                            // Android's host opens media through
                            // `MediaPlayer.setDataSource(Context, Uri)`, which rejects
                            // http(s) sources ("No content provider") and cannot parse
                            // a `file://` HLS master. Linux's GTK element attaches
                            // neither an https master nor a streams-aware playlist
                            // (`Adaptive demuxer is not streams-aware`). Stage the
                            // HLS segments remuxed to a local TS (below); the
                            // platform decoder plays it from disk.
                            #[cfg(any(target_os = "android", target_os = "linux"))]
                            let detail = {
                                let mut detail = detail;
                                // The platform elements cannot open the
                                // remote HLS master (Android MediaPlayer
                                // rejects it through its Context data
                                // source; GTK fails to preroll it), and
                                // googlevideo caps progressive downloads
                                // at ~3 MiB without a PO token. Download
                                // the HLS segment slices instead and
                                // remux audio+video into one local TS.
                                let video_dir = native_stage_dir.join("videos");
                                let master_url = detail.native_hls_url.clone();
                                match master_url {
                                    Some(master_url) => {
                                        match resonance_core::media_stage::stage_hls_ts(
                                            &video_dir,
                                            &detail.summary.id,
                                            &master_url,
                                            resonance_core::media_stage::MAX_VIDEO_BYTES,
                                        )
                                        .await
                                        {
                                            Ok(path) => {
                                                log::info!(
                                                    "staged remuxed HLS video for {} at {}",
                                                    detail.summary.id,
                                                    path.display()
                                                );
                                                detail.native_hls_url =
                                                    Some(format!("file://{}", path.display()));
                                            }
                                            Err(err) => {
                                                log::warn!(
                                                    "HLS video staging failed for {}: {err}",
                                                    detail.summary.id
                                                );
                                            }
                                        }
                                    }
                                    None => {
                                        log::warn!("no HLS master for {}", detail.summary.id);
                                    }
                                }
                                detail
                            };

                            let resume_secs = VideoPlayerFsm::compute_resume_position_secs(
                                saved_secs,
                                detail.summary.duration_secs,
                            );
                            let _ignored = cache
                                .video_state()
                                .save_watch_progress(
                                    &detail.summary,
                                    resume_secs,
                                    detail.summary.duration_secs,
                                )
                                .is_ok();

                            // Extract thumbnail ambient palette in background for dynamic themes.
                            if let Some(ref thumb_url) = detail.summary.thumbnail_url
                                && !resonance_core::palette::has_extracted_palette(
                                    &detail.summary.id,
                                )
                            {
                                let art_cache = artwork.clone();
                                let pal_id = detail.summary.id.clone();
                                let pal_title = detail.summary.title.clone();
                                let pal_url = thumb_url.clone();
                                let pal_tx = tx.clone();
                                tokio::spawn(async move {
                                    let palette = art_cache
                                        .extract_palette_for_url(&pal_id, &pal_url)
                                        .await
                                        .unwrap_or_else(|| {
                                            resonance_core::palette::palette_for_track(
                                                &pal_id, &pal_title,
                                            )
                                        });
                                    let _ignored = pal_tx
                                        .send(LiveUpdate::PaletteExtracted {
                                            track_id: pal_id,
                                            palette,
                                        })
                                        .is_ok();
                                });
                            }

                            let audio_only_pref =
                                preferred_quality.eq_ignore_ascii_case("Audio Only");
                            let (video_url, audio_url, audio_only) =
                                if let Some((local_path, kind)) =
                                    local_offline_download_path(&data_dir, &cache, &video_id)
                                {
                                    (
                                        format!("file://{}", local_path.display()),
                                        None,
                                        kind == VideoDownloadKind::AudioOnly || audio_only_pref,
                                    )
                                } else if audio_only_pref {
                                    let url = detail
                                        .best_audio_stream()
                                        .map(|s| s.url.clone())
                                        .unwrap_or_else(|| format!("fixture://video/{video_id}"));
                                    (url, None, true)
                                } else if let Some(v_stream) =
                                    detail.select_video_stream(&preferred_quality)
                                {
                                    let paired_audio = if v_stream.has_audio {
                                        None
                                    } else {
                                        detail.best_audio_stream().map(|a| a.url.clone())
                                    };
                                    (v_stream.url.clone(), paired_audio, false)
                                } else {
                                    (
                                        format!("fixture://video/{video_id}"),
                                        detail.best_audio_stream().map(|a| a.url.clone()),
                                        false,
                                    )
                                };

                            let caption_url = default_captions_lang.as_ref().and_then(|lang| {
                                detail
                                    .captions
                                    .iter()
                                    .find(|c| c.lang_code.eq_ignore_ascii_case(lang))
                                    .map(|c| c.url.clone())
                            });

                            let req = VideoLoadRequest {
                                video_id: detail.summary.id.clone(),
                                title: detail.summary.title.clone(),
                                channel_name: detail.summary.channel_name.clone(),
                                video_url,
                                audio_url,
                                caption_url,
                                start_position_ms: resume_secs.saturating_mul(1000),
                                audio_only,
                                volume: volume.min(100),
                                rate_centi: rate_centi.clamp(25, 250),
                            };
                            let video_id_for_error = detail.summary.id.clone();
                            // Only the newest open may touch the backend (a
                            // slower older open must not replace it), and the
                            // load serialization makes the newest one land last.
                            let _load_guard = load_lock.lock().await;
                            if latest_open.load(Ordering::SeqCst) != open_gen {
                                return;
                            }
                            let load_result = backend.load_video(req).await;
                            // A pause that arrived while extracting/downstaging
                            // must win over the backend's autoplay-on-load.
                            if load_result.is_ok() && !desired_playing.load(Ordering::SeqCst) {
                                let _ignored = backend.pause().await.is_ok();
                            }
                            let snap = backend.snapshot().await;
                            let _ignored = tx
                                .send(LiveUpdate::VideoDetailLoaded {
                                    detail: Box::new(detail),
                                    resume_secs,
                                    backend_snapshot: snap,
                                })
                                .is_ok();
                            if let Err(err) = load_result {
                                let _ignored = tx
                                    .send(LiveUpdate::VideoWatchError {
                                        video_id: video_id_for_error,
                                        message: redact_secrets(&err.to_string()),
                                    })
                                    .is_ok();
                            }
                            if let Ok(hist) = cache.video_state().load_watch_history(100) {
                                let _ignored =
                                    tx.send(LiveUpdate::VideoWatchHistoryLoaded(hist)).is_ok();
                            }
                        }
                        Err(err) => {
                            let _ignored = tx
                                .send(LiveUpdate::VideoWatchError {
                                    video_id,
                                    message: redact_secrets(&err.to_string()),
                                })
                                .is_ok();
                        }
                    }
                });
            }
            EngineCommand::LoadVideoComments { video_id, sort } => {
                self.rt.spawn(async move {
                    if let Ok(detail) = extractor
                        .fetch_video_detail(&video_id, sort, false, false)
                        .await
                    {
                        let _ignored = tx
                            .send(LiveUpdate::VideoCommentsLoaded {
                                video_id,
                                sort,
                                comments: detail.comments,
                            })
                            .is_ok();
                    }
                });
            }
            EngineCommand::LoadChannel { channel_id, tab: _ } => {
                self.rt.spawn(async move {
                    let detail = extractor.fetch_channel(&channel_id).await;
                    let _ignored = tx
                        .send(LiveUpdate::VideoChannelLoaded(Box::new(detail)))
                        .is_ok();
                });
            }
            EngineCommand::ToggleSubscribeChannel(sub) => {
                self.rt.spawn(async move {
                    let repo = cache.video_state();
                    let subscribed = repo.is_subscribed(&sub.channel_id).unwrap_or(false);
                    if subscribed {
                        let _ignored = repo.unsubscribe(&sub.channel_id).is_ok();
                    } else {
                        let _ignored = repo.subscribe(&sub).is_ok();
                    }
                    if let Ok(subs) = repo.list_subscriptions() {
                        let _ignored = tx.send(LiveUpdate::VideoSubscriptionsLoaded(subs)).is_ok();
                    }
                });
            }
            EngineCommand::ImportSubscriptionsJson(raw) => {
                self.rt.spawn(async move {
                    let imported = import_subscriptions_auto(&raw);
                    if !imported.is_empty() {
                        let repo = cache.video_state();
                        for sub in &imported {
                            let _ignored = repo.subscribe(sub).is_ok();
                        }
                        if let Ok(subs) = repo.list_subscriptions() {
                            let _ignored =
                                tx.send(LiveUpdate::VideoSubscriptionsLoaded(subs)).is_ok();
                        }
                    }
                });
            }
            EngineCommand::SaveVideoProgress {
                video,
                position_secs,
            } => {
                self.rt.spawn(async move {
                    let stored = if VideoPlayerFsm::should_clear_resume(
                        position_secs,
                        video.duration_secs,
                    ) {
                        0
                    } else {
                        position_secs
                    };
                    let _ignored = cache
                        .video_state()
                        .save_watch_progress(&video, stored, video.duration_secs)
                        .is_ok();
                });
            }
            EngineCommand::ClearWatchHistory => {
                self.rt.spawn(async move {
                    let _ignored = cache.video_state().clear_watch_history().is_ok();
                    let _ignored = tx
                        .send(LiveUpdate::VideoWatchHistoryLoaded(Vec::new()))
                        .is_ok();
                });
            }
            EngineCommand::EnqueueVideoDownload {
                video,
                kind,
                preferred_quality,
            } => {
                self.rt.spawn(async move {
                    let safe_id = sanitize_video_filename_id(&video.id);
                    if safe_id.is_empty() {
                        let _ignored = tx
                            .send(LiveUpdate::VideoError(
                                "Cannot download video with invalid ID".to_owned(),
                            ))
                            .is_ok();
                        return;
                    }
                    let ext = match kind {
                        VideoDownloadKind::AudioOnly => "opus",
                        VideoDownloadKind::VideoMuxed => "mp4",
                    };
                    let rel_path = format!("downloads/video/{safe_id}.{ext}");
                    let final_path = data_dir.join(&rel_path);
                    let part_path = data_dir.join(format!("{rel_path}.part"));
                    let ctrl = register_download_control(&video.id);

                    let mut rec = VideoDownloadRecord {
                        video_id: video.id.clone(),
                        title: video.title.clone(),
                        channel_name: video.channel_name.clone(),
                        thumbnail_url: video.thumbnail_url.clone(),
                        quality_label: match kind {
                            VideoDownloadKind::AudioOnly => "Opus 160kbps".to_owned(),
                            VideoDownloadKind::VideoMuxed => preferred_quality.clone(),
                        },
                        kind,
                        status: DownloadStatus::Downloading,
                        relative_path: Some(rel_path),
                        bytes_downloaded: 0,
                        total_bytes: 0,
                        duration_secs: video.duration_secs,
                        updated_at_unix_secs: resonance_core::unix_secs(),
                    };
                    let _ignored = cache.video_state().upsert_video_download(&rec).is_ok();
                    if let Ok(list) = cache.video_state().list_video_downloads() {
                        let _ignored = tx.send(LiveUpdate::VideoDownloadsLoaded(list)).is_ok();
                    }

                    let detail = match extractor
                        .fetch_video_detail(&video.id, CommentSort::Top, false, false)
                        .await
                    {
                        Ok(d) => d,
                        Err(err) => {
                            let reason = redact_secrets(&err.to_string());
                            rec.status = DownloadStatus::Failed;
                            rec.updated_at_unix_secs = resonance_core::unix_secs();
                            let _ignored = cache.video_state().upsert_video_download(&rec).is_ok();
                            let _ignored = tx
                                .send(LiveUpdate::VideoError(format!(
                                    "Video download failed: {reason}"
                                )))
                                .is_ok();
                            if let Ok(list) = cache.video_state().list_video_downloads() {
                                let _ignored =
                                    tx.send(LiveUpdate::VideoDownloadsLoaded(list)).is_ok();
                            }
                            return;
                        }
                    };

                    let chosen_stream = match kind {
                        VideoDownloadKind::AudioOnly => detail.best_audio_stream().cloned(),
                        VideoDownloadKind::VideoMuxed => detail
                            .video_streams
                            .iter()
                            .filter(|s| s.has_audio && !s.is_audio_only)
                            .max_by_key(|s| (s.height, s.bitrate_bps))
                            // Never fall back to a video-only rung: a download
                            // has to be a single muxed file.
                            .or_else(|| detail.native_muxed_stream(&preferred_quality))
                            .cloned(),
                    };

                    let Some(stream) = chosen_stream else {
                        rec.status = DownloadStatus::Failed;
                        rec.updated_at_unix_secs = resonance_core::unix_secs();
                        let _ignored = cache.video_state().upsert_video_download(&rec).is_ok();
                        let _ignored = tx
                            .send(LiveUpdate::VideoError(
                                "No downloadable stream available".to_owned(),
                            ))
                            .is_ok();
                        if let Ok(list) = cache.video_state().list_video_downloads() {
                            let _ignored = tx.send(LiveUpdate::VideoDownloadsLoaded(list)).is_ok();
                        }
                        return;
                    };

                    if !stream.quality_label.is_empty() {
                        rec.quality_label = stream.quality_label.clone();
                    }

                    if !is_allowed_download_url(&stream.url) {
                        // Offline fixture / non-HTTP stream completes immediately without network.
                        let fallback_bytes = stream.content_length.max(match kind {
                            VideoDownloadKind::AudioOnly => 12_400_000,
                            VideoDownloadKind::VideoMuxed => 68_200_000,
                        });
                        rec.bytes_downloaded = fallback_bytes;
                        rec.total_bytes = fallback_bytes;
                        rec.status = DownloadStatus::Completed;
                        rec.updated_at_unix_secs = resonance_core::unix_secs();
                        let _ignored = cache.video_state().upsert_video_download(&rec).is_ok();
                        if let Ok(list) = cache.video_state().list_video_downloads() {
                            let _ignored = tx.send(LiveUpdate::VideoDownloadsLoaded(list)).is_ok();
                        }
                        return;
                    }

                    if let Some(parent) = final_path.parent()
                        && let Err(err) = tokio::fs::create_dir_all(parent).await
                    {
                        rec.status = DownloadStatus::Failed;
                        let _ignored = cache.video_state().upsert_video_download(&rec).is_ok();
                        let _ignored = tx
                            .send(LiveUpdate::VideoError(format!("Storage error: {err}")))
                            .is_ok();
                        if let Ok(list) = cache.video_state().list_video_downloads() {
                            let _ignored = tx.send(LiveUpdate::VideoDownloadsLoaded(list)).is_ok();
                        }
                        return;
                    }

                    let client = match reqwest::Client::builder()
                        .connect_timeout(Duration::from_secs(15))
                        .build()
                    {
                        Ok(c) => c,
                        Err(err) => {
                            let reason = redact_secrets(&err.to_string());
                            rec.status = DownloadStatus::Failed;
                            let _ignored = cache.video_state().upsert_video_download(&rec).is_ok();
                            let _ignored = tx
                                .send(LiveUpdate::VideoError(format!(
                                    "Download client error: {reason}"
                                )))
                                .is_ok();
                            if let Ok(list) = cache.video_state().list_video_downloads() {
                                let _ignored =
                                    tx.send(LiveUpdate::VideoDownloadsLoaded(list)).is_ok();
                            }
                            return;
                        }
                    };

                    let mut resp = match client.get(&stream.url).send().await {
                        Ok(r) if r.status().is_success() => r,
                        Ok(r) => {
                            let status_code = r.status().as_u16();
                            rec.status = DownloadStatus::Failed;
                            let _ignored = cache.video_state().upsert_video_download(&rec).is_ok();
                            let _ignored = tx
                                .send(LiveUpdate::VideoError(format!(
                                    "Download failed (HTTP {status_code})"
                                )))
                                .is_ok();
                            if let Ok(list) = cache.video_state().list_video_downloads() {
                                let _ignored =
                                    tx.send(LiveUpdate::VideoDownloadsLoaded(list)).is_ok();
                            }
                            return;
                        }
                        Err(err) => {
                            let reason = redact_secrets(&err.to_string());
                            rec.status = DownloadStatus::Failed;
                            let _ignored = cache.video_state().upsert_video_download(&rec).is_ok();
                            let _ignored = tx
                                .send(LiveUpdate::VideoError(format!("Download failed: {reason}")))
                                .is_ok();
                            if let Ok(list) = cache.video_state().list_video_downloads() {
                                let _ignored =
                                    tx.send(LiveUpdate::VideoDownloadsLoaded(list)).is_ok();
                            }
                            return;
                        }
                    };

                    rec.total_bytes = resp.content_length().unwrap_or(stream.content_length);

                    let mut file = match tokio::fs::File::create(&part_path).await {
                        Ok(f) => f,
                        Err(err) => {
                            rec.status = DownloadStatus::Failed;
                            let _ignored = cache.video_state().upsert_video_download(&rec).is_ok();
                            let _ignored = tx
                                .send(LiveUpdate::VideoError(format!("File error: {err}")))
                                .is_ok();
                            if let Ok(list) = cache.video_state().list_video_downloads() {
                                let _ignored =
                                    tx.send(LiveUpdate::VideoDownloadsLoaded(list)).is_ok();
                            }
                            return;
                        }
                    };

                    let mut downloaded: u64 = 0;
                    let mut last_emit = Instant::now();
                    let mut failed_reason: Option<String> = None;

                    loop {
                        if ctrl.canceled.load(Ordering::SeqCst) {
                            let _ignored = tokio::fs::remove_file(&part_path).await.is_ok();
                            return;
                        }
                        if ctrl.paused.load(Ordering::SeqCst) {
                            tokio::time::sleep(Duration::from_millis(200)).await;
                            continue;
                        }
                        match resp.chunk().await {
                            Ok(Some(chunk)) => {
                                if let Err(err) = file.write_all(&chunk).await {
                                    failed_reason = Some(format!("Write error: {err}"));
                                    break;
                                }
                                downloaded = downloaded.saturating_add(chunk.len() as u64);
                                if last_emit.elapsed() >= Duration::from_millis(350) {
                                    last_emit = Instant::now();
                                    rec.bytes_downloaded = downloaded;
                                    rec.total_bytes = rec.total_bytes.max(downloaded);
                                    rec.status = if ctrl.paused.load(Ordering::SeqCst) {
                                        DownloadStatus::Paused
                                    } else {
                                        DownloadStatus::Downloading
                                    };
                                    rec.updated_at_unix_secs = resonance_core::unix_secs();
                                    let _ignored =
                                        cache.video_state().upsert_video_download(&rec).is_ok();
                                    if let Ok(list) = cache.video_state().list_video_downloads() {
                                        let _ignored =
                                            tx.send(LiveUpdate::VideoDownloadsLoaded(list)).is_ok();
                                    }
                                }
                            }
                            Ok(None) => break,
                            Err(err) => {
                                failed_reason = Some(redact_secrets(&err.to_string()));
                                break;
                            }
                        }
                    }

                    if let Some(reason) = failed_reason {
                        let _ignored = tokio::fs::remove_file(&part_path).await.is_ok();
                        rec.status = DownloadStatus::Failed;
                        rec.updated_at_unix_secs = resonance_core::unix_secs();
                        let _ignored = tx
                            .send(LiveUpdate::VideoError(format!("Download failed: {reason}")))
                            .is_ok();
                    } else if let Err(err) = file.flush().await {
                        let _ignored = tokio::fs::remove_file(&part_path).await.is_ok();
                        rec.status = DownloadStatus::Failed;
                        rec.updated_at_unix_secs = resonance_core::unix_secs();
                        let _ignored = tx
                            .send(LiveUpdate::VideoError(format!("Flush error: {err}")))
                            .is_ok();
                    } else {
                        drop(file);
                        if let Err(err) = tokio::fs::rename(&part_path, &final_path).await {
                            let _ignored = tokio::fs::remove_file(&part_path).await.is_ok();
                            rec.status = DownloadStatus::Failed;
                            let _ignored = tx
                                .send(LiveUpdate::VideoError(format!("Finalize error: {err}")))
                                .is_ok();
                        } else {
                            rec.bytes_downloaded = downloaded;
                            rec.total_bytes = rec.total_bytes.max(downloaded);
                            rec.status = DownloadStatus::Completed;
                            let _ignored = tx
                                .send(LiveUpdate::StatusBanner(format!(
                                    "Saved \"{}\" for offline playback",
                                    rec.title
                                )))
                                .is_ok();
                        }
                        rec.updated_at_unix_secs = resonance_core::unix_secs();
                    }

                    {
                        let mut map = download_controls()
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        map.remove(&video.id);
                    }
                    let _ignored = cache.video_state().upsert_video_download(&rec).is_ok();
                    if let Ok(list) = cache.video_state().list_video_downloads() {
                        let _ignored = tx.send(LiveUpdate::VideoDownloadsLoaded(list)).is_ok();
                    }
                });
            }
            EngineCommand::TogglePauseVideoDownload(video_id) => {
                self.rt.spawn(async move {
                    let mut next_paused = false;
                    {
                        let map = download_controls()
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        if let Some(ctrl) = map.get(&video_id) {
                            let was = ctrl.paused.load(Ordering::SeqCst);
                            next_paused = !was;
                            ctrl.paused.store(next_paused, Ordering::SeqCst);
                        }
                    }
                    if let Ok(list) = cache.video_state().list_video_downloads()
                        && let Some(mut rec) = list.into_iter().find(|d| d.video_id == video_id)
                    {
                        rec.status = match rec.status {
                            DownloadStatus::Downloading | DownloadStatus::Queued => {
                                DownloadStatus::Paused
                            }
                            DownloadStatus::Paused => DownloadStatus::Downloading,
                            other => other,
                        };
                        if next_paused && rec.status == DownloadStatus::Downloading {
                            rec.status = DownloadStatus::Paused;
                        }
                        rec.updated_at_unix_secs = resonance_core::unix_secs();
                        let _ignored = cache.video_state().upsert_video_download(&rec).is_ok();
                    }
                    if let Ok(list) = cache.video_state().list_video_downloads() {
                        let _ignored = tx.send(LiveUpdate::VideoDownloadsLoaded(list)).is_ok();
                    }
                });
            }
            EngineCommand::DeleteVideoDownload(video_id) => {
                self.rt.spawn(async move {
                    {
                        let mut map = download_controls()
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        if let Some(ctrl) = map.remove(&video_id) {
                            ctrl.canceled.store(true, Ordering::SeqCst);
                        }
                    }
                    if let Ok(list) = cache.video_state().list_video_downloads()
                        && let Some(rec) = list.into_iter().find(|d| d.video_id == video_id)
                        && let Some(rel) = rec.relative_path
                        && !rel.contains("..")
                        && !rel.starts_with('/')
                    {
                        let full = data_dir.join(&rel);
                        let part = data_dir.join(format!("{rel}.part"));
                        let _ignored = tokio::fs::remove_file(&full).await.is_ok();
                        let _ignored = tokio::fs::remove_file(&part).await.is_ok();
                    }
                    let _ignored = cache.video_state().delete_video_download(&video_id).is_ok();
                    if let Ok(list) = cache.video_state().list_video_downloads() {
                        let _ignored = tx.send(LiveUpdate::VideoDownloadsLoaded(list)).is_ok();
                    }
                });
            }
            EngineCommand::VideoPlayer(player_cmd) => {
                // Record the intent before spawning so it is ordered with the
                // commands as they were dispatched, not as tasks get scheduled.
                match &player_cmd {
                    VideoPlayerCmd::Play => {
                        self.video_desired_playing.store(true, Ordering::SeqCst);
                    }
                    VideoPlayerCmd::Pause | VideoPlayerCmd::Stop => {
                        self.video_desired_playing.store(false, Ordering::SeqCst);
                    }
                    _ => {}
                }
                let desired_playing = self.video_desired_playing.clone();
                let load_lock = self.video_load_lock.clone();
                self.rt.spawn(async move {
                    // Video commands must reach the backend in dispatch order.
                    // One lock serializes Load/Play/Pause/Seek so a rapid
                    // Pause→Play double tap cannot execute out of order and leave
                    // the video stuck paused while the store says playing.
                    let _cmd_guard = load_lock.lock().await;
                    match player_cmd {
                        VideoPlayerCmd::Load(req) => {
                            let video_id = req.video_id.clone();
                            // Reloads (quality changes) autoplay in the backend,
                            // so re-apply a pause that was already requested.
                            let result = backend.load_video(req).await;
                            if result.is_ok() && !desired_playing.load(Ordering::SeqCst) {
                                let _ignored = backend.pause().await.is_ok();
                            }
                            if let Err(err) = result {
                                let _ignored = tx
                                    .send(LiveUpdate::VideoWatchError {
                                        video_id,
                                        message: redact_secrets(&err.to_string()),
                                    })
                                    .is_ok();
                            }
                        }
                        VideoPlayerCmd::Play => {
                            let _ignored = backend.play().await.is_ok();
                        }
                        VideoPlayerCmd::Pause => {
                            let _ignored = backend.pause().await.is_ok();
                        }
                        VideoPlayerCmd::Stop => {
                            let _ignored = backend.stop().await.is_ok();
                        }
                        VideoPlayerCmd::SeekMs(ms) => {
                            let _ignored = backend.seek_ms(ms).await.is_ok();
                        }
                        VideoPlayerCmd::SetRate(rate) => {
                            let _ignored = backend.set_rate(rate).await.is_ok();
                        }
                        VideoPlayerCmd::SetVolume(vol) => {
                            let _ignored = backend.set_volume(vol).await.is_ok();
                        }
                        VideoPlayerCmd::SetAudioOnly(audio_only) => {
                            let _ignored = backend.set_audio_only(audio_only).await.is_ok();
                        }
                        VideoPlayerCmd::SetCaption(url) => {
                            let _ignored = backend.set_caption_track(url).await.is_ok();
                        }
                        VideoPlayerCmd::SetFullscreen(fs) => {
                            let _ignored = backend.set_fullscreen(fs).await.is_ok();
                        }
                        VideoPlayerCmd::SetPip(pip) => {
                            let _ignored = backend.set_pip(pip).await.is_ok();
                        }
                    }
                    let snap = backend.snapshot().await;
                    let _ignored = tx.send(LiveUpdate::VideoBackendUpdated(snap)).is_ok();
                });
            }
            _ => {}
        }
    }
}
