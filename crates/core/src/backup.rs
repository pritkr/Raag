//! Cross-Device Local Backup & Restore (`LocalBackupV1`).
//!
//! Exports and restores user preferences (`SettingsV1`) and pinned collections
//! (`Vec<PinnedCollection>`) with SHA-256 integrity verification.
//!
//! Security invariant:
//! - Authentication cookies, TV OAuth refresh tokens, PO tokens, and third-party
//!   scrobbling tokens are NEVER included in `LocalBackupV1`.

use resonance_contract::SettingsV1;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::offline::PinnedCollection;
use crate::unix_secs;

pub const BACKUP_SCHEMA_VERSION: u32 = 1;
pub const MAX_BACKUP_PINNED_COLLECTIONS: usize = 500;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct LocalBackupPayload {
    schema_version: u32,
    exported_at_unix_secs: u64,
    app_version: String,
    settings: SettingsV1,
    pinned_collections: Vec<PinnedCollection>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalBackupV1 {
    pub schema_version: u32,
    pub exported_at_unix_secs: u64,
    pub app_version: String,
    pub settings: SettingsV1,
    pub pinned_collections: Vec<PinnedCollection>,
    pub sha256_hex: String,
}

fn compute_payload_sha256(payload: &LocalBackupPayload) -> Result<String, String> {
    let bytes = serde_json::to_vec(payload)
        .map_err(|e| format!("failed to serialize backup payload for digest: {e}"))?;
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    Ok(hex::encode(hasher.finalize()))
}

/// Serializes `settings` and `pinned_collections` into an integrity-checked JSON backup bundle.
pub fn export_backup_json(
    app_version: &str,
    settings: &SettingsV1,
    pinned_collections: &[PinnedCollection],
) -> Result<String, String> {
    let payload = LocalBackupPayload {
        schema_version: BACKUP_SCHEMA_VERSION,
        exported_at_unix_secs: unix_secs(),
        app_version: app_version.to_owned(),
        settings: settings.clone(),
        pinned_collections: pinned_collections
            .iter()
            .take(MAX_BACKUP_PINNED_COLLECTIONS)
            .cloned()
            .collect(),
    };
    let sha256_hex = compute_payload_sha256(&payload)?;
    let doc = LocalBackupV1 {
        schema_version: payload.schema_version,
        exported_at_unix_secs: payload.exported_at_unix_secs,
        app_version: payload.app_version,
        settings: payload.settings,
        pinned_collections: payload.pinned_collections,
        sha256_hex,
    };
    serde_json::to_string_pretty(&doc).map_err(|e| format!("failed to encode backup JSON: {e}"))
}

/// Parses and validates a [`LocalBackupV1`] JSON bundle, verifying schema version and SHA-256 digest.
pub fn import_backup_json(raw: &str) -> Result<LocalBackupV1, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("backup JSON is empty".to_owned());
    }
    let mut doc: LocalBackupV1 =
        serde_json::from_str(trimmed).map_err(|e| format!("invalid backup JSON: {e}"))?;
    if doc.schema_version != BACKUP_SCHEMA_VERSION {
        return Err(format!(
            "unsupported backup schema_version {} (expected {})",
            doc.schema_version, BACKUP_SCHEMA_VERSION
        ));
    }
    if doc.pinned_collections.len() > MAX_BACKUP_PINNED_COLLECTIONS {
        return Err(format!(
            "backup exceeds maximum of {MAX_BACKUP_PINNED_COLLECTIONS} pinned collections"
        ));
    }
    let payload = LocalBackupPayload {
        schema_version: doc.schema_version,
        exported_at_unix_secs: doc.exported_at_unix_secs,
        app_version: doc.app_version.clone(),
        settings: doc.settings.clone(),
        pinned_collections: doc.pinned_collections.clone(),
    };
    let expected = compute_payload_sha256(&payload)?;
    if !doc.sha256_hex.eq_ignore_ascii_case(&expected) {
        return Err("backup integrity check failed (SHA-256 mismatch)".to_owned());
    }
    // Sanitize numeric bounds on restore.
    doc.settings.playback_speed = doc.settings.playback_speed.clamp(0.5, 2.0);
    doc.settings.volume = doc.settings.volume.clamp(0.0, 1.0);
    doc.settings.lyrics_text_size_pct = doc.settings.lyrics_text_size_pct.clamp(75, 160);
    doc.settings.lyrics_offset_ms = doc.settings.lyrics_offset_ms.clamp(-5_000, 5_000);
    doc.settings.crossfade_ms = doc.settings.crossfade_ms.min(12_000);
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::offline::PinnedCollectionKind;

    #[test]
    fn backup_roundtrip_and_tamper_detection() {
        let settings = SettingsV1 {
            lyrics_offset_ms: -300,
            crossfade_ms: 4_000,
            ..Default::default()
        };
        let pinned = vec![PinnedCollection {
            id: "PL-test".to_owned(),
            kind: PinnedCollectionKind::Playlist,
            title: "Roadtrip".to_owned(),
            subtitle: None,
            artwork_url: None,
            pinned_at_unix_secs: 1_700_000_000,
            tracks: Vec::new(),
        }];

        let json_res = export_backup_json("0.1.0-beta.1", &settings, &pinned);
        assert!(json_res.is_ok());
        if let Ok(json) = json_res {
            assert!(!json.contains("SAPISID"));
            let restored_res = import_backup_json(&json);
            assert!(restored_res.is_ok());
            if let Ok(restored) = restored_res {
                assert_eq!(restored.settings.lyrics_offset_ms, -300);
                assert_eq!(restored.pinned_collections.len(), 1);
            }

            let tampered = json.replace("Roadtrip", "Tampered");
            assert!(import_backup_json(&tampered).is_err());
        }
    }
}
