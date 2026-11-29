//! Offline Vault (downloads & pinned collections) and Local Media Library command handlers.

use std::sync::Arc;

use resonance_core::local_media::{scan_all_roots, scan_root};
use resonance_core::unix_secs;

use super::surface_error;
use crate::live_engine::{AppEngine, EngineCommand, LiveUpdate};

impl AppEngine {
    pub(in crate::live_engine) fn dispatch_vault(&self, cmd: EngineCommand) {
        let vault = self.vault.clone();
        let tx = self.tx.clone();
        match cmd {
            EngineCommand::EnqueueDownload(track) => {
                self.rt.spawn(async move {
                    if let Err(e) = vault.enqueue_track(track).await {
                        surface_error(&tx, "Download failed", &e);
                    }
                });
            }
            EngineCommand::PauseDownload(video_id) => {
                self.rt.spawn(async move {
                    if let Err(e) = vault.pause_track(&video_id).await {
                        surface_error(&tx, "Pause download failed", &e);
                    }
                });
            }
            EngineCommand::ResumeDownload(video_id) => {
                self.rt.spawn(async move {
                    if let Err(e) = vault.resume_track(&video_id).await {
                        surface_error(&tx, "Resume failed", &e);
                    }
                });
            }
            EngineCommand::CancelDownload(video_id) => {
                self.rt.spawn(async move {
                    if let Err(e) = vault.cancel_track(&video_id).await {
                        surface_error(&tx, "Cancel download failed", &e);
                    }
                });
            }
            EngineCommand::DeleteDownload(video_id) => {
                self.rt.spawn(async move {
                    if let Err(e) = vault.delete_track(&video_id).await {
                        surface_error(&tx, "Delete download failed", &e);
                    }
                });
            }
            EngineCommand::PinCollection {
                id,
                kind,
                title,
                subtitle,
                artwork_url,
                tracks,
            } => {
                self.rt.spawn(async move {
                    if let Err(e) = vault
                        .pin_collection(
                            &id,
                            kind,
                            &title,
                            subtitle.as_deref(),
                            artwork_url.as_deref(),
                            &tracks,
                        )
                        .await
                    {
                        surface_error(&tx, "Pin failed", &e);
                    } else if let Ok(list) = vault.list_pinned_collections() {
                        let _ignored = tx.send(LiveUpdate::PinnedCollectionsLoaded(list)).is_ok();
                    }
                });
            }
            EngineCommand::UnpinCollection(collection_id) => {
                self.rt.spawn(async move {
                    if let Err(e) = vault.unpin_collection(&collection_id) {
                        surface_error(&tx, "Unpin failed", &e);
                    }
                    if let Ok(list) = vault.list_pinned_collections() {
                        let _ignored = tx.send(LiveUpdate::PinnedCollectionsLoaded(list)).is_ok();
                    }
                });
            }
            _ => unreachable!("non-vault command routed to dispatch_vault"),
        }
    }

    pub(in crate::live_engine) fn dispatch_local_media(&self, cmd: EngineCommand) {
        let Some(store) = self.local_media.clone() else {
            let _ignored = self
                .tx
                .send(LiveUpdate::StatusBanner(
                    "Local music database unavailable".into(),
                ))
                .is_ok();
            return;
        };
        let artwork = Some(self.artwork.clone());
        let proxy_base = self.proxy_base_url.clone();
        let tx = self.tx.clone();
        match cmd {
            EngineCommand::LoadLocalMedia => {
                self.rt.spawn(async move {
                    let roots = store.list_roots().unwrap_or_default();
                    let tracks = store.list_tracks().unwrap_or_default();
                    let _ignored = tx
                        .send(LiveUpdate::LocalMediaLoaded { roots, tracks })
                        .is_ok();
                });
            }
            EngineCommand::AddLocalFolder(path) => {
                self.rt.spawn(async move {
                    match store.add_root(&path, unix_secs()) {
                        Ok(added) => {
                            let tx_prog = tx.clone();
                            let cb = Arc::new(move |prog| {
                                let _ignored = tx_prog
                                    .send(LiveUpdate::LocalScanProgressUpdated(prog))
                                    .is_ok();
                            });
                            let root_pb = std::path::PathBuf::from(&added.path);
                            if let Err(e) =
                                scan_root(store.clone(), artwork, root_pb, proxy_base, Some(cb))
                                    .await
                            {
                                surface_error(&tx, "Local folder scan error", &e);
                            }
                            let roots = store.list_roots().unwrap_or_default();
                            let tracks = store.list_tracks().unwrap_or_default();
                            let count = tracks.len();
                            let _ignored = tx
                                .send(LiveUpdate::LocalMediaLoaded { roots, tracks })
                                .is_ok();
                            let _ignored = tx
                                .send(LiveUpdate::StatusBanner(format!(
                                    "Indexed local folder ({count} total local tracks)"
                                )))
                                .is_ok();
                        }
                        Err(e) => surface_error(&tx, "Couldn't add folder", &e),
                    }
                });
            }
            EngineCommand::RemoveLocalFolder(root_path) => {
                self.rt.spawn(async move {
                    if let Err(e) = store.remove_root(&root_path) {
                        surface_error(&tx, "Remove local folder failed", &e);
                    }
                    let roots = store.list_roots().unwrap_or_default();
                    let tracks = store.list_tracks().unwrap_or_default();
                    let _ignored = tx
                        .send(LiveUpdate::LocalMediaLoaded { roots, tracks })
                        .is_ok();
                    let _ignored = tx
                        .send(LiveUpdate::StatusBanner(format!(
                            "Removed local folder: {root_path}"
                        )))
                        .is_ok();
                });
            }
            EngineCommand::RescanLocalMedia => {
                self.rt.spawn(async move {
                    let tx_prog = tx.clone();
                    let cb = Arc::new(move |prog| {
                        let _ignored = tx_prog
                            .send(LiveUpdate::LocalScanProgressUpdated(prog))
                            .is_ok();
                    });
                    match scan_all_roots(store.clone(), artwork, proxy_base, Some(cb)).await {
                        Ok(prog) => {
                            let roots = store.list_roots().unwrap_or_default();
                            let tracks = store.list_tracks().unwrap_or_default();
                            let _ignored = tx
                                .send(LiveUpdate::LocalMediaLoaded { roots, tracks })
                                .is_ok();
                            let _ignored = tx
                                .send(LiveUpdate::StatusBanner(format!(
                                    "Scanned local library: {} indexed, {} unchanged",
                                    prog.files_indexed, prog.files_skipped_unchanged
                                )))
                                .is_ok();
                        }
                        Err(e) => surface_error(&tx, "Local rescan failed", &e),
                    }
                });
            }
            _ => unreachable!("non-local-media command routed to dispatch_local_media"),
        }
    }
}
