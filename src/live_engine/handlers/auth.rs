//! Auth (Cookies, TV OAuth with encrypted persistence, Android WebView), Remote Config,
//! Cache, Settings, Integrations (Stream Deck / Discord / Scrobbling), and Mutations.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use resonance_contract::{
    AppEvent, AuthSession, CacheStore, LIBRARY_SNAPSHOT_METADATA_KEY, LibrarySnapshot,
    MutationCommand, PlaylistEditOp,
};
use resonance_core::auth_flows::{
    TvOAuthClient, TvOAuthConfig, TvOAuthTokenManager, redact_oauth_secrets,
};
use resonance_core::innertube::auth::EncryptedSecretFile;
use resonance_core::playback::PlaybackController;

use super::surface_error;
use crate::live_engine::boot::{TV_OAUTH_KEY_FILE, TV_OAUTH_TOKEN_FILE};
use crate::live_engine::{AppEngine, EngineCommand, LiveUpdate};
use crate::platform::platform_auth_status;

impl AppEngine {
    pub(in crate::live_engine) fn dispatch_account_and_system(&self, cmd: EngineCommand) {
        match cmd {
            EngineCommand::SignIn(cookie_header) => {
                let provider = self.provider.clone();
                let tx = self.tx.clone();
                let bus = self.bus.clone();
                let auth_gen = self.auth_generation.clone();
                let my_gen = auth_gen.fetch_add(1, Ordering::SeqCst) + 1;
                self.rt.spawn(async move {
                    let session = AuthSession {
                        cookie_header,
                        auth_user: 0,
                        page_id: None,
                        visitor_data: provider.current_visitor_data(),
                        account_name: None,
                        is_premium: false,
                    };
                    match provider.sync_session(Some(&session)).await {
                        Ok(()) => {
                            if auth_gen.load(Ordering::SeqCst) != my_gen {
                                return;
                            }
                            let mut probed_name = None;
                            if let Ok(Some(profile)) = provider.probe_account_profile().await {
                                if auth_gen.load(Ordering::SeqCst) != my_gen {
                                    return;
                                }
                                if !profile.account_name.is_empty() {
                                    probed_name = Some(profile.account_name.clone());
                                }
                                let _ignored = tx
                                    .send(LiveUpdate::AccountProfileUpdated(Some(profile)))
                                    .is_ok();
                            }
                            if auth_gen.load(Ordering::SeqCst) != my_gen {
                                return;
                            }
                            bus.publish(AppEvent::AuthStateChanged {
                                signed_in: true,
                                account_name: probed_name,
                            });
                            let status = platform_auth_status(provider.current_session().as_ref());
                            let _ignored = tx.send(LiveUpdate::AuthStatus(status)).is_ok();
                            let _ignored = tx
                                .send(LiveUpdate::PoTokenDiagnostics(
                                    provider.po_token_diagnostics(),
                                ))
                                .is_ok();
                            let _ignored = tx
                                .send(LiveUpdate::AuthUpdated {
                                    signed_in: true,
                                    banner: "Signed in securely (stored in OS Keystore)".into(),
                                })
                                .is_ok();
                            let snap = provider.refresh_and_cache_library_snapshot().await;
                            if auth_gen.load(Ordering::SeqCst) == my_gen {
                                let _ignored = tx.send(LiveUpdate::LibraryLoaded(snap)).is_ok();
                            }
                        }
                        Err(e) => {
                            if auth_gen.load(Ordering::SeqCst) == my_gen {
                                surface_error(&tx, "Sign-in failed", &e);
                            }
                        }
                    }
                });
            }
            EngineCommand::SignOut => {
                let provider = self.provider.clone();
                let cache = self.cache.clone();
                let tx = self.tx.clone();
                let bus = self.bus.clone();
                let auth_gen = self.auth_generation.clone();
                let explicit_sign_out_pending = self.explicit_sign_out_pending.clone();
                let tv_oauth_manager = self.tv_oauth_manager.clone();
                let data_dir = self.data_dir.clone();
                let my_gen = auth_gen.fetch_add(1, Ordering::SeqCst) + 1;
                self.rt.spawn(async move {
                    if let Err(e) = provider.sync_session(None).await {
                        log::warn!("session clear warning during sign-out: {e}");
                    }
                    if let Ok(mut guard) = tv_oauth_manager.lock() {
                        *guard = None;
                    }
                    let tv_vault =
                        EncryptedSecretFile::new(&data_dir, TV_OAUTH_TOKEN_FILE, TV_OAUTH_KEY_FILE);
                    if let Err(err) = tv_vault.clear() {
                        log::debug!("non-fatal error: {err}");
                    }

                    if auth_gen.load(Ordering::SeqCst) != my_gen {
                        return;
                    }
                    if let Err(err) = cache.evict_metadata(LIBRARY_SNAPSHOT_METADATA_KEY) {
                        log::debug!("non-fatal error: {err}");
                    }
                    explicit_sign_out_pending.fetch_add(1, Ordering::SeqCst);
                    bus.publish(AppEvent::AuthStateChanged {
                        signed_in: false,
                        account_name: None,
                    });
                    let status = platform_auth_status(provider.current_session().as_ref());
                    let _ignored = tx.send(LiveUpdate::AccountProfileUpdated(None)).is_ok();
                    let _ignored = tx.send(LiveUpdate::AuthStatus(status)).is_ok();
                    let _ignored = tx
                        .send(LiveUpdate::PoTokenDiagnostics(
                            provider.po_token_diagnostics(),
                        ))
                        .is_ok();
                    let _ignored = tx
                        .send(LiveUpdate::AuthUpdated {
                            signed_in: false,
                            banner: "Signed out — running in anonymous mode".into(),
                        })
                        .is_ok();
                    let _ignored = tx
                        .send(LiveUpdate::LibraryLoaded(LibrarySnapshot::default()))
                        .is_ok();
                });
            }
            EngineCommand::StartTvOAuth => {
                let tx = self.tx.clone();
                let cancel_slot = self.tv_oauth_cancel.clone();
                let manager_slot = self.tv_oauth_manager.clone();
                let data_dir = self.data_dir.clone();
                // Cancel any previously active device-code poll before starting a new one.
                let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
                {
                    let mut guard = cancel_slot.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(prev) = guard.replace(cancel_tx) {
                        let _ignored = prev.send(true).is_ok();
                    }
                }
                self.rt.spawn(async move {
                    let client = match TvOAuthClient::new(TvOAuthConfig::from_env_or_default()) {
                        Ok(c) => c,
                        Err(err) => {
                            let _ignored = tx.send(LiveUpdate::TvOAuthCompleted {
                                ok: false,
                                message: format!(
                                    "TV OAuth client init failed: {}",
                                    redact_oauth_secrets(&err.to_string())
                                ),
                            }).is_ok();
                            return;
                        }
                    };
                    let _ignored = tx.send(LiveUpdate::TvOAuthStatus(
                        "Contacting Google OAuth device endpoint…".into(),
                    )).is_ok();
                    match client.request_device_code().await {
                        Ok(dc) => {
                            let _ignored = tx.send(LiveUpdate::TvOAuthDeviceCode {
                                user_code: dc.user_code.clone(),
                                verification_url: dc.verification_url.clone(),
                                expires_in_secs: dc.expires_in,
                            }).is_ok();
                            let _ignored = tx.send(LiveUpdate::TvOAuthStatus(
                                "Waiting for approval at google.com/device…".into(),
                            )).is_ok();
                            match client
                                .poll_for_token(
                                    &dc.device_code,
                                    dc.interval,
                                    dc.expires_in,
                                    cancel_rx,
                                )
                                .await
                            {
                                Ok(tokens) => {
                                    // Persist tokens encrypted at rest (0600) and retain active
                                    // single-flight token manager instead of discarding them.
                                    let persisted_ok = serde_json::to_vec(&tokens)
                                        .ok()
                                        .and_then(|bytes| {
                                            let vault = EncryptedSecretFile::new(
                                                &data_dir,
                                                TV_OAUTH_TOKEN_FILE,
                                                TV_OAUTH_KEY_FILE,
                                            );
                                            vault.save_bytes(&bytes).ok()
                                        })
                                        .is_some();

                                    let manager = Arc::new(TvOAuthTokenManager::new(client, tokens));
                                    {
                                        let mut guard =
                                            manager_slot.lock().unwrap_or_else(|e| e.into_inner());
                                        *guard = Some(manager);
                                    }

                                    let msg = if persisted_ok {
                                        "Google TV device authorization saved securely. For full YouTube Music library sync, also paste browser cookies if prompted."
                                    } else {
                                        "Google TV device authorization approved for this session (could not persist to disk)."
                                    };
                                    let _ignored = tx.send(LiveUpdate::TvOAuthCompleted {
                                        ok: true,
                                        message: msg.into(),
                                    }).is_ok();
                                }
                                Err(err) => {
                                    let msg = redact_oauth_secrets(&err.to_string());
                                    let _ignored = tx.send(LiveUpdate::TvOAuthCompleted {
                                        ok: false,
                                        message: format!("TV OAuth ended: {msg}"),
                                    }).is_ok();
                                }
                            }
                        }
                        Err(err) => {
                            let _ignored = tx.send(LiveUpdate::TvOAuthCompleted {
                                ok: false,
                                message: format!(
                                    "Device code request failed: {}",
                                    redact_oauth_secrets(&err.to_string())
                                ),
                            }).is_ok();
                        }
                    }
                    let mut guard = cancel_slot.lock().unwrap_or_else(|e| e.into_inner());
                    guard.take();
                });
            }
            EngineCommand::CancelTvOAuth => {
                let mut guard = self
                    .tv_oauth_cancel
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if let Some(cancel_tx) = guard.take() {
                    let _ignored = cancel_tx.send(true).is_ok();
                }
            }
            EngineCommand::LaunchAndroidWebViewSignIn => {
                #[cfg(target_os = "android")]
                {
                    let _ = self.android_bridge.launch_sign_in_webview();
                    let _ignored = self
                        .tx
                        .send(LiveUpdate::StatusBanner(
                            "Opened YouTube Music sign-in WebView".into(),
                        ))
                        .is_ok();
                }
                #[cfg(not(target_os = "android"))]
                {
                    let _ignored = self.tx.send(LiveUpdate::StatusBanner(
                        "Embedded WebView sign-in is Android-only — use TV OAuth or Paste Cookies on desktop".into(),
                    )).is_ok();
                }
            }
            EngineCommand::RefreshRemoteConfig => {
                let rc = self.remote_config.clone();
                let provider = self.provider.clone();
                let tx = self.tx.clone();
                self.rt.spawn(async move {
                    match rc.sync_client_matrix(true).await {
                        Ok(Some(matrix)) => provider.update_client_matrix(matrix),
                        Ok(None) => {}
                        Err(e) => surface_error(&tx, "Remote config sync warning", &e),
                    }
                    if let Err(err) = rc.sync_solver_manifest(true).await {
                        log::debug!("non-fatal error: {err}");
                    }
                    provider.warm_player_solver().await;
                    let _ignored = tx
                        .send(LiveUpdate::RemoteConfigUpdated(rc.status()))
                        .is_ok();
                });
            }
            EngineCommand::RefreshPoToken => {
                let provider = self.provider.clone();
                let tx = self.tx.clone();
                self.rt.spawn(async move {
                    let _ignored = tx
                        .send(LiveUpdate::StatusBanner(
                            "Refreshing stream attestation token…".into(),
                        ))
                        .is_ok();
                    match provider.refresh_po_token().await {
                        Ok(diag) => {
                            let active = diag.active_provider.clone();
                            let _ignored = tx.send(LiveUpdate::PoTokenDiagnostics(diag)).is_ok();
                            let _ignored = tx
                                .send(LiveUpdate::StatusBanner(format!(
                                    "Stream attestation token refreshed ({active})"
                                )))
                                .is_ok();
                        }
                        Err(e) => {
                            let _ignored = tx
                                .send(LiveUpdate::PoTokenDiagnostics(
                                    provider.po_token_diagnostics(),
                                ))
                                .is_ok();
                            surface_error(&tx, "PO token refresh unavailable", &e);
                        }
                    }
                });
            }
            EngineCommand::ClearCaches => {
                let cache = self.cache.clone();
                let chunks = self.chunks.clone();
                let tx = self.tx.clone();
                self.rt.spawn(async move {
                    if let Err(e) = chunks.clear_all() {
                        surface_error(&tx, "Audio chunk cache clear failed", &e);
                    }
                    if let Err(e) = cache.clear_all_caches() {
                        surface_error(&tx, "Metadata cache clear failed", &e);
                    }
                    let stats = cache.stats().unwrap_or_default();
                    let _ignored = tx.send(LiveUpdate::CacheStatsUpdated(stats)).is_ok();
                });
            }
            EngineCommand::PersistSettings {
                settings,
                immediate,
            } => {
                if self.settings_tx.send((settings, immediate)).is_err() {
                    log::warn!("settings persister channel closed");
                }
            }
            EngineCommand::SetAtrSync(enabled) => {
                self.atr_enabled.store(enabled, Ordering::SeqCst);
            }
            EngineCommand::SyncIntegrations(cfg) => {
                let enable_bridge = cfg.stream_deck_enabled;
                self.integrations.update_config(cfg);

                // Manage localhost-only Stream Deck HTTP bridge (127.0.0.1:28491).
                let mut guard = self
                    .stream_deck_stop
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if !enable_bridge {
                    if let Some(stop_tx) = guard.take() {
                        let _ignored = stop_tx.send(true).is_ok();
                    }
                } else if guard.is_none() {
                    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
                    *guard = Some(stop_tx);
                    let controller = self.controller.clone();
                    let integrations = self.integrations.clone();
                    self.rt.spawn(async move {
                        run_stream_deck_bridge(controller, integrations, stop_rx).await;
                    });
                }
                drop(guard);

                // Immediately push Now Playing state so newly enabled Discord RPC / ListenBrainz / Last.fm reflects the active track.
                let controller = self.controller.clone();
                let integrations = self.integrations.clone();
                self.rt.spawn(async move {
                    let snap = controller.snapshot().await;
                    if let Some(track) = snap.current_track {
                        integrations
                            .notify_now_playing(&track, snap.position_ms, snap.state.is_playing())
                            .await;
                    }
                });
            }
            EngineCommand::SetLike { video_id, action } => {
                self.enqueue_mutation(MutationCommand::SetLike { video_id, action });
            }
            EngineCommand::EditPlaylist { playlist_id, op } => {
                self.enqueue_mutation(MutationCommand::EditPlaylist { playlist_id, op });
            }
            EngineCommand::CreatePlaylist {
                local_temp_id,
                title,
                description,
                privacy,
                initial_video_ids,
            } => {
                self.enqueue_mutation(MutationCommand::CreatePlaylist {
                    local_temp_id,
                    title,
                    description,
                    privacy,
                    initial_video_ids,
                });
            }
            EngineCommand::RenamePlaylist {
                playlist_id,
                new_title,
            } => {
                self.enqueue_mutation(MutationCommand::EditPlaylist {
                    playlist_id,
                    op: PlaylistEditOp::Rename {
                        title: new_title,
                        description: None,
                    },
                });
            }
            EngineCommand::DeletePlaylist { playlist_id } => {
                self.enqueue_mutation(MutationCommand::DeletePlaylist { playlist_id });
            }
            EngineCommand::ReportAtr(report) => {
                self.enqueue_mutation(MutationCommand::ReportAtr(report));
            }
            _ => unreachable!("non-account command routed to dispatch_account_and_system"),
        }
    }

    fn enqueue_mutation(&self, cmd: MutationCommand) {
        if let Err(e) = self.mutations.enqueue(cmd.clone()) {
            let _ignored = self
                .tx
                .send(LiveUpdate::MutationFailed {
                    command: cmd,
                    reason: e.to_string(),
                })
                .is_ok();
        }
    }
}

/// Localhost-only HTTP bridge (`127.0.0.1:28491`) for Elgato Stream Deck & local media controllers.
async fn run_stream_deck_bridge(
    controller: Arc<PlaybackController>,
    integrations: Arc<resonance_core::integrations::IntegrationsService>,
    mut stop_rx: tokio::sync::watch::Receiver<bool>,
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let Ok(listener) = TcpListener::bind("127.0.0.1:28491").await else {
        log::warn!("Stream Deck bridge could not bind 127.0.0.1:28491 (port already in use)");
        return;
    };

    loop {
        tokio::select! {
            _ = stop_rx.changed() => {
                if *stop_rx.borrow() {
                    break;
                }
            }
            accept = listener.accept() => {
                let Ok((mut stream, _addr)) = accept else {
                    continue;
                };
                let ctrl = controller.clone();
                let svc = integrations.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = match stream.read(&mut buf).await {
                        Ok(n) if n > 0 => n,
                        _ => return,
                    };
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or("GET");
                    let path = parts.next().unwrap_or("/");

                    let (status_line, body) = match (method, path) {
                        ("POST", "/play-pause") => {
                            if let Err(err) = ctrl.toggle_play_pause().await {
                                log::debug!("non-fatal error: {err}");
                            }
                            ("HTTP/1.1 200 OK", serde_json::json!({"ok": true, "action": "play-pause"}).to_string())
                        }
                        ("POST", "/next") => {
                            if let Err(err) = ctrl.next().await {
                                log::debug!("non-fatal error: {err}");
                            }
                            ("HTTP/1.1 200 OK", serde_json::json!({"ok": true, "action": "next"}).to_string())
                        }
                        ("POST", "/previous") => {
                            if let Err(err) = ctrl.previous().await {
                                log::debug!("non-fatal error: {err}");
                            }
                            ("HTTP/1.1 200 OK", serde_json::json!({"ok": true, "action": "previous"}).to_string())
                        }
                        ("GET", "/status") | ("GET", "/") => {
                            let snap = ctrl.snapshot().await;
                            let status = svc.status_snapshot();
                            let track_json = snap.current_track.as_ref().map(|t| serde_json::json!({
                                "id": t.id,
                                "title": t.title,
                                "artist": t.artist_display(),
                                "duration_ms": t.duration_ms,
                            }));
                            ("HTTP/1.1 200 OK", serde_json::json!({
                                "playing": snap.state.is_playing(),
                                "position_ms": snap.position_ms,
                                "duration_ms": snap.duration_ms,
                                "volume": snap.volume,
                                "track": track_json,
                                "integrations": status,
                            }).to_string())
                        }
                        _ => {
                            ("HTTP/1.1 404 Not Found", serde_json::json!({"error": "unknown endpoint"}).to_string())
                        }
                    };

                    let response = format!(
                        "{status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    if let Err(err) = stream.write_all(response.as_bytes()).await {
                        log::debug!("non-fatal error: {err}");
                    }
                });
            }
        }
    }
}
