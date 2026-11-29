//! Two-level Artwork Cache:
//! - L1: In-memory LRU (`lru::LruCache`)
//! - L2: Atomic disk LRU (150 MB cap) keyed by `SHA256(url + size)`

use std::fs;
use std::io::Write;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use lru::LruCache;
use resonance_contract::{CacheError, CoreError, CoreResult};
use sha2::{Digest, Sha256};

pub const DEFAULT_ARTWORK_DISK_CAP: u64 = 150 * 1024 * 1024; // 150 MB

pub struct ArtworkCache {
    dir: PathBuf,
    mem: Mutex<LruCache<String, Vec<u8>>>,
    max_disk_bytes: u64,
    http: reqwest::Client,
}

impl ArtworkCache {
    pub fn new(data_dir: &Path, mem_entries: usize, max_disk_bytes: u64) -> CoreResult<Self> {
        let dir = data_dir.join("artwork");
        fs::create_dir_all(&dir).map_err(|e| CoreError::Cache(CacheError::Io(e.to_string())))?;
        let cap = NonZeroUsize::new(mem_entries.max(16)).unwrap_or(NonZeroUsize::MIN);
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(4))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Ok(Self {
            dir,
            mem: Mutex::new(LruCache::new(cap)),
            max_disk_bytes,
            http,
        })
    }

    pub fn cache_key(url: &str, size: u32) -> String {
        let mut h = Sha256::new();
        h.update(url.as_bytes());
        h.update(b"::");
        h.update(size.to_string().as_bytes());
        hex::encode(h.finalize())
    }

    pub fn get(&self, url: &str, size: u32) -> Option<Vec<u8>> {
        let key = Self::cache_key(url, size);
        if let Some(bytes) = self
            .mem
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .cloned()
        {
            return Some(bytes);
        }
        let path = self.dir.join(format!("{key}.img"));
        if let Ok(bytes) = fs::read(&path) {
            if !bytes.is_empty() {
                self.mem
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .put(key, bytes.clone());
                return Some(bytes);
            }
            // Corrupt empty file -> self-heal.
            if let Err(err) = fs::remove_file(&path) {
                log::debug!("artwork cache failed to remove empty file: {err}");
            }
        }
        None
    }

    pub fn put(&self, url: &str, size: u32, bytes: Vec<u8>) -> CoreResult<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        let key = Self::cache_key(url, size);
        let path = self.dir.join(format!("{key}.img"));
        static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = self
            .dir
            .join(format!("{key}.img.{}.{seq}.tmp", std::process::id()));

        let write_res = (|| -> CoreResult<()> {
            let mut f = fs::File::create(&tmp)
                .map_err(|e| CoreError::Cache(CacheError::Io(e.to_string())))?;
            f.write_all(&bytes)
                .map_err(|e| CoreError::Cache(CacheError::Io(e.to_string())))?;
            f.sync_all()
                .map_err(|e| CoreError::Cache(CacheError::Io(e.to_string())))?;
            Ok(())
        })();
        if let Err(e) = write_res {
            if let Err(err) = fs::remove_file(&tmp) {
                log::debug!("artwork cache cleanup failed: {err}");
            }
            return Err(e);
        }
        if let Err(e) = fs::rename(&tmp, &path) {
            if let Err(err) = fs::remove_file(&tmp) {
                log::debug!("artwork cache cleanup failed: {err}");
            }
            return Err(CoreError::Cache(CacheError::Io(e.to_string())));
        }

        self.mem
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .put(key, bytes);
        self.evict_disk_if_needed();
        Ok(())
    }

    pub fn disk_usage_bytes(&self) -> u64 {
        fs::read_dir(&self.dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.metadata().ok().map(|m| m.len()))
            .sum()
    }

    pub fn clear(&self) -> CoreResult<()> {
        self.mem.lock().unwrap_or_else(|e| e.into_inner()).clear();
        if self.dir.exists() {
            if let Err(err) = fs::remove_dir_all(&self.dir) {
                log::debug!("artwork cache clear failed to remove dir: {err}");
            }
            fs::create_dir_all(&self.dir)
                .map_err(|e| CoreError::Cache(CacheError::Io(e.to_string())))?;
        }
        Ok(())
    }

    /// Resolves artwork bytes from L1/L2 cache (or fetches via pooled HTTPS with a tight timeout)
    /// and extracts a calibrated dual-accent [`crate::palette::AmbientPalette`] off-UI-thread
    /// without blocking Tokio async worker threads on disk I/O or image decoding.
    pub async fn extract_palette_for_url(
        self: &Arc<Self>,
        track_id: &str,
        url: &str,
    ) -> Option<crate::palette::AmbientPalette> {
        if crate::palette::has_extracted_palette(track_id) {
            return Some(crate::palette::palette_for_track(track_id, track_id));
        }

        if url.starts_with("data:image/svg+xml") {
            let tid = track_id.to_owned();
            let u = url.to_owned();
            return tokio::task::spawn_blocking(move || {
                crate::palette::extract_and_cache_from_svg_data_uri(&tid, &u)
            })
            .await
            .ok()
            .flatten();
        }

        const SAMPLE_SIZE: u32 = 160;
        let this = Arc::clone(self);
        let url_owned = url.to_owned();
        let tid_owned = track_id.to_owned();
        if let Some(palette) = tokio::task::spawn_blocking(move || {
            this.get(&url_owned, SAMPLE_SIZE).and_then(|cached| {
                crate::palette::extract_and_cache_from_image_bytes(&tid_owned, &cached)
            })
        })
        .await
        .ok()
        .flatten()
        {
            return Some(palette);
        }

        if !url.starts_with("https://") && !url.starts_with("http://") {
            return None;
        }

        let resp = self.http.get(url).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        if resp.content_length().is_some_and(|n| n > 3 * 1024 * 1024) {
            return None;
        }
        let bytes = resp.bytes().await.ok()?;
        if bytes.is_empty() || bytes.len() > 3 * 1024 * 1024 {
            return None;
        }
        let raw = bytes.to_vec();
        let this = Arc::clone(self);
        let url_owned = url.to_owned();
        let tid_owned = track_id.to_owned();
        tokio::task::spawn_blocking(move || {
            if let Err(err) = this.put(&url_owned, SAMPLE_SIZE, raw.clone()) {
                log::debug!("artwork cache put failed during palette fetch: {err}");
            }
            crate::palette::extract_and_cache_from_image_bytes(&tid_owned, &raw)
        })
        .await
        .ok()
        .flatten()
    }

    fn evict_disk_if_needed(&self) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        let mut files: Vec<(PathBuf, u64, std::time::SystemTime)> = entries
            .flatten()
            .filter_map(|e| {
                let meta = e.metadata().ok()?;
                let modified = meta.modified().ok()?;
                Some((e.path(), meta.len(), modified))
            })
            .collect();
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        if total <= self.max_disk_bytes {
            return;
        }
        files.sort_by_key(|f| f.2);
        for (path, len, _) in files {
            if total <= self.max_disk_bytes {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(len);
            }
        }
    }
}
