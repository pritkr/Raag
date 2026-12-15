//! Adversarial network / offline QA for the loopback proxy, chunk cache, prefetch,
//! and the offline vault.
//!
//! Every test runs in-process against the real proxy/controller with loopback-only
//! upstream servers, so the suite is fully offline and deterministic.
//!
//! Grouped by area:
//! - RFC 7233 range handling (suffix ranges, absurd ends)
//! - Upstream response integrity (non-2xx, truncated/empty bodies, reset)
//! - Chunk-cache integrity & poisoning (short chunks, wrong offsets, eviction)
//! - Single-flight coalescing and generation fencing
//! - Prefetch/promotion expiry boundaries and warm failures
//! - Offline vault hit/miss/corrupt/missing + chunk-cache fallback
//! - Local media route safety

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use
)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::header::{ACCEPT_RANGES, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, RANGE};
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use resonance_contract::{
    ArtistRef, AudioBackend, AudioCodec, CoreError, CoreResult, DownloadRecord, DownloadStatus,
    EventBus, HomeSection, LyricsDocument, LyricsProvider, MediaCommand, MusicProvider,
    NowPlayingMetadata, OfflineStore, PlayerState, Playlist, ProviderError, SearchResults,
    SponsorBlockProvider, SponsorSegment, StreamInfo, Track,
};
use resonance_core::cache::{CHUNK_SIZE, ChunkCache, SqliteCacheStore};
use resonance_core::playback::PlaybackController;
use resonance_core::proxy::LoopbackProxy;
use resonance_core::unix_secs;
use sha2::{Digest, Sha256};
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

// ---------------------------------------------------------------------------
// Shared fixtures
// ---------------------------------------------------------------------------

fn synthetic_payload() -> Arc<Vec<u8>> {
    let len = (CHUNK_SIZE as usize) * 3 + 5_000;
    Arc::new((0..len).map(|i| ((i * 37 + 11) % 251) as u8).collect())
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn mk_track(id: &str, duration_ms: u64) -> Track {
    Track {
        id: id.to_owned(),
        title: format!("Track {id}"),
        artists: vec![ArtistRef {
            id: None,
            name: "Adversarial Artist".to_owned(),
        }],
        album: None,
        duration_ms,
        artwork_url: None,
        is_explicit: false,
        is_liked: false,
        is_video: false,
    }
}

async fn wait_until(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !condition() {
        assert!(Instant::now() < deadline, "condition not met within 3s");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

fn test_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
}

fn new_chunk_cache(dir: &Path, max_bytes: u64) -> (Arc<SqliteCacheStore>, Arc<ChunkCache>) {
    let cache = Arc::new(SqliteCacheStore::open(&dir.join("adv.db")).unwrap());
    let chunks = Arc::new(ChunkCache::new(&dir.join("chunks"), cache.clone(), max_bytes).unwrap());
    (cache, chunks)
}

// ---------------------------------------------------------------------------
// Configurable loopback upstream
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Behavior {
    /// Correct HTTP 206 byte-range server.
    RangeOk,
    /// Ignores `Range` entirely and always answers `200 OK` with the whole body.
    IgnoreRange,
    /// Answers 206 but returns only the first 1000 bytes of the requested range.
    TruncateBody,
    /// Answers `200 OK` with an empty body.
    EmptyBody,
    /// Fixed error status.
    Status(u16),
    /// First `n` requests answer 403, later requests behave like `RangeOk`.
    ForbiddenThenOk(u32),
    /// Always 403 (expired googlevideo URL).
    ForbiddenAlways,
    /// Slower `RangeOk` used to stage a mid-flight track skip.
    Slow(u64),
}

struct Upstream {
    addr: std::net::SocketAddr,
    behaviors: Arc<Mutex<HashMap<String, Behavior>>>,
    hits: Arc<Mutex<HashMap<String, usize>>>,
    shutdown: Option<oneshot::Sender<()>>,
}

impl Upstream {
    async fn start(payload: Arc<Vec<u8>>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, mut rx) = oneshot::channel();
        let behaviors: Arc<Mutex<HashMap<String, Behavior>>> = Arc::new(Mutex::new(HashMap::new()));
        let hits: Arc<Mutex<HashMap<String, usize>>> = Arc::new(Mutex::new(HashMap::new()));

        let srv_behaviors = behaviors.clone();
        let srv_hits = hits.clone();
        let srv_payload = payload.clone();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    accepted = listener.accept() => {
                        let Ok((stream, _)) = accepted else { continue };
                        let io = TokioIo::new(stream);
                        let behaviors = srv_behaviors.clone();
                        let hits = srv_hits.clone();
                        let payload = srv_payload.clone();
                        tokio::spawn(async move {
                            let svc = service_fn(move |req: Request<Incoming>| {
                                let behaviors = behaviors.clone();
                                let hits = hits.clone();
                                let payload = payload.clone();
                                async move {
                                    let video_id = req.uri().path().trim_start_matches('/').to_owned();
                                    let behavior = behaviors
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .get(&video_id)
                                        .copied()
                                        .unwrap_or(Behavior::RangeOk);
                                    let hit = {
                                        let mut map =
                                            hits.lock().unwrap_or_else(|e| e.into_inner());
                                        let slot = map.entry(video_id).or_insert(0);
                                        *slot += 1;
                                        *slot
                                    };
                                    if let Behavior::Slow(ms) = behavior {
                                        tokio::time::sleep(Duration::from_millis(ms)).await;
                                    }
                                    Ok::<_, hyper::Error>(respond(behavior, hit, &req, &payload))
                                }
                            });
                            if let Err(err) = hyper::server::conn::http1::Builder::new()
                                .serve_connection(io, svc)
                                .await
                            {
                                eprintln!("adversarial upstream connection ended: {err}");
                            }
                        });
                    }
                }
            }
        });

        Self {
            addr,
            behaviors,
            hits,
            shutdown: Some(tx),
        }
    }

    fn base(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn set(&self, video_id: &str, behavior: Behavior) {
        self.behaviors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(video_id.to_owned(), behavior);
    }

    fn hits(&self, video_id: &str) -> usize {
        self.hits
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(video_id)
            .copied()
            .unwrap_or(0)
    }

    fn kill(&mut self) {
        if let Some(tx) = self.shutdown.take()
            && tx.send(()).is_err()
        {
            // Server already stopped.
        }
    }
}

impl Drop for Upstream {
    fn drop(&mut self) {
        self.kill();
    }
}

fn request_range(req: &Request<Incoming>, total: u64) -> Option<(u64, u64)> {
    let header = req.headers().get(RANGE)?.to_str().ok()?;
    let spec = header.strip_prefix("bytes=")?;
    let (start_raw, end_raw) = spec.split_once('-')?;
    let start_raw = start_raw.trim();
    let end_raw = end_raw.trim();
    if total == 0 {
        return None;
    }
    if start_raw.is_empty() {
        let suffix: u64 = end_raw.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        return Some((total.saturating_sub(suffix), total - 1));
    }
    let start: u64 = start_raw.parse().ok()?;
    let end = if end_raw.is_empty() {
        total - 1
    } else {
        end_raw.parse::<u64>().ok()?.min(total - 1)
    };
    if start >= total || start > end {
        return None;
    }
    Some((start, end))
}

fn audio_ok(payload: &[u8], range: Option<(u64, u64)>) -> Response<Full<Bytes>> {
    let total = payload.len() as u64;
    match range {
        Some((start, end)) => {
            let slice = payload[start as usize..=end as usize].to_vec();
            Response::builder()
                .status(StatusCode::PARTIAL_CONTENT)
                .header(CONTENT_TYPE, "audio/webm")
                .header(ACCEPT_RANGES, "bytes")
                .header(CONTENT_LENGTH, slice.len())
                .header(CONTENT_RANGE, format!("bytes {start}-{end}/{total}"))
                .body(Full::new(Bytes::from(slice)))
                .unwrap()
        }
        None => Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "audio/webm")
            .header(ACCEPT_RANGES, "bytes")
            .header(CONTENT_LENGTH, total)
            .body(Full::new(Bytes::copy_from_slice(payload)))
            .unwrap(),
    }
}

fn respond(
    behavior: Behavior,
    hit: usize,
    req: &Request<Incoming>,
    payload: &[u8],
) -> Response<Full<Bytes>> {
    let total = payload.len() as u64;
    match behavior {
        Behavior::RangeOk | Behavior::Slow(_) => audio_ok(payload, request_range(req, total)),
        Behavior::IgnoreRange => audio_ok(payload, None),
        Behavior::TruncateBody => {
            let (start, end) = request_range(req, total).unwrap_or((0, total - 1));
            let wanted = (end - start + 1) as usize;
            let send = wanted.min(1_000);
            let body = payload[start as usize..start as usize + send].to_vec();
            let actual_end = start + send as u64 - 1;
            Response::builder()
                .status(StatusCode::PARTIAL_CONTENT)
                .header(CONTENT_TYPE, "audio/webm")
                .header(CONTENT_LENGTH, body.len())
                .header(CONTENT_RANGE, format!("bytes {start}-{actual_end}/{total}"))
                .body(Full::new(Bytes::from(body)))
                .unwrap()
        }
        Behavior::EmptyBody => Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, "audio/webm")
            .header(CONTENT_LENGTH, 0_u64)
            .body(Full::new(Bytes::new()))
            .unwrap(),
        Behavior::Status(code) => Response::builder()
            .status(StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR))
            .header(CONTENT_LENGTH, 12_u64)
            .body(Full::new(Bytes::from_static(b"upstream bad")))
            .unwrap(),
        Behavior::ForbiddenThenOk(limit) => {
            if hit as u32 <= limit {
                Response::builder()
                    .status(StatusCode::FORBIDDEN)
                    .body(Full::new(Bytes::from_static(b"expired")))
                    .unwrap()
            } else {
                audio_ok(payload, request_range(req, total))
            }
        }
        Behavior::ForbiddenAlways => Response::builder()
            .status(StatusCode::FORBIDDEN)
            .body(Full::new(Bytes::from_static(b"expired")))
            .unwrap(),
    }
}

// ---------------------------------------------------------------------------
// Test provider / audio backend
// ---------------------------------------------------------------------------

struct TestProvider {
    base: String,
    content_length: AtomicU64,
    expires_at: AtomicU64,
    resolve_calls: AtomicUsize,
    invalidations: AtomicUsize,
    fail_with: Mutex<Option<ProviderError>>,
}

impl TestProvider {
    fn new(base: String, content_length: u64) -> Arc<Self> {
        Arc::new(Self {
            base,
            content_length: AtomicU64::new(content_length),
            expires_at: AtomicU64::new(u64::MAX),
            resolve_calls: AtomicUsize::new(0),
            invalidations: AtomicUsize::new(0),
            fail_with: Mutex::new(None),
        })
    }

    fn set_expiry(&self, at: u64) {
        self.expires_at.store(at, Ordering::SeqCst);
    }

    fn fail_with(&self, err: ProviderError) {
        *self.fail_with.lock().unwrap_or_else(|e| e.into_inner()) = Some(err);
    }

    fn stream_info(&self, video_id: &str) -> StreamInfo {
        StreamInfo {
            video_id: video_id.to_owned(),
            url: format!("{}/{video_id}", self.base),
            mime_type: "audio/webm".into(),
            itag: 251,
            codec: AudioCodec::Opus,
            bitrate_kbps: 160,
            content_length: self.content_length.load(Ordering::SeqCst),
            duration_ms: 180_000,
            loudness_db: None,
            expires_at_unix_secs: self.expires_at.load(Ordering::SeqCst),
            resolved_by_client: "ADVERSARIAL_STUB".into(),
        }
    }
}

#[async_trait]
impl MusicProvider for TestProvider {
    async fn search(&self, query: &str) -> CoreResult<SearchResults> {
        Ok(SearchResults {
            query: query.to_owned(),
            tracks: Vec::new(),
            albums: Vec::new(),
            continuation: None,
        })
    }

    async fn home(&self) -> CoreResult<Vec<HomeSection>> {
        Ok(Vec::new())
    }

    async fn liked_songs(&self) -> CoreResult<Vec<Track>> {
        Ok(Vec::new())
    }

    async fn browse_collection(&self, browse_id: &str) -> CoreResult<Playlist> {
        Ok(Playlist {
            id: browse_id.to_owned(),
            title: "Adversarial".into(),
            subtitle: None,
            artwork_url: None,
            tracks: Vec::new(),
        })
    }

    async fn autoplay_next(&self, _video_id: &str) -> CoreResult<Vec<Track>> {
        Ok(Vec::new())
    }

    async fn resolve_stream(&self, video_id: &str) -> CoreResult<StreamInfo> {
        self.resolve_calls.fetch_add(1, Ordering::SeqCst);
        if let Some(err) = self
            .fail_with
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            return Err(CoreError::Provider(err));
        }
        Ok(self.stream_info(video_id))
    }

    fn invalidate_stream_cache(&self, _video_id: &str) {
        self.invalidations.fetch_add(1, Ordering::SeqCst);
    }

    async fn ytm_lyrics(&self, _video_id: &str) -> CoreResult<Option<LyricsDocument>> {
        Ok(None)
    }
}

struct NullLyrics;

#[async_trait]
impl LyricsProvider for NullLyrics {
    async fn fetch_lyrics(&self, _track: &Track) -> CoreResult<Option<LyricsDocument>> {
        Ok(None)
    }
}

struct NullSponsorBlock;

#[async_trait]
impl SponsorBlockProvider for NullSponsorBlock {
    async fn fetch_segments(&self, _video_id: &str) -> CoreResult<Vec<SponsorSegment>> {
        Ok(Vec::new())
    }
}

struct SilentAudio {
    loaded_urls: Mutex<Vec<String>>,
    playing: AtomicBool,
    position_ms: AtomicU64,
    load_attempts: AtomicUsize,
}

impl SilentAudio {
    fn arc() -> Arc<Self> {
        Arc::new(Self {
            loaded_urls: Mutex::new(Vec::new()),
            playing: AtomicBool::new(false),
            position_ms: AtomicU64::new(0),
            load_attempts: AtomicUsize::new(0),
        })
    }

    fn last_url(&self) -> Option<String> {
        self.loaded_urls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last()
            .cloned()
    }
}

#[async_trait]
impl AudioBackend for SilentAudio {
    async fn load_and_play(&self, url: &str, _meta: NowPlayingMetadata) -> CoreResult<()> {
        self.load_attempts.fetch_add(1, Ordering::SeqCst);
        self.loaded_urls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(url.to_owned());
        self.playing.store(true, Ordering::SeqCst);
        Ok(())
    }

    async fn play(&self) -> CoreResult<()> {
        self.playing.store(true, Ordering::SeqCst);
        Ok(())
    }

    async fn pause(&self) -> CoreResult<()> {
        self.playing.store(false, Ordering::SeqCst);
        Ok(())
    }

    async fn stop(&self) -> CoreResult<()> {
        self.playing.store(false, Ordering::SeqCst);
        Ok(())
    }

    async fn seek_ms(&self, position_ms: u64) -> CoreResult<()> {
        self.position_ms.store(position_ms, Ordering::SeqCst);
        Ok(())
    }

    async fn set_volume(&self, _volume: f32) -> CoreResult<()> {
        Ok(())
    }

    async fn position_ms(&self) -> u64 {
        self.position_ms.load(Ordering::SeqCst)
    }

    async fn update_now_playing(&self, _meta: NowPlayingMetadata, _playing: bool, _pos: u64) {}

    fn take_command_receiver(&self) -> Option<tokio::sync::mpsc::UnboundedReceiver<MediaCommand>> {
        None
    }
}

// ---------------------------------------------------------------------------
// 1. RFC 7233 range handling
// ---------------------------------------------------------------------------

#[tokio::test]
async fn proxy_serves_suffix_byte_ranges() {
    let payload = synthetic_payload();
    let upstream = Upstream::start(payload.clone()).await;
    let dir = tempdir().unwrap();
    let (_cache, chunks) = new_chunk_cache(dir.path(), 64 * 1024 * 1024);
    let provider = TestProvider::new(upstream.base(), payload.len() as u64);
    let proxy = LoopbackProxy::start(provider, chunks).await.unwrap();
    let client = test_client();
    let url = proxy.stream_url("suffix-range", 251);

    // RFC 7233: "bytes=-1024" means the final 1024 bytes.
    let resp = client
        .get(&url)
        .header(RANGE, "bytes=-1024")
        .send()
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        reqwest::StatusCode::PARTIAL_CONTENT,
        "suffix range must be honoured, got {}",
        resp.status()
    );
    let body = resp.bytes().await.unwrap();
    assert_eq!(
        body.as_ref(),
        &payload[payload.len() - 1024..],
        "suffix range returned the wrong slice"
    );
}

#[tokio::test]
async fn proxy_clamps_oversized_range_end_instead_of_rejecting() {
    let payload = synthetic_payload();
    let upstream = Upstream::start(payload.clone()).await;
    let dir = tempdir().unwrap();
    let (_cache, chunks) = new_chunk_cache(dir.path(), 64 * 1024 * 1024);
    let provider = TestProvider::new(upstream.base(), payload.len() as u64);
    let proxy = LoopbackProxy::start(provider, chunks).await.unwrap();
    let client = test_client();
    let url = proxy.stream_url("overflow-range", 251);

    // An end offset beyond u64 range must clamp to EOF, not fail the range parse.
    let resp = client
        .get(&url)
        .header(RANGE, "bytes=0-18446744073709551616")
        .send()
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        reqwest::StatusCode::PARTIAL_CONTENT,
        "oversized range end should clamp, got {}",
        resp.status()
    );
    let body = resp.bytes().await.unwrap();
    assert_eq!(body.as_ref(), payload.as_slice());
}

// ---------------------------------------------------------------------------
// 2. Upstream response integrity
// ---------------------------------------------------------------------------

#[tokio::test]
async fn upstream_ignoring_range_never_serves_bytes_from_offset_zero() {
    let payload = synthetic_payload();
    let upstream = Upstream::start(payload.clone()).await;
    upstream.set("ignore-range", Behavior::IgnoreRange);
    let dir = tempdir().unwrap();
    let (_cache, chunks) = new_chunk_cache(dir.path(), 64 * 1024 * 1024);
    // Unknown length forces the proxy to probe the upstream for the total.
    let provider = TestProvider::new(upstream.base(), 0);
    let proxy = LoopbackProxy::start(provider, chunks.clone())
        .await
        .unwrap();
    let client = test_client();
    let url = proxy.stream_url("ignore-range", 251);

    let start = CHUNK_SIZE;
    let end = CHUNK_SIZE * 2 - 1;
    let resp = client
        .get(&url)
        .header(RANGE, format!("bytes={start}-{end}"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    let body = resp.bytes().await.unwrap();
    assert_eq!(
        body.as_ref(),
        &payload[start as usize..=end as usize],
        "a 200 response to a ranged request must not be cached/served as the requested chunk"
    );

    // The poisoned chunk must not survive into the next request either.
    let resp2 = client
        .get(&url)
        .header(
            RANGE,
            format!("bytes={}-{}", CHUNK_SIZE * 2, CHUNK_SIZE * 3 - 1),
        )
        .send()
        .await
        .unwrap();
    let body2 = resp2.bytes().await.unwrap();
    assert_eq!(
        body2.as_ref(),
        &payload[CHUNK_SIZE as usize * 2..CHUNK_SIZE as usize * 3],
        "wrong-offset chunk was persisted in ChunkCache and served again"
    );
}

#[tokio::test]
async fn truncated_upstream_chunk_is_not_cached_as_valid() {
    let payload = synthetic_payload();
    let upstream = Upstream::start(payload.clone()).await;
    upstream.set("truncated", Behavior::TruncateBody);
    let dir = tempdir().unwrap();
    let (_cache, chunks) = new_chunk_cache(dir.path(), 64 * 1024 * 1024);
    let provider = TestProvider::new(upstream.base(), payload.len() as u64);
    let proxy = LoopbackProxy::start(provider, chunks).await.unwrap();
    let client = test_client();
    let url = proxy.stream_url("truncated", 251);

    let resp = client
        .get(&url)
        .header(RANGE, "bytes=0-65535")
        .send()
        .await
        .unwrap();
    // A persistently truncating upstream cannot be satisfied. A full body is
    // ideal; a clean 502 is acceptable because it never poisons the cache.
    let status = resp.status();
    if status.is_success() {
        assert_eq!(status, reqwest::StatusCode::PARTIAL_CONTENT);
        let first = resp.bytes().await.unwrap();
        assert_eq!(
            first.len(),
            65_536,
            "proxy returned a short range body ({} bytes) and committed a matching short Content-Range",
            first.len()
        );
    } else {
        assert_eq!(
            status,
            reqwest::StatusCode::BAD_GATEWAY,
            "truncated upstream must fail cleanly"
        );
    }

    // A second read must not replay a short cached chunk as if it were valid.
    let resp2 = client
        .get(&url)
        .header(RANGE, "bytes=0-65535")
        .send()
        .await
        .unwrap();
    if resp2.status().is_success() {
        let second = resp2.bytes().await.unwrap();
        assert_eq!(
            second.len(),
            65_536,
            "truncated upstream bytes were cached with a matching short SHA and replayed forever"
        );
    } else {
        assert_eq!(
            resp2.status(),
            reqwest::StatusCode::BAD_GATEWAY,
            "truncated upstream must fail cleanly on retry"
        );
    }
}

#[tokio::test]
async fn empty_upstream_body_does_not_commit_a_success_response() {
    let payload = synthetic_payload();
    let upstream = Upstream::start(payload.clone()).await;
    upstream.set("empty-body", Behavior::EmptyBody);
    let dir = tempdir().unwrap();
    let (_cache, chunks) = new_chunk_cache(dir.path(), 64 * 1024 * 1024);
    // A provider-reported length the server then fails to deliver.
    let provider = TestProvider::new(upstream.base(), payload.len() as u64);
    let proxy = LoopbackProxy::start(provider, chunks).await.unwrap();
    let client = test_client();
    let url = proxy.stream_url("empty-body", 251);

    let resp = client.get(&url).send().await.unwrap();
    if !resp.status().is_success() {
        return; // Clean 4xx/5xx is an acceptable fault surface.
    }
    let status = resp.status();
    let body = resp.bytes().await;
    match body {
        Ok(bytes) => assert_eq!(
            bytes.as_ref(),
            payload.as_slice(),
            "proxy advertised 200 OK but delivered {} of {} bytes",
            bytes.len(),
            payload.len()
        ),
        Err(err) => panic!(
            "proxy committed {status} with Content-Length={} and then truncated the body: {err}",
            payload.len()
        ),
    }
}

#[tokio::test]
async fn upstream_error_statuses_surface_clean_502_with_bounded_retries() {
    let payload = synthetic_payload();
    let upstream = Upstream::start(payload.clone()).await;
    let dir = tempdir().unwrap();
    let (_cache, chunks) = new_chunk_cache(dir.path(), 64 * 1024 * 1024);
    let provider = TestProvider::new(upstream.base(), payload.len() as u64);
    let proxy = LoopbackProxy::start(provider.clone(), chunks)
        .await
        .unwrap();
    let client = test_client();

    for (code, vid) in [
        (404_u16, "status-404"),
        (410, "status-410"),
        (416, "status-416"),
        (429, "status-429"),
        (500, "status-500"),
    ] {
        upstream.set(vid, Behavior::Status(code));
        let resp = client
            .get(proxy.stream_url(vid, 251))
            .header(RANGE, "bytes=0-65535")
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            reqwest::StatusCode::BAD_GATEWAY,
            "HTTP {code} upstream must surface as a single clean 502"
        );
        assert_eq!(
            upstream.hits(vid),
            1,
            "HTTP {code} must not be retried in a loop"
        );
    }

    // A single 403 is recovered transparently after re-resolution.
    upstream.set("status-403-once", Behavior::ForbiddenThenOk(1));
    let recovered = client
        .get(proxy.stream_url("status-403-once", 251))
        .header(RANGE, "bytes=0-65535")
        .send()
        .await
        .unwrap();
    assert_eq!(recovered.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        recovered.bytes().await.unwrap().as_ref(),
        &payload[0..65_536]
    );
    assert_eq!(upstream.hits("status-403-once"), 2);

    // Persistent 403 retries exactly once for URL re-resolution, then surfaces cleanly.
    let invalidations_before = provider.invalidations.load(Ordering::SeqCst);
    upstream.set("status-403", Behavior::ForbiddenAlways);
    let resp = client
        .get(proxy.stream_url("status-403", 251))
        .header(RANGE, "bytes=0-65535")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::BAD_GATEWAY);
    assert_eq!(
        upstream.hits("status-403"),
        2,
        "403 must retry exactly once"
    );
    assert_eq!(
        provider.invalidations.load(Ordering::SeqCst) - invalidations_before,
        1,
        "a persistent 403 should invalidate the provider stream cache exactly once"
    );
}

#[tokio::test]
async fn connection_reset_mid_chunk_surfaces_prompt_clean_error() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 2048];
        let _ = sock.read(&mut buf).await;
        let header = format!(
            "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/webm\r\nContent-Length: {}\r\nContent-Range: bytes 0-{}/{}\r\n\r\n",
            CHUNK_SIZE,
            CHUNK_SIZE - 1,
            CHUNK_SIZE * 4
        );
        sock.write_all(header.as_bytes()).await.unwrap();
        sock.write_all(&vec![7u8; 10_000]).await.unwrap();
        sock.shutdown().await.unwrap();
    });

    let dir = tempdir().unwrap();
    let (_cache, chunks) = new_chunk_cache(dir.path(), 64 * 1024 * 1024);
    let provider = TestProvider::new(format!("http://{addr}"), CHUNK_SIZE * 4);
    let proxy = LoopbackProxy::start(provider, chunks).await.unwrap();
    let client = test_client();

    let resp = tokio::time::timeout(
        Duration::from_secs(5),
        client
            .get(proxy.stream_url("reset-mid", 251))
            .header(RANGE, "bytes=0-65535")
            .send(),
    )
    .await
    .expect("proxy hung on a reset upstream")
    .unwrap();
    assert_eq!(
        resp.status(),
        reqwest::StatusCode::BAD_GATEWAY,
        "a reset mid-chunk must fail before the proxy commits headers"
    );
}

// ---------------------------------------------------------------------------
// 3. Chunk cache integrity & eviction
// ---------------------------------------------------------------------------

#[tokio::test]
async fn concurrent_readers_are_single_flight_coalesced() {
    let payload = synthetic_payload();
    let upstream = Upstream::start(payload.clone()).await;
    let dir = tempdir().unwrap();
    let (_cache, chunks) = new_chunk_cache(dir.path(), 64 * 1024 * 1024);
    let provider = TestProvider::new(upstream.base(), payload.len() as u64);
    let proxy = Arc::new(LoopbackProxy::start(provider, chunks).await.unwrap());
    let client = test_client();
    let url = proxy.stream_url("coalesce", 251);

    let mut tasks = Vec::new();
    for _ in 0..8 {
        let client = client.clone();
        let url = url.clone();
        tasks.push(tokio::spawn(async move {
            let resp = client
                .get(&url)
                .header(RANGE, "bytes=0-65535")
                .send()
                .await
                .unwrap();
            (resp.status(), resp.bytes().await.unwrap().to_vec())
        }));
    }

    for task in tasks {
        let (status, body) = task.await.unwrap();
        assert_eq!(status, reqwest::StatusCode::PARTIAL_CONTENT);
        assert_eq!(body.as_slice(), &payload[0..65_536]);
    }
    assert_eq!(
        upstream.hits("coalesce"),
        1,
        "8 concurrent readers of one uncached chunk must hit upstream once"
    );
    assert!(
        proxy.coalesced_hits() >= 1,
        "coalescer should report deduplicated readers"
    );
}

#[tokio::test]
async fn tight_cache_budget_still_streams_correct_bytes() {
    let payload = synthetic_payload();
    let upstream = Upstream::start(payload.clone()).await;
    let dir = tempdir().unwrap();
    // One-byte budget: every write evicts everything already cached.
    let (_cache, chunks) = new_chunk_cache(dir.path(), 1);
    let provider = TestProvider::new(upstream.base(), payload.len() as u64);
    let proxy = LoopbackProxy::start(provider, chunks).await.unwrap();
    let client = test_client();
    let url = proxy.stream_url("evict", 251);

    for attempt in 0..2 {
        let resp = client.get(&url).send().await.unwrap();
        assert_eq!(resp.status(), reqwest::StatusCode::OK);
        let body = resp.bytes().await.unwrap();
        assert_eq!(
            body.as_ref(),
            payload.as_slice(),
            "attempt {attempt}: eviction mid-play changed the served bytes"
        );
    }
}

// ---------------------------------------------------------------------------
// 4. Generation fencing
// ---------------------------------------------------------------------------

#[tokio::test]
async fn generation_fence_rejects_stale_requests_and_aborts_old_streams() {
    let payload = synthetic_payload();
    let upstream = Upstream::start(payload.clone()).await;
    upstream.set("gen-slow", Behavior::Slow(300));
    let dir = tempdir().unwrap();
    let (_cache, chunks) = new_chunk_cache(dir.path(), 64 * 1024 * 1024);
    let provider = TestProvider::new(upstream.base(), payload.len() as u64);
    let proxy = Arc::new(LoopbackProxy::start(provider, chunks).await.unwrap());
    let client = test_client();

    let gen1 = proxy.advance_generation();
    let url_gen1 = proxy.stream_url_with_gen("gen", 251, gen1);
    let resp = client.get(&url_gen1).send().await.unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    assert_eq!(resp.bytes().await.unwrap().as_ref(), payload.as_slice());

    let gen2 = proxy.advance_generation();
    let stale = client.get(&url_gen1).send().await.unwrap();
    assert_eq!(
        stale.status(),
        reqwest::StatusCode::CONFLICT,
        "a superseded generation must be fenced with 409"
    );

    let fresh_url = proxy.stream_url_with_gen("gen", 251, gen2);
    let fresh = client.get(&fresh_url).send().await.unwrap();
    assert_eq!(fresh.status(), reqwest::StatusCode::OK);
    assert_eq!(fresh.bytes().await.unwrap().as_ref(), payload.as_slice());

    // A stream that starts before the skip must not finish delivering stale audio.
    let in_flight = {
        let client = client.clone();
        let url = proxy.stream_url_with_gen("gen-slow", 251, gen2);
        tokio::spawn(async move {
            match client.get(&url).send().await {
                Ok(resp) => match resp.bytes().await {
                    Ok(bytes) => Ok(bytes.len()),
                    Err(err) => Err(err.to_string()),
                },
                Err(err) => Err(err.to_string()),
            }
        })
    };
    tokio::time::sleep(Duration::from_millis(40)).await;
    proxy.advance_generation();
    let outcome = tokio::time::timeout(Duration::from_secs(5), in_flight)
        .await
        .expect("in-flight stale stream hung")
        .unwrap();
    match outcome {
        Err(_aborted) => {}
        Ok(len) => assert!(
            len < payload.len(),
            "superseded generation delivered the complete stale track ({len} bytes)"
        ),
    }
}

// ---------------------------------------------------------------------------
// 5. Prefetch / promotion expiry
// ---------------------------------------------------------------------------

async fn make_controller(
    provider: Arc<TestProvider>,
    audio: Arc<SilentAudio>,
) -> (
    tempfile::TempDir,
    Arc<SqliteCacheStore>,
    Arc<LoopbackProxy>,
    PlaybackController,
) {
    let dir = tempdir().unwrap();
    let cache = Arc::new(SqliteCacheStore::open(&dir.path().join("ctl.db")).unwrap());
    let chunks = Arc::new(
        ChunkCache::new(&dir.path().join("chunks"), cache.clone(), 64 * 1024 * 1024).unwrap(),
    );
    let proxy = Arc::new(
        LoopbackProxy::start(provider.clone(), chunks)
            .await
            .unwrap(),
    );
    let controller = PlaybackController::new(
        provider,
        audio,
        cache.clone(),
        proxy.clone(),
        Arc::new(NullLyrics),
        Arc::new(NullSponsorBlock),
        EventBus::new(64),
    );
    (dir, cache, proxy, controller)
}

#[tokio::test]
async fn controller_revalidates_expired_and_empty_registered_streams() {
    let payload = synthetic_payload();
    let upstream = Upstream::start(payload.clone()).await;
    let dir = tempdir().unwrap();
    let cache = Arc::new(SqliteCacheStore::open(&dir.path().join("exp.db")).unwrap());
    let chunks = Arc::new(
        ChunkCache::new(&dir.path().join("chunks"), cache.clone(), 16 * 1024 * 1024).unwrap(),
    );
    let provider = TestProvider::new(upstream.base(), payload.len() as u64);
    let proxy = Arc::new(
        LoopbackProxy::start(provider.clone(), chunks)
            .await
            .unwrap(),
    );
    let audio = SilentAudio::arc();
    let controller = PlaybackController::new(
        provider.clone(),
        audio,
        cache,
        proxy.clone(),
        Arc::new(NullLyrics),
        Arc::new(NullSponsorBlock),
        EventBus::new(64),
    );

    // Already-expired pre-resolved URL must not be promoted.
    let mut expired = provider.stream_info("expired");
    expired.expires_at_unix_secs = unix_secs().saturating_sub(60);
    proxy.register_stream(expired);
    controller
        .play_track(mk_track("expired", 100_000))
        .await
        .unwrap();
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
    assert_eq!(
        provider.resolve_calls.load(Ordering::SeqCst),
        1,
        "expired registered stream should have been re-resolved"
    );

    // Registered stream with an empty URL must not be promoted either.
    let mut empty = provider.stream_info("empty-url");
    empty.url = String::new();
    proxy.register_stream(empty);
    controller
        .play_track(mk_track("empty-url", 100_000))
        .await
        .unwrap();
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
    assert_eq!(
        provider.resolve_calls.load(Ordering::SeqCst),
        2,
        "empty-URL registered stream should have been re-resolved"
    );
}

#[tokio::test]
async fn prefetch_expired_url_is_not_promoted_on_track_change() {
    let payload = synthetic_payload();
    let upstream = Upstream::start(payload.clone()).await;
    let provider = TestProvider::new(upstream.base(), payload.len() as u64);
    let audio = SilentAudio::arc();
    let (_dir, _cache, proxy, controller) = make_controller(provider.clone(), audio).await;

    let tracks = vec![mk_track("pf-1", 100_000), mk_track("pf-2", 100_000)];
    controller.play_tracks(tracks, 0).await.unwrap();
    assert_eq!(provider.resolve_calls.load(Ordering::SeqCst), 1);

    // The 50% prefetch resolves a stream that is about to expire.
    // The provider reports 180s duration, so 50% is 90s.
    provider.set_expiry(unix_secs().saturating_sub(5));
    controller.tick_position(90_000).await.unwrap();
    wait_until(|| proxy.registered_stream("pf-2").is_some()).await;

    // Promotion must reject the stale URL and resolve a fresh one.
    provider.set_expiry(u64::MAX);
    controller.on_track_ended_for_generation(1).await.unwrap();

    assert_eq!(
        controller.snapshot().await.current_track.map(|t| t.id),
        Some("pf-2".to_owned())
    );
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
    assert_eq!(
        provider.resolve_calls.load(Ordering::SeqCst),
        3,
        "expired prefetched URL must be re-resolved at promotion (initial + prefetch + promotion)"
    );
}

#[tokio::test]
async fn warm_next_track_failure_is_bounded_and_leaves_a_usable_stream() {
    let payload = synthetic_payload();
    let upstream = Upstream::start(payload.clone()).await;
    upstream.set("warm-2", Behavior::ForbiddenAlways);
    let provider = TestProvider::new(upstream.base(), payload.len() as u64);
    let audio = SilentAudio::arc();
    let (_dir, _cache, proxy, controller) = make_controller(provider.clone(), audio).await;

    controller
        .play_tracks(
            vec![mk_track("warm-1", 100_000), mk_track("warm-2", 100_000)],
            0,
        )
        .await
        .unwrap();
    let warm = proxy
        .warm_next_track(provider.stream_info("warm-2"), 4)
        .await;
    assert!(
        warm.is_err(),
        "warm against an always-403 upstream must fail"
    );
    assert_eq!(
        upstream.hits("warm-2"),
        2,
        "403 re-resolution must be attempted exactly once"
    );

    // Once upstream recovers, the next track still promotes and plays.
    upstream.set("warm-2", Behavior::RangeOk);
    controller.on_track_ended_for_generation(1).await.unwrap();
    assert_eq!(
        controller.snapshot().await.current_track.map(|t| t.id),
        Some("warm-2".to_owned())
    );
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
}

// ---------------------------------------------------------------------------
// 6. Offline vault
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn seed_completed_download(
    cache: &SqliteCacheStore,
    video_id: &str,
    file_name: &str,
    file_bytes: &[u8],
    declared_total: u64,
    sha: &str,
) -> std::path::PathBuf {
    let root = cache.downloads_root();
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join(file_name);
    std::fs::write(&path, file_bytes).unwrap();
    let now = unix_secs();
    cache
        .upsert_download(&DownloadRecord {
            video_id: video_id.to_owned(),
            track: mk_track(video_id, 180_000),
            status: DownloadStatus::Completed,
            itag: 251,
            codec: AudioCodec::Opus,
            mime_type: "audio/webm".into(),
            relative_path: Some(file_name.to_owned()),
            bytes_downloaded: declared_total,
            total_bytes: declared_total,
            sha256_hex: Some(sha.to_owned()),
            tags_embedded: true,
            created_at_unix_secs: now,
            updated_at_unix_secs: now,
            completed_at_unix_secs: Some(now),
            error_message: None,
        })
        .unwrap();
    path
}

#[tokio::test]
async fn offline_vault_same_size_corruption_is_verified_or_self_healed() {
    let payload = synthetic_payload();
    let upstream = Upstream::start(payload.clone()).await;
    let dir = tempdir().unwrap();
    let (cache, chunks) = new_chunk_cache(dir.path(), 64 * 1024 * 1024);
    let provider = TestProvider::new(upstream.base(), payload.len() as u64);
    let proxy = LoopbackProxy::start_with_offline(
        provider,
        chunks,
        Some(cache.clone() as Arc<dyn OfflineStore>),
    )
    .await
    .unwrap();
    let client = test_client();

    // Correct SHA recorded, then the file is rewritten in place with same-length garbage.
    let path = seed_completed_download(
        &cache,
        "vault-corrupt",
        "vault-corrupt_251.webm",
        payload.as_slice(),
        payload.len() as u64,
        &sha256_hex(payload.as_slice()),
    );
    std::fs::write(&path, vec![0x5Au8; payload.len()]).unwrap();

    let resp = client
        .get(proxy.stream_url("vault-corrupt", 251))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    let body = resp.bytes().await.unwrap();
    assert_eq!(
        body.as_ref(),
        payload.as_slice(),
        "same-size corruption in the offline vault was served verbatim (no SHA check / no self-heal)"
    );
}

#[tokio::test]
async fn offline_vault_completed_file_is_served_without_network() {
    let payload = synthetic_payload();
    let upstream = Upstream::start(payload.clone()).await;
    let dir = tempdir().unwrap();
    let (cache, chunks) = new_chunk_cache(dir.path(), 64 * 1024 * 1024);
    let provider = TestProvider::new(upstream.base(), payload.len() as u64);
    let proxy = LoopbackProxy::start_with_offline(
        provider.clone(),
        chunks,
        Some(cache.clone() as Arc<dyn OfflineStore>),
    )
    .await
    .unwrap();
    let client = test_client();
    let url = proxy.stream_url("vault-hit", 251);

    seed_completed_download(
        &cache,
        "vault-hit",
        "vault-hit_251.webm",
        payload.as_slice(),
        payload.len() as u64,
        &sha256_hex(payload.as_slice()),
    );

    let resp = client.get(&url).send().await.unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get("X-Resonance-Source")
            .and_then(|v| v.to_str().ok()),
        Some("offline-disk")
    );
    assert_eq!(resp.bytes().await.unwrap().as_ref(), payload.as_slice());

    let ranged = client
        .get(&url)
        .header(RANGE, format!("bytes={CHUNK_SIZE}-{}", CHUNK_SIZE + 1023))
        .send()
        .await
        .unwrap();
    assert_eq!(ranged.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        ranged.bytes().await.unwrap().as_ref(),
        &payload[CHUNK_SIZE as usize..CHUNK_SIZE as usize + 1024]
    );
    assert_eq!(
        provider.resolve_calls.load(Ordering::SeqCst),
        0,
        "a completed vault file must not touch the provider"
    );
    assert_eq!(
        upstream.hits("vault-hit"),
        0,
        "a vault hit must not hit the network"
    );
}

#[tokio::test]
async fn offline_vault_missing_truncated_and_escaping_files_fall_back() {
    let payload = synthetic_payload();
    let upstream = Upstream::start(payload.clone()).await;
    let dir = tempdir().unwrap();
    let (cache, chunks) = new_chunk_cache(dir.path(), 64 * 1024 * 1024);
    let provider = TestProvider::new(upstream.base(), payload.len() as u64);
    let proxy = LoopbackProxy::start_with_offline(
        provider,
        chunks,
        Some(cache.clone() as Arc<dyn OfflineStore>),
    )
    .await
    .unwrap();
    let client = test_client();

    // 1. Record exists, file missing.
    let missing_path = seed_completed_download(
        &cache,
        "vault-missing",
        "vault-missing_251.webm",
        payload.as_slice(),
        payload.len() as u64,
        &sha256_hex(payload.as_slice()),
    );
    std::fs::remove_file(&missing_path).unwrap();
    let resp = client
        .get(proxy.stream_url("vault-missing", 251))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    assert_eq!(resp.bytes().await.unwrap().as_ref(), payload.as_slice());
    assert_eq!(
        cache.get_download("vault-missing").unwrap().unwrap().status,
        DownloadStatus::Failed,
        "missing vault file must be marked failed for re-download"
    );

    // 2. Record exists, file truncated.
    let truncated_path = seed_completed_download(
        &cache,
        "vault-truncated",
        "vault-truncated_251.webm",
        payload.as_slice(),
        payload.len() as u64,
        &sha256_hex(payload.as_slice()),
    );
    std::fs::write(&truncated_path, &payload[..payload.len() - 500]).unwrap();
    let resp = client
        .get(proxy.stream_url("vault-truncated", 251))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    assert_eq!(resp.bytes().await.unwrap().as_ref(), payload.as_slice());
    assert_eq!(
        cache
            .get_download("vault-truncated")
            .unwrap()
            .unwrap()
            .status,
        DownloadStatus::Failed
    );

    // 3. Record points outside the downloads root (path traversal).
    seed_completed_download(
        &cache,
        "vault-escape",
        "vault-escape_251.webm",
        payload.as_slice(),
        payload.len() as u64,
        &sha256_hex(payload.as_slice()),
    );
    let mut rec = cache.get_download("vault-escape").unwrap().unwrap();
    rec.relative_path = Some("../escape.webm".to_owned());
    cache.upsert_download(&rec).unwrap();
    let resp = client
        .get(proxy.stream_url("vault-escape", 251))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    assert_eq!(resp.bytes().await.unwrap().as_ref(), payload.as_slice());
}

#[tokio::test]
async fn controller_falls_back_to_chunk_cache_when_resolve_fails() {
    let payload = synthetic_payload();
    let upstream = Upstream::start(payload.clone()).await;
    let dir = tempdir().unwrap();
    let cache = Arc::new(SqliteCacheStore::open(&dir.path().join("fb.db")).unwrap());
    let chunks = Arc::new(
        ChunkCache::new(&dir.path().join("chunks"), cache.clone(), 64 * 1024 * 1024).unwrap(),
    );
    let provider = TestProvider::new(upstream.base(), payload.len() as u64);
    provider.fail_with(ProviderError::Unplayable {
        status: "LOGIN_REQUIRED".to_owned(),
        reason: "offline".to_owned(),
    });

    // The controller's offline fallback picks 140 on macOS/iOS, 251 elsewhere.
    let fallback_itag: u32 = if cfg!(any(target_os = "macos", target_os = "ios")) {
        140
    } else {
        251
    };
    // A complete chunk-cache copy: the fallback must serve the whole track offline.
    let total_len = payload.len() as u64;
    for chunk_index in 0..total_len.div_ceil(CHUNK_SIZE) {
        let start = (chunk_index * CHUNK_SIZE) as usize;
        let end = (((chunk_index + 1) * CHUNK_SIZE).min(total_len)) as usize;
        chunks
            .write_chunk(
                "cache-fallback",
                fallback_itag,
                chunk_index,
                &payload[start..end],
                total_len,
            )
            .unwrap();
    }

    let proxy = Arc::new(
        LoopbackProxy::start(provider.clone(), chunks)
            .await
            .unwrap(),
    );
    let audio = SilentAudio::arc();
    let controller = PlaybackController::new(
        provider.clone(),
        audio.clone(),
        cache,
        proxy,
        Arc::new(NullLyrics),
        Arc::new(NullSponsorBlock),
        EventBus::new(64),
    );

    controller
        .play_track(mk_track("cache-fallback", 180_000))
        .await
        .unwrap();
    assert_eq!(controller.snapshot().await.state, PlayerState::Playing);
    assert!(controller.snapshot().await.offline_mode);
    let badge = controller.codec_badge().await.expect("codec badge");
    assert_eq!(badge.source_label, "ChunkCache");

    let url = audio.last_url().expect("active proxy url");
    let resp = test_client().get(&url).send().await.unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    assert_eq!(
        resp.bytes().await.unwrap().as_ref(),
        payload.as_slice(),
        "chunk-cache fallback served different bytes than the cached track"
    );
}

#[tokio::test]
async fn partial_chunk_cache_fallback_never_commits_an_undeliverable_200() {
    let payload = synthetic_payload();
    let upstream = Upstream::start(payload.clone()).await;
    let dir = tempdir().unwrap();
    let cache = Arc::new(SqliteCacheStore::open(&dir.path().join("partial.db")).unwrap());
    let chunks = Arc::new(
        ChunkCache::new(&dir.path().join("chunks"), cache.clone(), 64 * 1024 * 1024).unwrap(),
    );
    let provider = TestProvider::new(upstream.base(), payload.len() as u64);
    provider.fail_with(ProviderError::Unplayable {
        status: "LOGIN_REQUIRED".to_owned(),
        reason: "offline".to_owned(),
    });

    let fallback_itag: u32 = if cfg!(any(target_os = "macos", target_os = "ios")) {
        140
    } else {
        251
    };
    let total_len = payload.len() as u64;
    let first_len = total_len.min(CHUNK_SIZE) as usize;
    chunks
        .write_chunk(
            "partial-cache",
            fallback_itag,
            0,
            &payload[..first_len],
            total_len,
        )
        .unwrap();

    let proxy = Arc::new(
        LoopbackProxy::start(provider.clone(), chunks)
            .await
            .unwrap(),
    );
    let audio = SilentAudio::arc();
    let controller = PlaybackController::new(
        provider.clone(),
        audio.clone(),
        cache,
        proxy,
        Arc::new(NullLyrics),
        Arc::new(NullSponsorBlock),
        EventBus::new(64),
    );

    controller
        .play_track(mk_track("partial-cache", 180_000))
        .await
        .unwrap();
    let url = audio.last_url().expect("active proxy url");
    let resp = test_client().get(&url).send().await.unwrap();
    let status = resp.status();
    let advertised = resp.content_length();
    match resp.bytes().await {
        Ok(bytes) => {
            if status.is_success() {
                assert_eq!(
                    bytes.len() as u64,
                    advertised.unwrap_or(bytes.len() as u64),
                    "proxy committed {status} with a Content-Length it did not deliver"
                );
            }
        }
        Err(err) => panic!(
            "proxy committed {status} with Content-Length={advertised:?} for a partially cached track and then aborted: {err}"
        ),
    }
}

// ---------------------------------------------------------------------------
// 7. Local route safety
// ---------------------------------------------------------------------------

#[tokio::test]
async fn missing_local_media_is_a_clean_404() {
    let payload = synthetic_payload();
    let upstream = Upstream::start(payload).await;
    let dir = tempdir().unwrap();
    let (_cache, chunks) = new_chunk_cache(dir.path(), 16 * 1024 * 1024);
    let provider = TestProvider::new(upstream.base(), 1024);
    let proxy = LoopbackProxy::start(provider, chunks).await.unwrap();

    let resp = test_client()
        .get(proxy.local_url("local:0123456789abcdef"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::NOT_FOUND);
}
