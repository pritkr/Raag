//! Range-aware 256 KB fixed-size atomic audio chunk cache.
//!
//! Writes every chunk atomically (`.tmp` -> `fsync` -> `rename`), verifies SHA-256 on read
//! to self-heal corrupt files, and enforces a size-bounded LRU budget (default 1 GB).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use resonance_contract::{CacheError, CoreError, CoreResult};
use sha2::{Digest, Sha256};

use crate::cache::db::SqliteCacheStore;
use crate::unix_secs;

pub const CHUNK_SIZE: u64 = 256 * 1024;
pub const DEFAULT_MAX_AUDIO_CACHE_BYTES: u64 = 1024 * 1024 * 1024; // 1 GB

pub struct ChunkCache {
    root: PathBuf,
    db: Arc<SqliteCacheStore>,
    max_bytes: u64,
}

impl ChunkCache {
    pub fn new(data_dir: &Path, db: Arc<SqliteCacheStore>, max_bytes: u64) -> CoreResult<Self> {
        let root = data_dir.join("audio_chunks");
        fs::create_dir_all(&root).map_err(|e| CoreError::Cache(CacheError::Io(e.to_string())))?;
        Ok(Self {
            root,
            db,
            max_bytes,
        })
    }

    pub fn chunk_path(&self, video_id: &str, itag: u32, chunk_index: u64) -> PathBuf {
        let safe_id: String = video_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        self.root
            .join(format!("{safe_id}_{itag}"))
            .join(format!("chunk_{chunk_index:06}.bin"))
    }

    pub fn known_total_len(&self, video_id: &str, itag: u32) -> CoreResult<Option<u64>> {
        self.db.transient().known_total_len(video_id, itag)
    }

    /// True when every chunk in the inclusive range has cache metadata.
    /// Used to refuse a full-length response that cannot be fully delivered.
    pub fn has_chunk_range(&self, video_id: &str, itag: u32, first: u64, last: u64) -> bool {
        let now = unix_secs();
        (first..=last).all(|idx| {
            self.db
                .transient()
                .get_chunk_meta(video_id, itag, idx, now)
                .ok()
                .flatten()
                .is_some()
        })
    }

    /// Reads a cached 256 KB chunk if present and intact.
    /// If the file on disk is truncated or fails SHA-256 verification, it self-heals by
    /// removing the corrupt file + DB row and returning `Ok(None)` so the proxy refetches it.
    pub fn read_chunk(
        &self,
        video_id: &str,
        itag: u32,
        chunk_index: u64,
    ) -> CoreResult<Option<(Vec<u8>, u64)>> {
        let now = unix_secs();
        let Some((expected_len, total_len, expected_sha)) =
            self.db
                .transient()
                .get_chunk_meta(video_id, itag, chunk_index, now)?
        else {
            return Ok(None);
        };

        let path = self.chunk_path(video_id, itag, chunk_index);
        let Ok(bytes) = fs::read(&path) else {
            if let Err(err) = self
                .db
                .transient()
                .delete_chunk_meta(video_id, itag, chunk_index)
            {
                log::warn!(
                    "failed to prune missing chunk metadata ({video_id}:{itag}:{chunk_index}): {err}"
                );
            }
            return Ok(None);
        };

        let actual_sha = hex::encode(Sha256::digest(&bytes));
        if (bytes.len() as u64) != expected_len || actual_sha != expected_sha {
            log::warn!(
                "corrupt chunk detected ({video_id} itag={itag} idx={chunk_index}); self-healing"
            );
            if let Err(err) = fs::remove_file(&path) {
                log::warn!("failed to remove corrupt chunk file: {err}");
            }
            if let Err(err) = self
                .db
                .transient()
                .delete_chunk_meta(video_id, itag, chunk_index)
            {
                log::warn!("failed to delete corrupt chunk metadata: {err}");
            }
            return Ok(None);
        }

        Ok(Some((bytes, total_len)))
    }

    /// Atomically persists a chunk via unique `.tmp` -> `fsync` -> `rename` and enforces LRU eviction.
    pub fn write_chunk(
        &self,
        video_id: &str,
        itag: u32,
        chunk_index: u64,
        data: &[u8],
        total_len: u64,
    ) -> CoreResult<()> {
        static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = self.chunk_path(video_id, itag, chunk_index);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| CoreError::Cache(CacheError::Io(e.to_string())))?;
        }

        let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("chunk.bin");
        let tmp = path.with_file_name(format!("{file_name}.{}.{seq}.tmp", std::process::id()));
        let write_res = (|| -> CoreResult<()> {
            let mut f = fs::File::create(&tmp)
                .map_err(|e| CoreError::Cache(CacheError::Io(e.to_string())))?;
            f.write_all(data)
                .map_err(|e| CoreError::Cache(CacheError::Io(e.to_string())))?;
            f.sync_all()
                .map_err(|e| CoreError::Cache(CacheError::Io(e.to_string())))?;
            Ok(())
        })();
        if let Err(e) = write_res {
            if let Err(err) = fs::remove_file(&tmp) {
                log::debug!("chunk cache cleanup failed: {err}");
            }
            return Err(e);
        }
        if let Err(e) = fs::rename(&tmp, &path) {
            if let Err(err) = fs::remove_file(&tmp) {
                log::debug!("chunk cache cleanup failed: {err}");
            }
            return Err(CoreError::Cache(CacheError::Io(e.to_string())));
        }

        let sha_hex = hex::encode(Sha256::digest(data));
        self.db.transient().record_chunk_meta(
            video_id,
            itag,
            chunk_index,
            data.len() as u64,
            total_len,
            &sha_hex,
            unix_secs(),
        )?;

        self.evict_if_needed()?;
        Ok(())
    }

    /// Offloads blocking disk + SQLite chunk writes onto Tokio's blocking pool so
    /// async streaming worker threads are never starved by `fsync`.
    pub async fn write_chunk_async(
        self: &Arc<Self>,
        video_id: impl AsRef<str>,
        itag: u32,
        chunk_index: u64,
        data: Vec<u8>,
        total_len: u64,
    ) -> CoreResult<()> {
        let this = Arc::clone(self);
        let video_id = video_id.as_ref().to_owned();
        tokio::task::spawn_blocking(move || {
            this.write_chunk(&video_id, itag, chunk_index, &data, total_len)
        })
        .await
        .map_err(|e| CoreError::Cache(CacheError::Io(format!("chunk write join error: {e}"))))?
    }

    /// Offloads blocking disk + SHA-256 verification chunk reads onto Tokio's blocking pool.
    pub async fn read_chunk_async(
        self: &Arc<Self>,
        video_id: impl AsRef<str>,
        itag: u32,
        chunk_index: u64,
    ) -> CoreResult<Option<(Vec<u8>, u64)>> {
        let this = Arc::clone(self);
        let video_id = video_id.as_ref().to_owned();
        tokio::task::spawn_blocking(move || this.read_chunk(&video_id, itag, chunk_index))
            .await
            .map_err(|e| CoreError::Cache(CacheError::Io(format!("chunk read join error: {e}"))))?
    }

    pub fn evict_if_needed(&self) -> CoreResult<usize> {
        let victims = self.db.transient().lru_chunks_over_limit(self.max_bytes)?;
        let count = victims.len();
        for (vid, itag, idx) in victims {
            let path = self.chunk_path(&vid, itag, idx);
            if let Err(err) = fs::remove_file(&path)
                && err.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("failed to evict chunk file ({vid}:{itag}:{idx}): {err}");
            }
            if let Err(err) = self.db.transient().delete_chunk_meta(&vid, itag, idx) {
                log::warn!("failed to delete evicted chunk metadata ({vid}:{itag}:{idx}): {err}");
            }
        }
        Ok(count)
    }

    pub fn clear_all(&self) -> CoreResult<()> {
        if self.root.exists() {
            if let Err(err) = fs::remove_dir_all(&self.root) {
                log::warn!("failed to remove chunk cache directory: {err}");
            }
            fs::create_dir_all(&self.root)
                .map_err(|e| CoreError::Cache(CacheError::Io(e.to_string())))?;
        }
        self.db.transient().clear_audio_chunk_rows()
    }
}
