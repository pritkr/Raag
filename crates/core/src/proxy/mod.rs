//! Proxy v2: In-Process Loopback HTTP Streaming Proxy (`http://127.0.0.1:<port>/stream/<video_id>?itag=<itag>`).
//!
//! Features:
//! - Full `HTTP 206 Partial Content` byte-range serving for instant arbitrary seeking
//! - Dual-buffer slot engine (`current_track` + `next_track` pre-warmed at >= 75% progress)
//! - Range-coalescing & single-flight chunk deduplication (`ChunkCoalescer`)
//! - Serves directly from the 256 KB atomic `ChunkCache` (offline replay `<50ms`, SHA-256 verified)
//! - Priority 0 local-disk bypass for completed offline downloads (`X-Resonance-Source: offline-disk`)
//! - Transparent mid-stream `403` URL re-resolution (handles ~6h googlevideo TTL expiry
//!   and Wi-Fi <-> 5G handoffs without interrupting the audio player)

pub mod buffer;
pub mod coalesce;
pub mod lan_relay;
pub mod local_route;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::Full;
use hyper::body::{Body, Frame, Incoming, SizeHint};
use hyper::header::{ACCEPT_RANGES, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, RANGE};
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use resonance_contract::{
    CoreError, CoreResult, DownloadStatus, MusicProvider, OfflineStore, PlaybackError, StreamInfo,
};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::net::TcpListener;
use tokio::sync::{Mutex as TokioMutex, mpsc, oneshot};

use crate::cache::artwork::ArtworkCache;
use crate::cache::chunks::{CHUNK_SIZE, ChunkCache};
use crate::local_media::store::LocalMediaStore;
use crate::offline::{resolve_confined_path, validate_video_id};
use crate::unix_secs;

pub use buffer::{BufferSlot, DualBufferSlots, DualBufferStatus};
pub use coalesce::{AlignedWindow, ChunkCoalescer, ChunkKey, coalesce_byte_range};

/// Maximum contiguous aligned chunks fetched in a single coalesced upstream range request.
const MAX_COALESCED_WINDOW_CHUNKS: u64 = 4;
/// Bounded in-flight chunk frames per active streaming response (~1 MB max RAM per stream).
const STREAM_CHANNEL_CAPACITY: usize = 4;

/// Streaming-capable HTTP body for [`LoopbackProxy`] responses:
/// - `Full` for small metadata, artwork, HEAD, errors, and single-chunk ranges.
/// - `Stream` for multi-chunk audio and offline files so byte 0 flushes immediately.
enum ProxyBody {
    Full(Full<Bytes>),
    Stream {
        rx: mpsc::Receiver<Result<Bytes, std::io::Error>>,
        remaining: u64,
    },
}

impl Body for ProxyBody {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        match self.get_mut() {
            ProxyBody::Full(full) => match Pin::new(full).poll_frame(cx) {
                Poll::Ready(Some(Ok(frame))) => Poll::Ready(Some(Ok(frame))),
                Poll::Ready(Some(Err(infallible))) => match infallible {},
                Poll::Ready(None) => Poll::Ready(None),
                Poll::Pending => Poll::Pending,
            },
            ProxyBody::Stream { rx, remaining } => match rx.poll_recv(cx) {
                Poll::Ready(Some(Ok(bytes))) => {
                    *remaining = remaining.saturating_sub(bytes.len() as u64);
                    Poll::Ready(Some(Ok(Frame::data(bytes))))
                }
                Poll::Ready(Some(Err(err))) => Poll::Ready(Some(Err(err))),
                Poll::Ready(None) => Poll::Ready(None),
                Poll::Pending => Poll::Pending,
            },
        }
    }

    fn is_end_stream(&self) -> bool {
        match self {
            ProxyBody::Full(full) => full.is_end_stream(),
            ProxyBody::Stream { remaining, .. } => *remaining == 0,
        }
    }

    fn size_hint(&self) -> SizeHint {
        match self {
            ProxyBody::Full(full) => full.size_hint(),
            ProxyBody::Stream { remaining, .. } => SizeHint::with_exact(*remaining),
        }
    }
}

pub struct LoopbackProxy {
    addr: SocketAddr,
    shutdown_tx: Option<oneshot::Sender<()>>,
    state: Arc<ProxyState>,
}

struct ProxyState {
    provider: Arc<dyn MusicProvider>,
    chunks: Arc<ChunkCache>,
    offline: Option<Arc<dyn OfflineStore>>,
    artwork: Option<Arc<ArtworkCache>>,
    local_store: RwLock<Option<Arc<LocalMediaStore>>>,
    http: reqwest::Client,
    slots: RwLock<DualBufferSlots>,
    coalescer: ChunkCoalescer,
    active_generation: AtomicU64,
    artwork_inflight: TokioMutex<HashMap<String, Arc<TokioMutex<()>>>>,
}

impl LoopbackProxy {
    pub async fn start(
        provider: Arc<dyn MusicProvider>,
        chunks: Arc<ChunkCache>,
    ) -> CoreResult<Self> {
        Self::start_with_caches(provider, chunks, None, None).await
    }

    pub async fn start_with_offline(
        provider: Arc<dyn MusicProvider>,
        chunks: Arc<ChunkCache>,
        offline: Option<Arc<dyn OfflineStore>>,
    ) -> CoreResult<Self> {
        Self::start_with_caches(provider, chunks, offline, None).await
    }

    pub async fn start_with_caches(
        provider: Arc<dyn MusicProvider>,
        chunks: Arc<ChunkCache>,
        offline: Option<Arc<dyn OfflineStore>>,
        artwork: Option<Arc<ArtworkCache>>,
    ) -> CoreResult<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(e.to_string())))?;
        let addr = listener
            .local_addr()
            .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(e.to_string())))?;

        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(e.to_string())))?;

        let state = Arc::new(ProxyState {
            provider,
            chunks,
            offline,
            artwork,
            local_store: RwLock::new(None),
            http,
            slots: RwLock::new(DualBufferSlots::default()),
            coalescer: ChunkCoalescer::new(),
            active_generation: AtomicU64::new(0),
            artwork_inflight: TokioMutex::new(HashMap::new()),
        });

        let (shutdown_tx, mut shutdown_rx) = oneshot::channel();
        let state_clone = state.clone();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    accept_res = listener.accept() => {
                        let Ok((stream, _)) = accept_res else { continue };
                        let io = TokioIo::new(stream);
                        let st = state_clone.clone();
                        tokio::spawn(async move {
                            let svc = service_fn(move |req| {
                                let st = st.clone();
                                async move { handle_request(req, st).await }
                            });
                            if let Err(err) = hyper::server::conn::http1::Builder::new()
                                .serve_connection(io, svc)
                                .await {
                                log::debug!("non-fatal error: {err}");
                            }
                        });
                    }
                }
            }
        });

        Ok(Self {
            addr,
            shutdown_tx: Some(shutdown_tx),
            state,
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn set_local_media_store(&self, store: Arc<LocalMediaStore>) {
        *self
            .state
            .local_store
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Some(store);
    }

    pub fn local_url(&self, track_id: &str) -> String {
        format!("http://{}/local/{track_id}", self.addr)
    }

    pub fn local_art_url(&self, art_hash: &str) -> String {
        format!("http://{}/local-art/{art_hash}", self.addr)
    }

    /// Registers a resolved stream so the proxy can immediately serve it without an extra resolve.
    pub fn register_stream(&self, stream: StreamInfo) {
        self.state
            .slots
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .register(stream);
    }

    /// Explicitly binds a resolved stream to the `current_track` buffer slot (promoting warmed
    /// chunks if it was previously prepared in the `next_track` slot).
    pub fn register_current_stream(&self, stream: StreamInfo) {
        self.state
            .slots
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .set_current(stream);
    }

    /// Explicitly binds an upcoming stream to the `next_track` dual-buffer slot.
    pub fn register_next_stream(&self, stream: StreamInfo) {
        self.state
            .slots
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .set_next(stream);
    }

    /// Returns the resolved stream already registered for `video_id` (current,
    /// next, or extra slot), if any. This lets playback promote a stream that
    /// was pre-resolved at the 50%/75% progress thresholds without paying for a
    /// second `resolve_stream` round-trip on the track-change critical path.
    pub fn registered_stream(&self, video_id: &str) -> Option<StreamInfo> {
        self.state
            .slots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(video_id)
    }

    /// Pre-warms the `next_track` slot by fetching up to `chunks_to_warm` aligned 256 KB
    /// chunks into `ChunkCache` through the single-flight `ChunkCoalescer`.
    /// Returns the number of chunks warmed on disk.
    pub async fn warm_next_track(
        &self,
        stream: StreamInfo,
        chunks_to_warm: u64,
    ) -> CoreResult<u64> {
        let video_id = stream.video_id.clone();
        let itag = stream.itag;
        let max_chunks = if stream.content_length > 0 {
            stream.content_length.div_ceil(CHUNK_SIZE)
        } else {
            1
        };
        let target_chunks = chunks_to_warm.clamp(1, max_chunks);
        self.register_next_stream(stream);

        let mut warmed = 0u64;
        for chunk_idx in 0..target_chunks {
            fetch_chunk_with_403_recovery(&self.state, &video_id, itag, chunk_idx).await?;
            warmed += 1;
            self.state
                .slots
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .record_warmed_chunk(&video_id, warmed);
        }
        Ok(warmed)
    }

    /// Returns a snapshot of the `current_track` and `next_track` dual-buffer slots.
    pub fn dual_buffer_status(&self) -> DualBufferStatus {
        self.state
            .slots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .status()
    }

    /// Returns the number of concurrent chunk fetches coalesced via single-flight deduplication.
    pub fn coalesced_hits(&self) -> u64 {
        self.state.coalescer.coalesced_hits()
    }

    pub fn stream_url(&self, video_id: &str, itag: u32) -> String {
        let ext = if matches!(itag, 251 | 774) {
            ""
        } else {
            ".m4a"
        };
        format!("http://{}/stream/{video_id}{ext}?itag={itag}", self.addr)
    }

    /// Advances the monotonic playback generation ID, cancelling any in-flight
    /// proxy fetches tagged with an older generation (rapid track skips).
    pub fn advance_generation(&self) -> u64 {
        self.state.active_generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn current_generation(&self) -> u64 {
        self.state.active_generation.load(Ordering::SeqCst)
    }

    pub fn stream_url_with_gen(&self, video_id: &str, itag: u32, generation: u64) -> String {
        let ext = if matches!(itag, 251 | 774) {
            ""
        } else {
            ".m4a"
        };
        format!(
            "http://{}/stream/{video_id}{ext}?itag={itag}&gen={generation}",
            self.addr
        )
    }
}

impl Drop for LoopbackProxy {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take()
            && tx.send(()).is_err()
        {
            log::debug!("loopback proxy: shutdown receiver already dropped");
        }
    }
}

fn parse_byte_range(header: &str, total_len: u64) -> Option<(u64, u64)> {
    if total_len == 0 {
        return None;
    }
    let spec = header.strip_prefix("bytes=")?;
    let (start_s, end_s) = spec.split_once('-')?;
    let start_s = start_s.trim();
    let end_s = end_s.trim();
    if start_s.is_empty() {
        // RFC 9110 suffix range: bytes=-N means the final N bytes.
        let suffix: u64 = end_s.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        return Some((total_len.saturating_sub(suffix), total_len - 1));
    }
    let start: u64 = start_s.parse().ok()?;
    if start >= total_len {
        return None;
    }
    let end = if end_s.is_empty() {
        total_len - 1
    } else {
        // A last-byte-pos beyond EOF is satisfiable and clamps to EOF; parse
        // as u128 so an overflowing token clamps instead of rejecting.
        let parsed = end_s.parse::<u128>().ok()?;
        parsed.min(u128::from(total_len - 1)) as u64
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

/// Start offset of a `Content-Range: bytes <start>-<end>/<total>` header.
fn parse_content_range_start(value: &str) -> Option<u64> {
    let spec = value.trim().strip_prefix("bytes ")?;
    let (range, _) = spec.split_once('/')?;
    let (start, _) = range.split_once('-')?;
    start.trim().parse().ok()
}

fn detect_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else {
        None
    }
}

const ARTWORK_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";

/// Fetches one artwork URL; returns bytes only when the payload is a
/// recognisable image. Unknown payloads (e.g. HTML error pages served
/// with 200) are rejected instead of being cached as image/jpeg.
async fn fetch_artwork_bytes(http: &reqwest::Client, url: &str) -> Option<(Vec<u8>, &'static str)> {
    let resp = http
        .get(url)
        .header("Accept", "image/jpeg,image/png,image/webp,*/*;q=0.8")
        .header("User-Agent", ARTWORK_USER_AGENT)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    if bytes.is_empty() {
        return None;
    }
    let vec = bytes.to_vec();
    let mime = detect_image_mime(&vec)?;
    Some((vec, mime))
}

/// Smaller-size variant of a Google CDN artwork URL, used when the
/// primary size is rejected (403/404). Aspect ratio and trailing
/// flags are preserved.
fn artwork_fallback_url(url: &str) -> Option<String> {
    let (prefix, suffix) = url.rsplit_once('=')?;
    if let Some(rest) = suffix.strip_prefix('w') {
        let w_digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        let after_w = rest.strip_prefix(&w_digits)?;
        let after_h = after_w.strip_prefix("-h")?;
        let h_digits: String = after_h.chars().take_while(|c| c.is_ascii_digit()).collect();
        let w: u32 = w_digits.parse().ok()?;
        let h: u32 = h_digits.parse().ok()?;
        if w == 0 || h == 0 {
            return None;
        }
        let tail = &after_h[h_digits.len()..];
        let scale = 226.0 / (w.max(h) as f32);
        let new_w = ((w as f32 * scale).round() as u32).max(1);
        let new_h = ((h as f32 * scale).round() as u32).max(1);
        return Some(format!("{prefix}=w{new_w}-h{new_h}{tail}"));
    }
    if let Some(rest) = suffix.strip_prefix('s') {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            return None;
        }
        return Some(format!("{prefix}=s226{}", &rest[digits.len()..]));
    }
    None
}

fn artwork_response(bytes: Vec<u8>, mime: &str) -> Response<Full<Bytes>> {
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, mime)
        .header(CONTENT_LENGTH, bytes.len())
        .header("Cache-Control", "public, max-age=86400")
        .body(Full::new(Bytes::from(bytes)))
        .unwrap_or_else(|_| {
            simple_response(StatusCode::INTERNAL_SERVER_ERROR, "invalid artwork headers")
        })
}

async fn handle_artwork_request(
    req: Request<Incoming>,
    state: Arc<ProxyState>,
) -> Response<Full<Bytes>> {
    let mut target_url: Option<String> = None;
    if let Some(q) = req.uri().query() {
        for (k, v) in url::form_urlencoded::parse(q.as_bytes()) {
            if k == "url" {
                target_url = Some(v.into_owned());
                break;
            }
        }
    }
    let Some(raw_url) = target_url else {
        return simple_response(StatusCode::BAD_REQUEST, "missing url");
    };
    let normalized = if let Some(rest) = raw_url.strip_prefix("//") {
        format!("https://{rest}")
    } else {
        raw_url
    };
    let Ok(parsed) = url::Url::parse(&normalized) else {
        return simple_response(StatusCode::BAD_REQUEST, "invalid artwork url");
    };
    if !matches!(parsed.scheme(), "https" | "http") {
        return simple_response(StatusCode::BAD_REQUEST, "unsupported scheme");
    }
    if matches!(
        parsed.host_str(),
        Some("127.0.0.1" | "localhost" | "::1" | "0.0.0.0")
    ) {
        return simple_response(StatusCode::FORBIDDEN, "loopback artwork forbidden");
    }

    if let Some(cache) = &state.artwork
        && let Some(bytes) = cache.get(&normalized, 0)
    {
        let mime = detect_image_mime(&bytes).unwrap_or("image/jpeg");
        return artwork_response(bytes, mime);
    }

    // Single-flight: rows for the same track (shelves, queue, history)
    // request identical art simultaneously; serialise per URL so only
    // the first request goes upstream and the rest hit its cache entry.
    let url_lock = {
        let mut inflight = state.artwork_inflight.lock().await;
        inflight
            .entry(normalized.clone())
            .or_insert_with(|| Arc::new(TokioMutex::new(())))
            .clone()
    };
    let _flight_guard = url_lock.lock().await;
    if let Some(cache) = &state.artwork
        && let Some(bytes) = cache.get(&normalized, 0)
    {
        let mime = detect_image_mime(&bytes).unwrap_or("image/jpeg");
        return artwork_response(bytes, mime);
    }

    for attempt in 0..3u32 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(120 * u64::from(attempt))).await;
        }
        if let Some((vec, mime)) = fetch_artwork_bytes(&state.http, &normalized).await {
            if let Some(cache) = &state.artwork
                && let Err(err) = cache.put(&normalized, 0, vec.clone())
            {
                log::debug!("non-fatal error: {err}");
            }
            return artwork_response(vec, mime);
        }
        if attempt == 0
            && let Some(smaller) = artwork_fallback_url(&normalized)
            && let Some((vec, mime)) = fetch_artwork_bytes(&state.http, &smaller).await
        {
            if let Some(cache) = &state.artwork
                && let Err(err) = cache.put(&normalized, 0, vec.clone())
            {
                log::debug!("non-fatal error: {err}");
            }
            return artwork_response(vec, mime);
        }
    }

    simple_response(StatusCode::BAD_GATEWAY, "artwork fetch failed")
}

async fn handle_request(
    req: Request<Incoming>,
    state: Arc<ProxyState>,
) -> Result<Response<ProxyBody>, hyper::Error> {
    let path = req.uri().path();
    if path == "/artwork" {
        return Ok(handle_artwork_request(req, state)
            .await
            .map(ProxyBody::Full));
    }
    if path.starts_with("/local/") || path.starts_with("/local-art/") {
        let local_store = state
            .local_store
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(resp) =
            local_route::handle_local_request(&req, local_store.as_ref(), state.artwork.as_ref())
                .await
        {
            return Ok(resp.map(ProxyBody::Full));
        }
    }
    let Some(video_id_raw) = path.strip_prefix("/stream/") else {
        return Ok(simple_proxy_response(StatusCode::NOT_FOUND, "not found"));
    };
    let video_id = video_id_raw.strip_suffix(".m4a").unwrap_or(video_id_raw);
    if validate_video_id(video_id).is_err() {
        return Ok(simple_proxy_response(
            StatusCode::BAD_REQUEST,
            "invalid video_id",
        ));
    }

    let mut requested_itag: u32 = 251;
    let mut request_gen: Option<u64> = None;
    if let Some(q) = req.uri().query() {
        for (k, v) in url::form_urlencoded::parse(q.as_bytes()) {
            if k == "itag" {
                if let Ok(parsed) = v.parse::<u32>() {
                    requested_itag = parsed;
                }
            } else if k == "gen" {
                request_gen = v.parse::<u64>().ok();
            }
        }
    }

    // Monotonic generation-ID cancellation: immediately reject superseded track skips.
    if let Some(g) = request_gen
        && g < state.active_generation.load(Ordering::SeqCst)
    {
        return Ok(simple_proxy_response(
            StatusCode::CONFLICT,
            "cancelled: superseded track generation",
        ));
    }

    let is_head = *req.method() == hyper::Method::HEAD;
    let range_header = req
        .headers()
        .get(RANGE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);

    // Priority 0: Local-Disk Bypass for completed offline downloads (zero network I/O).
    if let Some(resp) = try_serve_offline_file(
        &state,
        video_id,
        range_header.as_deref(),
        request_gen,
        is_head,
    )
    .await
    {
        return Ok(resp);
    }

    // Determine content length & mime type from chunk cache first (enables instant offline replay!)
    let mut stream_info = state
        .slots
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(video_id);

    let known_cached_len = state
        .chunks
        .known_total_len(video_id, requested_itag)
        .ok()
        .flatten();

    let (total_len, mime_type, itag) = if let Some(len) = known_cached_len {
        let mime = stream_info
            .as_ref()
            .map(|s| s.mime_type.clone())
            .unwrap_or_else(|| {
                if matches!(requested_itag, 251 | 774) {
                    "audio/webm".to_owned()
                } else {
                    "audio/mp4".to_owned()
                }
            });
        (len, mime, requested_itag)
    } else {
        if stream_info.is_none() {
            match state.provider.resolve_stream(video_id).await {
                Ok(info) => {
                    state
                        .slots
                        .write()
                        .unwrap_or_else(|e| e.into_inner())
                        .register(info.clone());
                    stream_info = Some(info);
                }
                Err(e) => {
                    return Ok(simple_proxy_response(
                        StatusCode::BAD_GATEWAY,
                        &format!("resolve failed: {e}"),
                    ));
                }
            }
        }
        let Some(info) = stream_info.as_ref() else {
            return Ok(simple_proxy_response(
                StatusCode::BAD_GATEWAY,
                "missing stream info",
            ));
        };
        let len = if info.content_length > 0 {
            info.content_length
        } else {
            match fetch_chunk_with_403_recovery(&state, video_id, info.itag, 0).await {
                Ok((_, detected_total)) if detected_total > 0 => detected_total,
                Ok((bytes, _)) => bytes.len() as u64,
                Err(e) => {
                    return Ok(simple_proxy_response(
                        StatusCode::BAD_GATEWAY,
                        &format!("upstream error: {e}"),
                    ));
                }
            }
        };
        (len, info.mime_type.clone(), info.itag)
    };

    if total_len == 0 {
        return Ok(simple_proxy_response(
            StatusCode::BAD_GATEWAY,
            "empty stream",
        ));
    }

    let clean_mime = mime_type
        .split(';')
        .next()
        .unwrap_or("audio/mp4")
        .trim()
        .to_owned();

    let (req_start, req_end, is_partial) = match range_header.as_deref() {
        Some(hdr) => match parse_byte_range(hdr, total_len) {
            Some((s, e)) => (s, e, true),
            None => {
                return Ok(Response::builder()
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(CONTENT_RANGE, format!("bytes */{total_len}"))
                    .body(ProxyBody::Full(Full::new(Bytes::new())))
                    .unwrap_or_else(|_| {
                        simple_proxy_response(
                            StatusCode::RANGE_NOT_SATISFIABLE,
                            "range not satisfiable",
                        )
                    }));
            }
        },
        None => (0, total_len.saturating_sub(1), false),
    };

    let content_len = req_end - req_start + 1;

    if is_head {
        let mut builder = Response::builder()
            .status(if is_partial {
                StatusCode::PARTIAL_CONTENT
            } else {
                StatusCode::OK
            })
            .header(ACCEPT_RANGES, "bytes")
            .header(CONTENT_TYPE, &clean_mime)
            .header(CONTENT_LENGTH, content_len);
        if is_partial {
            builder = builder.header(
                CONTENT_RANGE,
                format!("bytes {req_start}-{req_end}/{total_len}"),
            );
        }
        return Ok(builder
            .body(ProxyBody::Full(Full::new(Bytes::new())))
            .unwrap_or_else(|_| {
                simple_proxy_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "invalid proxy head headers",
                )
            }));
    }

    let windows = coalesce_byte_range(req_start, req_end, total_len, MAX_COALESCED_WINDOW_CHUNKS);
    let Some(first_window) = windows.first().copied() else {
        return Ok(simple_proxy_response(
            StatusCode::BAD_GATEWAY,
            "empty chunk range",
        ));
    };
    let first_chunk_idx = first_window.first_chunk;
    let total_chunks: u64 = windows
        .iter()
        .map(|w| w.last_chunk - w.first_chunk + 1)
        .sum();

    // A stream known only from cache metadata (no registered/current stream)
    // cannot fill gaps from the network. Refuse before committing headers
    // rather than advertise a full length and abort when a chunk is missing.
    if stream_info.is_none()
        && known_cached_len.is_some()
        && windows.iter().any(|w| {
            !state
                .chunks
                .has_chunk_range(video_id, itag, w.first_chunk, w.last_chunk)
        })
    {
        return Ok(simple_proxy_response(
            StatusCode::BAD_GATEWAY,
            "cached stream is incomplete",
        ));
    }

    if let Some(g) = request_gen
        && g < state.active_generation.load(Ordering::SeqCst)
    {
        return Ok(simple_proxy_response(
            StatusCode::CONFLICT,
            "cancelled: superseded track generation",
        ));
    }

    // Eagerly fetch the first chunk before writing HTTP headers so 403/502/409 errors return
    // clean HTTP status codes while still flushing byte 0 immediately without buffering the song.
    let first_bytes =
        match fetch_chunk_with_403_recovery(&state, video_id, itag, first_chunk_idx).await {
            Ok((bytes, _)) => bytes,
            Err(e) => {
                return Ok(simple_proxy_response(
                    StatusCode::BAD_GATEWAY,
                    &format!("chunk fetch failed: {e}"),
                ));
            }
        };
    let first_slice = slice_chunk_bytes(&first_bytes, first_chunk_idx, req_start, req_end);

    let mut builder = Response::builder()
        .header(CONTENT_TYPE, &clean_mime)
        .header(ACCEPT_RANGES, "bytes");

    if total_chunks == 1 {
        let actual_len = first_slice.len() as u64;
        let actual_end = req_start + actual_len.saturating_sub(1);
        builder = builder.header(CONTENT_LENGTH, actual_len.to_string());
        if is_partial || actual_end < total_len - 1 {
            builder = builder.status(StatusCode::PARTIAL_CONTENT).header(
                CONTENT_RANGE,
                format!("bytes {req_start}-{actual_end}/{total_len}"),
            );
        } else {
            builder = builder.status(StatusCode::OK);
        }
        return Ok(builder
            .body(ProxyBody::Full(Full::new(first_slice)))
            .unwrap_or_else(|_| {
                simple_proxy_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "invalid proxy response headers",
                )
            }));
    }

    builder = builder.header(CONTENT_LENGTH, content_len.to_string());
    if is_partial || req_end < total_len - 1 {
        builder = builder.status(StatusCode::PARTIAL_CONTENT).header(
            CONTENT_RANGE,
            format!("bytes {req_start}-{req_end}/{total_len}"),
        );
    } else {
        builder = builder.status(StatusCode::OK);
    }

    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(STREAM_CHANNEL_CAPACITY);
    if !first_slice.is_empty() {
        drop(tx.try_send(Ok(first_slice)));
    }

    // Build remaining chunk windows (skipping `first_chunk_idx` which was already sent).
    let mut rest_windows: Vec<(u64, u64)> = Vec::with_capacity(windows.len());
    if first_window.last_chunk > first_chunk_idx {
        rest_windows.push((first_chunk_idx + 1, first_window.last_chunk));
    }
    for w in windows.into_iter().skip(1) {
        rest_windows.push((w.first_chunk, w.last_chunk));
    }

    let stream_state = state.clone();
    let video_id_owned = video_id.to_owned();
    tokio::spawn(async move {
        'window_loop: for (win_first, win_last) in rest_windows {
            if let Some(g) = request_gen
                && g < stream_state.active_generation.load(Ordering::SeqCst)
            {
                if let Err(err) = tx
                    .send(Err(std::io::Error::new(
                        std::io::ErrorKind::Interrupted,
                        "cancelled: superseded track generation",
                    )))
                    .await
                {
                    log::debug!("non-fatal error: {err}");
                }
                break;
            }
            match fetch_window_with_403_recovery(
                &stream_state,
                &video_id_owned,
                itag,
                win_first,
                win_last,
                total_len,
            )
            .await
            {
                Ok(chunks) => {
                    for (chunk_idx, bytes) in chunks {
                        if let Some(g) = request_gen
                            && g < stream_state.active_generation.load(Ordering::SeqCst)
                        {
                            if let Err(err) = tx
                                .send(Err(std::io::Error::new(
                                    std::io::ErrorKind::Interrupted,
                                    "cancelled: superseded track generation",
                                )))
                                .await
                            {
                                log::debug!("non-fatal error: {err}");
                            }
                            break 'window_loop;
                        }
                        let slice = slice_chunk_bytes(&bytes, chunk_idx, req_start, req_end);
                        if !slice.is_empty() && tx.send(Ok(slice)).await.is_err() {
                            break 'window_loop;
                        }
                    }
                }
                Err(e) => {
                    if let Err(err) = tx
                        .send(Err(std::io::Error::other(format!(
                            "chunk fetch failed: {e}"
                        ))))
                        .await
                    {
                        log::debug!("non-fatal error: {err}");
                    }
                    break;
                }
            }
        }
    });

    Ok(builder
        .body(ProxyBody::Stream {
            rx,
            remaining: content_len,
        })
        .unwrap_or_else(|_| {
            simple_proxy_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "invalid proxy response headers",
            )
        }))
}

fn slice_chunk_bytes(chunk_bytes: &[u8], chunk_idx: u64, req_start: u64, req_end: u64) -> Bytes {
    let chunk_global_start = chunk_idx * CHUNK_SIZE;
    let slice_start = req_start.saturating_sub(chunk_global_start) as usize;
    let slice_end =
        ((req_end + 1).saturating_sub(chunk_global_start) as usize).min(chunk_bytes.len());
    if slice_start < slice_end {
        Bytes::copy_from_slice(&chunk_bytes[slice_start..slice_end])
    } else {
        Bytes::new()
    }
}

/// Fetches a contiguous aligned chunk window `[first_chunk..=last_chunk]`.
///
/// - When single-chunk or partially cached, delegates per-chunk to `fetch_chunk_with_403_recovery`
///   so `ChunkCoalescer` deduplicates concurrent callers and cached chunks avoid network I/O.
/// - When all chunks in a multi-chunk window are uncached, issues ONE coalesced upstream Range
///   request (cutting HTTP round-trips up to 4x), slices into 256 KB chunks, and persists each
///   chunk asynchronously via `ChunkCache::write_chunk_async`.
async fn fetch_window_with_403_recovery(
    state: &ProxyState,
    video_id: &str,
    itag: u32,
    first_chunk: u64,
    last_chunk: u64,
    total_len: u64,
) -> CoreResult<Vec<(u64, Vec<u8>)>> {
    if first_chunk >= last_chunk {
        let (bytes, _) = fetch_chunk_with_403_recovery(state, video_id, itag, first_chunk).await?;
        return Ok(vec![(first_chunk, bytes)]);
    }

    let count = (last_chunk - first_chunk + 1) as usize;
    let mut cached: Vec<Option<Vec<u8>>> = Vec::with_capacity(count);
    let mut cached_count = 0usize;
    for chunk_idx in first_chunk..=last_chunk {
        match state
            .chunks
            .read_chunk_async(video_id, itag, chunk_idx)
            .await
        {
            Ok(Some((bytes, _))) => {
                cached_count += 1;
                cached.push(Some(bytes));
            }
            _ => cached.push(None),
        }
    }

    if cached_count == count {
        return Ok((first_chunk..=last_chunk)
            .zip(cached)
            .filter_map(|(idx, b)| b.map(|v| (idx, v)))
            .collect());
    }

    // Partially cached: reuse cached chunks and fetch missing ones via single-flight coalescer.
    if cached_count > 0 {
        let mut out = Vec::with_capacity(count);
        for (offset, maybe_bytes) in cached.into_iter().enumerate() {
            let chunk_idx = first_chunk + offset as u64;
            if let Some(bytes) = maybe_bytes {
                out.push((chunk_idx, bytes));
            } else {
                let (bytes, _) =
                    fetch_chunk_with_403_recovery(state, video_id, itag, chunk_idx).await?;
                out.push((chunk_idx, bytes));
            }
        }
        return Ok(out);
    }

    // All chunks uncached: issue a single coalesced upstream Range request for the window.
    for attempt in 0..2 {
        let info = {
            let cached_slot = state
                .slots
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get(video_id);
            match cached_slot {
                Some(s) if attempt == 0 && s.itag == itag => s,
                _ => {
                    let fresh = state.provider.resolve_stream(video_id).await?;
                    state
                        .slots
                        .write()
                        .unwrap_or_else(|e| e.into_inner())
                        .register(fresh.clone());
                    if fresh.itag != itag {
                        return Err(CoreError::Playback(PlaybackError::StreamExpired(format!(
                            "re-resolved stream itag changed ({itag} -> {}); reload required",
                            fresh.itag
                        ))));
                    }
                    fresh
                }
            }
        };

        let effective_total = if info.content_length > 0 {
            info.content_length
        } else {
            total_len
        };
        let range_start = first_chunk * CHUNK_SIZE;
        let raw_end = (last_chunk + 1) * CHUNK_SIZE - 1;
        let range_end = if effective_total > 0 {
            raw_end.min(effective_total.saturating_sub(1))
        } else {
            raw_end
        };

        let resp = state
            .http
            .get(&info.url)
            .header(RANGE, format!("bytes={range_start}-{range_end}"))
            .send()
            .await
            .map_err(|e| CoreError::Offline(format!("upstream window fetch failed: {e}")))?;

        if resp.status() == reqwest::StatusCode::FORBIDDEN && attempt == 0 {
            log::warn!(
                "loopback proxy caught HTTP 403 mid-stream for {video_id} window {first_chunk}..={last_chunk}; invalidating cache and re-resolving"
            );
            state
                .slots
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(video_id);
            state.provider.invalidate_stream_cache(video_id);
            continue;
        }

        if !resp.status().is_success() {
            return Err(CoreError::Playback(PlaybackError::StreamExpired(format!(
                "HTTP {} on window {first_chunk}..={last_chunk}",
                resp.status()
            ))));
        }

        let status = resp.status();
        let content_range = resp
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let mut detected_total = content_range
            .as_deref()
            .and_then(|s| s.rsplit_once('/'))
            .and_then(|(_, tot)| tot.parse::<u64>().ok())
            .unwrap_or(effective_total);

        let mut body = resp
            .bytes()
            .await
            .map_err(|e| CoreError::Offline(format!("window body read failed: {e}")))?;

        if body.is_empty() {
            return Err(CoreError::Playback(PlaybackError::StreamExpired(format!(
                "upstream returned an empty window {first_chunk}..={last_chunk}"
            ))));
        }
        if status == reqwest::StatusCode::OK {
            // Upstream ignored Range and sent the whole entity. Slice out the
            // window we asked for instead of caching offset-0 bytes as a later
            // chunk.
            let full_len = body.len() as u64;
            if range_start >= full_len {
                return Err(CoreError::Playback(PlaybackError::StreamExpired(format!(
                    "upstream window {first_chunk}..={last_chunk} starts past the {full_len}-byte entity"
                ))));
            }
            body = body.slice(range_start as usize..);
            detected_total = full_len;
        } else if let Some(start) = content_range.as_deref().and_then(parse_content_range_start)
            && start != range_start
        {
            return Err(CoreError::Playback(PlaybackError::StreamExpired(format!(
                "upstream window Content-Range starts at {start}, expected {range_start}"
            ))));
        }

        let final_total = if detected_total > 0 {
            detected_total
        } else {
            range_start + body.len() as u64
        };

        let mut out = Vec::with_capacity(count);
        let mut cursor = 0usize;
        for chunk_idx in first_chunk..=last_chunk {
            let chunk_start = chunk_idx * CHUNK_SIZE;
            let expected_len = if final_total > chunk_start {
                CHUNK_SIZE.min(final_total - chunk_start) as usize
            } else {
                CHUNK_SIZE as usize
            };
            if cursor + expected_len <= body.len() && expected_len > 0 {
                let slice = body[cursor..cursor + expected_len].to_vec();
                cursor += expected_len;
                if let Err(err) = state
                    .chunks
                    .write_chunk_async(video_id, itag, chunk_idx, slice.clone(), final_total)
                    .await
                {
                    log::debug!("non-fatal error: {err}");
                }
                out.push((chunk_idx, slice));
            } else {
                // Upstream capped range response shorter than window; fetch remaining chunks individually.
                let (bytes, _) =
                    fetch_chunk_with_403_recovery(state, video_id, itag, chunk_idx).await?;
                out.push((chunk_idx, bytes));
            }
        }
        return Ok(out);
    }

    Err(CoreError::Playback(PlaybackError::StreamExpired(format!(
        "failed to recover 403 for {video_id}"
    ))))
}

/// Fetches a 256 KB chunk from `ChunkCache` first; on cache miss collapses concurrent
/// callers through `ChunkCoalescer` into a single upstream fetch.
/// If upstream returns HTTP `403 Forbidden` (expired ~6h URL or Wi-Fi/5G IP handoff),
/// transparently invalidates cached stream metadata, re-resolves via `MusicProvider::resolve_stream`,
/// and retries.
async fn fetch_chunk_with_403_recovery(
    state: &ProxyState,
    video_id: &str,
    itag: u32,
    chunk_index: u64,
) -> CoreResult<(Vec<u8>, u64)> {
    // Tier 1 Cache Hit: instant offline replay (< 50ms) with SHA-256 verification.
    if let Ok(Some((bytes, total_len))) = state
        .chunks
        .read_chunk_async(video_id, itag, chunk_index)
        .await
    {
        return Ok((bytes, total_len));
    }

    let key = ChunkKey {
        video_id: video_id.to_owned(),
        itag,
        chunk_index,
    };

    state
        .coalescer
        .fetch_or_join(key, || async move {
            // Re-check cache inside single-flight leader in case another caller just committed.
            if let Ok(Some((bytes, total_len))) = state
                .chunks
                .read_chunk_async(video_id, itag, chunk_index)
                .await
            {
                return Ok((bytes, total_len));
            }

            for attempt in 0..2 {
                let info = {
                    let cached = state
                        .slots
                        .read()
                        .unwrap_or_else(|e| e.into_inner())
                        .get(video_id);
                    match cached {
                        Some(s) if attempt == 0 && s.itag == itag => s,
                        _ => {
                            let fresh = state.provider.resolve_stream(video_id).await?;
                            state
                                .slots
                                .write()
                                .unwrap_or_else(|e| e.into_inner())
                                .register(fresh.clone());
                            if fresh.itag != itag {
                                return Err(CoreError::Playback(PlaybackError::StreamExpired(
                                    format!(
                                        "re-resolved stream itag changed ({itag} -> {}); reload required",
                                        fresh.itag
                                    ),
                                )));
                            }
                            fresh
                        }
                    }
                };

                let range_start = chunk_index * CHUNK_SIZE;
                let range_end = if info.content_length > 0 {
                    (range_start + CHUNK_SIZE - 1).min(info.content_length.saturating_sub(1))
                } else {
                    range_start + CHUNK_SIZE - 1
                };

                let resp = state
                    .http
                    .get(&info.url)
                    .header(RANGE, format!("bytes={range_start}-{range_end}"))
                    .send()
                    .await
                    .map_err(|e| CoreError::Offline(format!("upstream fetch failed: {e}")))?;

                if resp.status() == reqwest::StatusCode::FORBIDDEN && attempt == 0 {
                    log::warn!(
                        "loopback proxy caught HTTP 403 mid-stream for {video_id} chunk {chunk_index}; invalidating cache and transparently re-resolving"
                    );
                    state
                        .slots
                        .write()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(video_id);
                    state.provider.invalidate_stream_cache(video_id);
                    continue;
                }

                if !resp.status().is_success() {
                    return Err(CoreError::Playback(PlaybackError::StreamExpired(format!(
                        "HTTP {} on chunk {chunk_index}",
                        resp.status()
                    ))));
                }

                let status = resp.status();
                let content_range = resp
                    .headers()
                    .get(CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                let mut detected_total = content_range
                    .as_deref()
                    .and_then(|s| s.rsplit_once('/'))
                    .and_then(|(_, tot)| tot.parse::<u64>().ok())
                    .unwrap_or(info.content_length);

                let mut bytes = resp
                    .bytes()
                    .await
                    .map_err(|e| CoreError::Offline(format!("body read failed: {e}")))?
                    .to_vec();

                if status == reqwest::StatusCode::OK {
                    // Upstream ignored Range and sent the whole entity. Slice
                    // out the requested window; never cache offset-0 bytes as
                    // a later chunk.
                    let full_len = bytes.len() as u64;
                    if range_start >= full_len {
                        return Err(CoreError::Playback(PlaybackError::StreamExpired(format!(
                            "upstream chunk {chunk_index} starts past the {full_len}-byte entity"
                        ))));
                    }
                    let slice_end = (range_end + 1).min(full_len) as usize;
                    bytes = bytes[range_start as usize..slice_end].to_vec();
                    detected_total = full_len;
                } else if let Some(start) =
                    content_range.as_deref().and_then(parse_content_range_start)
                    && start != range_start
                {
                    return Err(CoreError::Playback(PlaybackError::StreamExpired(format!(
                        "upstream Content-Range starts at {start}, expected {range_start}"
                    ))));
                }

                let expected_len = if detected_total > range_start {
                    CHUNK_SIZE.min(detected_total - range_start) as usize
                } else {
                    (range_end - range_start + 1) as usize
                };
                if bytes.is_empty() || bytes.len() != expected_len {
                    return Err(CoreError::Playback(PlaybackError::StreamExpired(format!(
                        "upstream chunk {chunk_index} returned {} bytes, expected {expected_len}",
                        bytes.len()
                    ))));
                }

                let final_total = if detected_total > 0 {
                    detected_total
                } else {
                    range_start + bytes.len() as u64
                };

                // Atomically persist chunk with SHA-256 integrity hash & LRU eviction off Tokio workers.
                if let Err(err) = state
                    .chunks
                    .write_chunk_async(video_id, itag, chunk_index, bytes.clone(), final_total)
                    .await {
                    log::debug!("non-fatal error: {err}");
                }

                return Ok((bytes, final_total));
            }

            Err(CoreError::Playback(PlaybackError::StreamExpired(format!(
                "failed to recover 403 for {video_id}"
            ))))
        })
        .await
}

async fn try_serve_offline_file(
    state: &Arc<ProxyState>,
    video_id: &str,
    range_header: Option<&str>,
    request_gen: Option<u64>,
    is_head: bool,
) -> Option<Response<ProxyBody>> {
    let offline = state.offline.as_ref()?;
    let rec = offline.get_completed_download(video_id).ok().flatten()?;
    let rel_path = rec.relative_path.as_deref()?;

    let Ok(path) = resolve_confined_path(&offline.downloads_root(), rel_path) else {
        log::warn!("offline file path rejected for {video_id}");
        if let Err(err) = offline.mark_download_failed(
            video_id,
            DownloadStatus::Failed,
            Some("offline file missing or truncated"),
            unix_secs(),
        ) {
            log::debug!("non-fatal error: {err}");
        }
        return None;
    };

    let Ok(mut file) = tokio::fs::File::open(&path).await else {
        log::warn!("offline file missing on disk for {video_id}; self-healing to fallback");
        if let Err(err) = offline.mark_download_failed(
            video_id,
            DownloadStatus::Failed,
            Some("offline file missing or truncated"),
            unix_secs(),
        ) {
            log::debug!("non-fatal error: {err}");
        }
        return None;
    };

    let file_len = file.metadata().await.map(|m| m.len()).unwrap_or(0);
    if file_len == 0 || (rec.total_bytes > 0 && file_len != rec.total_bytes) {
        log::warn!(
            "offline file truncated for {video_id} (disk={file_len}, expected={}); self-healing",
            rec.total_bytes
        );
        if let Err(err) = offline.mark_download_failed(
            video_id,
            DownloadStatus::Failed,
            Some("offline file missing or truncated"),
            unix_secs(),
        ) {
            log::debug!("non-fatal error: {err}");
        }
        return None;
    }

    let (req_start, req_end, is_partial) = match range_header {
        Some(hdr) => match parse_byte_range(hdr, file_len) {
            Some((s, e)) => (s, e, true),
            None => {
                return Some(
                    Response::builder()
                        .status(StatusCode::RANGE_NOT_SATISFIABLE)
                        .header(CONTENT_RANGE, format!("bytes */{file_len}"))
                        .body(ProxyBody::Full(Full::new(Bytes::new())))
                        .unwrap_or_else(|_| {
                            simple_proxy_response(
                                StatusCode::RANGE_NOT_SATISFIABLE,
                                "range not satisfiable",
                            )
                        }),
                );
            }
        },
        None => (0, file_len.saturating_sub(1), false),
    };

    // A same-size corruption must not reach the decoder: verify the vault
    // file against the hash recorded when the download completed. Only do it
    // for the first window (requests from byte 0): hashing the whole file on
    // every chunk range would make offline playback O(file) per request.
    if req_start == 0
        && !is_head
        && let Some(expected_sha) = rec.sha256_hex.as_deref()
    {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        let mut verify_buf = vec![0u8; CHUNK_SIZE as usize];
        let mut verified = 0u64;
        let mut read_failed = false;
        loop {
            match file.read(&mut verify_buf).await {
                Ok(0) => break,
                Ok(n) => {
                    hasher.update(&verify_buf[..n]);
                    verified += n as u64;
                }
                Err(_) => {
                    read_failed = true;
                    break;
                }
            }
        }
        let actual_sha = hex::encode(hasher.finalize());
        if read_failed || verified != file_len || actual_sha != expected_sha {
            log::warn!("offline file failed integrity check for {video_id}; self-healing");
            if let Err(err) = offline.mark_download_failed(
                video_id,
                DownloadStatus::Failed,
                Some("offline file failed integrity check"),
                unix_secs(),
            ) {
                log::debug!("non-fatal error: {err}");
            }
            return None;
        }
        if file.seek(std::io::SeekFrom::Start(0)).await.is_err() {
            return None;
        }
    }

    let total_to_read = req_end - req_start + 1;

    if is_head {
        let mut builder = Response::builder()
            .status(if is_partial {
                StatusCode::PARTIAL_CONTENT
            } else {
                StatusCode::OK
            })
            .header(CONTENT_TYPE, rec.mime_type)
            .header(ACCEPT_RANGES, "bytes")
            .header(CONTENT_LENGTH, total_to_read.to_string())
            .header("X-Resonance-Source", "offline-disk");
        if is_partial {
            builder = builder.header(
                CONTENT_RANGE,
                format!("bytes {req_start}-{req_end}/{file_len}"),
            );
        }
        return Some(
            builder
                .body(ProxyBody::Full(Full::new(Bytes::new())))
                .unwrap_or_else(|_| {
                    simple_proxy_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "invalid offline head headers",
                    )
                }),
        );
    }

    if file
        .seek(std::io::SeekFrom::Start(req_start))
        .await
        .is_err()
    {
        return None;
    }

    if let Some(g) = request_gen
        && g < state.active_generation.load(Ordering::SeqCst)
    {
        return Some(simple_proxy_response(
            StatusCode::CONFLICT,
            "cancelled: superseded track generation",
        ));
    }

    let mut builder = Response::builder()
        .header(CONTENT_TYPE, rec.mime_type)
        .header(ACCEPT_RANGES, "bytes")
        .header("X-Resonance-Source", "offline-disk");

    let first_chunk_len = (total_to_read as usize).min(CHUNK_SIZE as usize);
    let mut first_buf = vec![0u8; first_chunk_len];
    let n = match file.read(&mut first_buf).await {
        Ok(n) => n,
        Err(_) => return None,
    };
    first_buf.truncate(n);

    if n as u64 >= total_to_read || n == 0 {
        let actual_end = req_start + (first_buf.len() as u64).saturating_sub(1);
        builder = builder.header(CONTENT_LENGTH, first_buf.len().to_string());
        if is_partial || actual_end < file_len - 1 {
            builder = builder.status(StatusCode::PARTIAL_CONTENT).header(
                CONTENT_RANGE,
                format!("bytes {req_start}-{actual_end}/{file_len}"),
            );
        } else {
            builder = builder.status(StatusCode::OK);
        }
        return Some(
            builder
                .body(ProxyBody::Full(Full::new(Bytes::from(first_buf))))
                .unwrap_or_else(|_| {
                    simple_proxy_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "invalid proxy response headers",
                    )
                }),
        );
    }

    builder = builder.header(CONTENT_LENGTH, total_to_read.to_string());
    if is_partial || req_end < file_len - 1 {
        builder = builder.status(StatusCode::PARTIAL_CONTENT).header(
            CONTENT_RANGE,
            format!("bytes {req_start}-{req_end}/{file_len}"),
        );
    } else {
        builder = builder.status(StatusCode::OK);
    }

    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(STREAM_CHANNEL_CAPACITY);
    drop(tx.try_send(Ok(Bytes::from(first_buf))));
    let mut remaining = total_to_read.saturating_sub(n as u64);
    let stream_state = state.clone();
    tokio::spawn(async move {
        let mut buf = vec![0u8; CHUNK_SIZE as usize];
        while remaining > 0 {
            if let Some(g) = request_gen
                && g < stream_state.active_generation.load(Ordering::SeqCst)
            {
                if let Err(err) = tx
                    .send(Err(std::io::Error::new(
                        std::io::ErrorKind::Interrupted,
                        "cancelled: superseded track generation",
                    )))
                    .await
                {
                    log::debug!("non-fatal error: {err}");
                }
                break;
            }
            let to_read = (remaining as usize).min(buf.len());
            match file.read(&mut buf[..to_read]).await {
                Ok(0) => break,
                Ok(read_n) => {
                    remaining = remaining.saturating_sub(read_n as u64);
                    if tx
                        .send(Ok(Bytes::copy_from_slice(&buf[..read_n])))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Err(e) => {
                    drop(tx.send(Err(e)).await);
                    break;
                }
            }
        }
    });

    Some(
        builder
            .body(ProxyBody::Stream {
                rx,
                remaining: total_to_read,
            })
            .unwrap_or_else(|_| {
                simple_proxy_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "invalid proxy response headers",
                )
            }),
    )
}

fn simple_response(status: StatusCode, msg: &str) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Full::new(Bytes::from(msg.to_owned())))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::from(msg.to_owned()))))
}

fn simple_proxy_response(status: StatusCode, msg: &str) -> Response<ProxyBody> {
    simple_response(status, msg).map(ProxyBody::Full)
}
