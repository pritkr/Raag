//! Local-first SQLite repository for YouTube subscriptions, watch history,
//! per-video resume timestamps, and offline video downloads.

use std::sync::{Arc, Mutex};

use resonance_contract::{
    CacheError, CoreError, CoreResult, LocalSubscription, VideoDownloadRecord, VideoSummary,
    WatchHistoryItem,
};
use rusqlite::{Connection, OptionalExtension, params};

use crate::unix_secs;

#[derive(Clone)]
pub struct VideoStateRepo {
    conn: Arc<Mutex<Connection>>,
}

impl VideoStateRepo {
    pub(crate) fn new(conn: Arc<Mutex<Connection>>) -> Self {
        Self { conn }
    }

    pub fn subscribe(&self, sub: &LocalSubscription) -> CoreResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT INTO video_subscriptions (channel_id, name, avatar_url, subscriber_text, subscribed_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(channel_id) DO UPDATE SET
               name = excluded.name,
               avatar_url = excluded.avatar_url,
               subscriber_text = excluded.subscriber_text",
            params![
                sub.channel_id,
                sub.name,
                sub.avatar_url,
                sub.subscriber_text,
                sub.subscribed_at_unix_secs as i64
            ],
        )
        .map_err(|e| CoreError::Cache(CacheError::Sqlite(e.to_string())))?;
        Ok(())
    }

    pub fn unsubscribe(&self, channel_id: &str) -> CoreResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "DELETE FROM video_subscriptions WHERE channel_id = ?1",
            params![channel_id],
        )
        .map_err(|e| CoreError::Cache(CacheError::Sqlite(e.to_string())))?;
        Ok(())
    }

    pub fn is_subscribed(&self, channel_id: &str) -> CoreResult<bool> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let found: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM video_subscriptions WHERE channel_id = ?1 LIMIT 1",
                params![channel_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| CoreError::Cache(CacheError::Sqlite(e.to_string())))?;
        Ok(found.is_some())
    }

    pub fn list_subscriptions(&self) -> CoreResult<Vec<LocalSubscription>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn
            .prepare(
                "SELECT channel_id, name, avatar_url, subscriber_text, subscribed_at
                 FROM video_subscriptions
                 ORDER BY subscribed_at DESC, name ASC",
            )
            .map_err(|e| CoreError::Cache(CacheError::Sqlite(e.to_string())))?;
        let rows = stmt
            .query_map([], |r| {
                Ok(LocalSubscription {
                    channel_id: r.get(0)?,
                    name: r.get(1)?,
                    avatar_url: r.get(2)?,
                    subscriber_text: r.get(3)?,
                    subscribed_at_unix_secs: r.get::<_, i64>(4)? as u64,
                })
            })
            .map_err(|e| CoreError::Cache(CacheError::Sqlite(e.to_string())))?;

        let mut out = Vec::new();
        for row in rows.flatten() {
            out.push(row);
        }
        Ok(out)
    }

    pub fn save_watch_progress(
        &self,
        video: &VideoSummary,
        position_secs: u64,
        duration_secs: u64,
    ) -> CoreResult<()> {
        let mut stored_video = video.clone();
        stored_video.watch_progress_secs = position_secs;
        let json = serde_json::to_string(&stored_video)
            .map_err(|e| CoreError::Cache(CacheError::Io(e.to_string())))?;
        let now = unix_secs() as i64;
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT INTO video_watch_history (video_id, video_json, position_secs, duration_secs, watched_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(video_id) DO UPDATE SET
               video_json = excluded.video_json,
               position_secs = excluded.position_secs,
               duration_secs = excluded.duration_secs,
               watched_at = excluded.watched_at",
            params![
                video.id,
                json,
                position_secs as i64,
                duration_secs as i64,
                now
            ],
        )
        .map_err(|e| CoreError::Cache(CacheError::Sqlite(e.to_string())))?;
        Ok(())
    }

    pub fn get_resume_position_secs(&self, video_id: &str) -> CoreResult<Option<u64>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let pos: Option<i64> = conn
            .query_row(
                "SELECT position_secs FROM video_watch_history WHERE video_id = ?1",
                params![video_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| CoreError::Cache(CacheError::Sqlite(e.to_string())))?;
        Ok(pos.map(|v| v.max(0) as u64))
    }

    pub fn load_watch_history(&self, limit: usize) -> CoreResult<Vec<WatchHistoryItem>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn
            .prepare(
                "SELECT video_json, position_secs, duration_secs, watched_at
                 FROM video_watch_history
                 ORDER BY watched_at DESC
                 LIMIT ?1",
            )
            .map_err(|e| CoreError::Cache(CacheError::Sqlite(e.to_string())))?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)? as u64,
                    r.get::<_, i64>(2)? as u64,
                    r.get::<_, i64>(3)? as u64,
                ))
            })
            .map_err(|e| CoreError::Cache(CacheError::Sqlite(e.to_string())))?;

        let mut out = Vec::new();
        for (json, pos, dur, watched_at) in rows.flatten() {
            if let Ok(mut video) = serde_json::from_str::<VideoSummary>(&json) {
                video.watch_progress_secs = pos;
                out.push(WatchHistoryItem {
                    video,
                    position_secs: pos,
                    duration_secs: dur,
                    watched_at_unix_secs: watched_at,
                });
            }
        }
        Ok(out)
    }

    pub fn clear_watch_history(&self) -> CoreResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("DELETE FROM video_watch_history", [])
            .map_err(|e| CoreError::Cache(CacheError::Sqlite(e.to_string())))?;
        Ok(())
    }

    pub fn upsert_video_download(&self, rec: &VideoDownloadRecord) -> CoreResult<()> {
        let json = serde_json::to_string(rec)
            .map_err(|e| CoreError::Cache(CacheError::Io(e.to_string())))?;
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT INTO video_downloads (video_id, record_json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(video_id) DO UPDATE SET
               record_json = excluded.record_json,
               updated_at = excluded.updated_at",
            params![rec.video_id, json, rec.updated_at_unix_secs as i64],
        )
        .map_err(|e| CoreError::Cache(CacheError::Sqlite(e.to_string())))?;
        Ok(())
    }

    pub fn list_video_downloads(&self) -> CoreResult<Vec<VideoDownloadRecord>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn
            .prepare("SELECT record_json FROM video_downloads ORDER BY updated_at DESC")
            .map_err(|e| CoreError::Cache(CacheError::Sqlite(e.to_string())))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| CoreError::Cache(CacheError::Sqlite(e.to_string())))?;
        let mut out = Vec::new();
        for json in rows.flatten() {
            if let Ok(rec) = serde_json::from_str::<VideoDownloadRecord>(&json) {
                out.push(rec);
            }
        }
        Ok(out)
    }

    pub fn delete_video_download(&self, video_id: &str) -> CoreResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "DELETE FROM video_downloads WHERE video_id = ?1",
            params![video_id],
        )
        .map_err(|e| CoreError::Cache(CacheError::Sqlite(e.to_string())))?;
        Ok(())
    }
}
