//! Listen Together Rooms, LAN Casting, and Signed Auto-Updater command handlers.

use std::time::Duration;

use resonance_contract::{
    AppEvent, ArtistRef, AuthoritativePlaybackState, CastSessionState, NowPlayingMetadata,
    QueuePermission, RoomRole, RoomTrackRef, RoomWireMessage, Track, UpdatePhase,
};
use resonance_core::casting::CastDiscoveryService;
use resonance_core::rooms::RoomController;
use resonance_core::rooms::drift::ThreeZoneDriftAction;
use resonance_core::unix_secs;

use super::surface_error;
use crate::live_engine::{AppEngine, EngineCommand, LiveUpdate, RoomTaskCmd};

enum RoomSessionInit {
    Create {
        relay_url: String,
        display_name: String,
        queue_permission: QueuePermission,
    },
    Join {
        relay_url: String,
        room_code: String,
        display_name: String,
    },
}

impl AppEngine {
    pub(in crate::live_engine) fn dispatch_rooms(&self, cmd: EngineCommand) {
        match cmd {
            EngineCommand::CreateRoom {
                relay_url,
                display_name,
                queue_permission,
            } => {
                self.spawn_room_session(RoomSessionInit::Create {
                    relay_url,
                    display_name,
                    queue_permission,
                });
            }
            EngineCommand::JoinRoom {
                relay_url,
                room_code,
                display_name,
            } => {
                self.spawn_room_session(RoomSessionInit::Join {
                    relay_url,
                    room_code,
                    display_name,
                });
            }
            EngineCommand::LeaveRoom => {
                let mut guard = self.room_tx.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(tx) = guard.take() {
                    let _ = tx.send(RoomTaskCmd::Leave);
                }
                let _ = self.tx.send(LiveUpdate::RoomSnapshotUpdated(None));
            }
            EngineCommand::VoteSkipRoom => {
                self.send_room_cmd(RoomTaskCmd::VoteSkip);
            }
            EngineCommand::SendRoomReaction(emoji) => {
                self.send_room_cmd(RoomTaskCmd::SendReaction(emoji));
            }
            EngineCommand::KickRoomParticipant(peer_id) => {
                self.send_room_cmd(RoomTaskCmd::KickParticipant(peer_id));
            }
            EngineCommand::TransferRoomHost(peer_id) => {
                self.send_room_cmd(RoomTaskCmd::TransferHost(peer_id));
            }
            _ => unreachable!("non-room command routed to dispatch_rooms"),
        }
    }

    fn send_room_cmd(&self, cmd: RoomTaskCmd) {
        let guard = self.room_tx.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tx) = guard.as_ref() {
            let _ = tx.send(cmd);
        }
    }

    fn spawn_room_session(&self, init: RoomSessionInit) {
        {
            let mut guard = self.room_tx.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(prev) = guard.take() {
                let _ = prev.send(RoomTaskCmd::Leave);
            }
            let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel::<RoomTaskCmd>();
            *guard = Some(cmd_tx);
            drop(guard);

            let ui_tx = self.tx.clone();
            let controller = self.controller.clone();
            let bus = self.bus.clone();
            let room_tx_slot = self.room_tx.clone();

            self.rt.spawn(async move {
                let mut room = match init {
                    RoomSessionInit::Create {
                        relay_url,
                        display_name,
                        queue_permission,
                    } => match RoomController::create_room(
                        &relay_url,
                        &display_name,
                        queue_permission,
                    )
                    .await
                    {
                        Ok(r) => r,
                        Err(e) => {
                            let _ = ui_tx.send(LiveUpdate::RoomSnapshotUpdated(None));
                            surface_error(&ui_tx, "Room creation failed", &e);
                            return;
                        }
                    },
                    RoomSessionInit::Join {
                        relay_url,
                        room_code,
                        display_name,
                    } => match RoomController::join_room(&relay_url, &room_code, &display_name)
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => {
                            let _ = ui_tx.send(LiveUpdate::RoomSnapshotUpdated(None));
                            surface_error(&ui_tx, "Couldn't join room", &e);
                            return;
                        }
                    },
                };

                let snap = room.snapshot();
                let _ = ui_tx.send(LiveUpdate::StatusBanner(format!(
                    "Connected to room {} ({})",
                    snap.room_code,
                    snap.transport.label()
                )));
                let _ = ui_tx.send(LiveUpdate::RoomSnapshotUpdated(Some(snap)));

                let mut bus_rx = bus.subscribe();
                let mut ping_interval = tokio::time::interval(Duration::from_secs(10));
                let mut host_rev: u64 = 1;
                let mut last_guest_track_id: Option<String> = None;

                loop {
                    tokio::select! {
                        Some(rcmd) = cmd_rx.recv() => {
                            match rcmd {
                                RoomTaskCmd::Leave => {
                                    let _ = room.leave().await;
                                    let _ = ui_tx.send(LiveUpdate::RoomSnapshotUpdated(None));
                                    break;
                                }
                                RoomTaskCmd::VoteSkip => {
                                    match room.cast_vote_skip().await {
                                        Ok(resp) => {
                                            let _ = ui_tx.send(LiveUpdate::RoomVoteSkipUpdated {
                                                votes: resp.votes,
                                                threshold: resp.threshold,
                                                skipped: resp.skipped,
                                            });
                                            if resp.skipped && room.snapshot().role == RoomRole::Host {
                                                if let Err(e) = controller.next().await {
                                                    surface_error(&ui_tx, "Room skip failed", &e);
                                                }
                                            }
                                        }
                                        Err(e) => surface_error(&ui_tx, "Vote skip failed", &e),
                                    }
                                }
                                RoomTaskCmd::SendReaction(emoji) => {
                                    let _ = ui_tx.send(LiveUpdate::RoomReactionReceived(emoji));
                                }
                                RoomTaskCmd::KickParticipant(peer_id) => {
                                    if let Err(e) = room.kick_participant(&peer_id).await {
                                        surface_error(&ui_tx, "Kick failed", &e);
                                    } else {
                                        let _ = ui_tx.send(LiveUpdate::RoomSnapshotUpdated(Some(room.snapshot())));
                                    }
                                }
                                RoomTaskCmd::TransferHost(new_host_peer_id) => {
                                    if let Err(e) = room.send_wire_message(RoomWireMessage::TransferHost { new_host_peer_id }).await {
                                        surface_error(&ui_tx, "Transfer host failed", &e);
                                    }
                                }
                            }
                        }
                        _ = ping_interval.tick() => {
                            let now_ms = unix_secs().saturating_mul(1000);
                            let _ = room.send_clock_ping(now_ms).await;
                        }
                        Ok(ev) = bus_rx.recv() => {
                            if let AppEvent::PlayerUpdated(player_snap) = ev
                                && room.snapshot().role == RoomRole::Host
                            {
                                host_rev = host_rev.saturating_add(1);
                                let auth_state = AuthoritativePlaybackState {
                                    revision: host_rev,
                                    current_track: player_snap.current_track.as_ref().map(|t| RoomTrackRef {
                                        video_id: t.id.clone(),
                                        title: t.title.clone(),
                                        artist: t.artist_display(),
                                        duration_ms: t.duration_ms,
                                        artwork_url: t.artwork_url.clone(),
                                    }),
                                    queue: player_snap.queue.items.iter().take(25).map(|t| RoomTrackRef {
                                        video_id: t.id.clone(),
                                        title: t.title.clone(),
                                        artist: t.artist_display(),
                                        duration_ms: t.duration_ms,
                                        artwork_url: t.artwork_url.clone(),
                                    }).collect(),
                                    is_playing: player_snap.state.is_playing(),
                                    anchor_position_ms: player_snap.position_ms,
                                    anchor_server_ms: unix_secs().saturating_mul(1000),
                                };
                                let _ = room.host_sync_state(auth_state).await;
                                let _ = ui_tx.send(LiveUpdate::RoomSnapshotUpdated(Some(room.snapshot())));
                            }
                        }
                        res = room.recv_next(unix_secs().saturating_mul(1000)) => {
                            match res {
                                Ok(Some(_msg)) => {
                                    let snap = room.snapshot();
                                    if snap.role == RoomRole::Guest {
                                        let local_snap = controller.snapshot().await;
                                        if let Some(ref rt) = snap.playback.current_track
                                            && last_guest_track_id.as_deref() != Some(rt.video_id.as_str())
                                        {
                                            last_guest_track_id = Some(rt.video_id.clone());
                                            let track = Track {
                                                id: rt.video_id.clone(),
                                                title: rt.title.clone(),
                                                artists: vec![ArtistRef {
                                                    id: None,
                                                    name: rt.artist.clone(),
                                                }],
                                                album: None,
                                                duration_ms: rt.duration_ms,
                                                artwork_url: rt.artwork_url.clone(),
                                                is_explicit: false,
                                                is_liked: false,
                                                is_video: false,
                                            };
                                            if let Err(e) = controller.play_track(track).await {
                                                surface_error(&ui_tx, "Room track sync failed", &e);
                                            }
                                        }
                                        if snap.playback.is_playing && !local_snap.state.is_playing() {
                                            let _ = controller.resume().await;
                                        } else if !snap.playback.is_playing && local_snap.state.is_playing() {
                                            let _ = controller.pause().await;
                                        }
                                        let now_ms = unix_secs().saturating_mul(1000);
                                        if let ThreeZoneDriftAction::HardSeek(target_ms) =
                                            room.evaluate_guest_drift_three_zone(local_snap.position_ms, now_ms, false)
                                        {
                                            let _ = controller.seek_ms(target_ms).await;
                                        }
                                    }
                                    let _ = ui_tx.send(LiveUpdate::RoomSnapshotUpdated(Some(snap)));
                                }
                                Ok(None) => break,
                                Err(e) => {
                                    surface_error(&ui_tx, "Room connection interrupted", &e);
                                    tokio::time::sleep(Duration::from_secs(2)).await;
                                }
                            }
                        }
                    }
                }

                let mut guard = room_tx_slot.lock().unwrap_or_else(|e| e.into_inner());
                guard.take();
            });
        }
    }

    pub(in crate::live_engine) fn dispatch_cast(&self, cmd: EngineCommand) {
        let tx = self.tx.clone();
        match cmd {
            EngineCommand::StartCastDiscovery => {
                let discovery_slot = self.cast_discovery.clone();
                let _guard = self.rt.enter();
                let service = CastDiscoveryService::start();
                let mut rx = service.subscribe();
                {
                    let mut slot = discovery_slot.lock().unwrap_or_else(|e| e.into_inner());
                    *slot = Some(service);
                }
                self.rt.spawn(async move {
                    let initial = rx.borrow().clone();
                    let _ = tx.send(LiveUpdate::CastDevicesUpdated(initial));
                    while rx.changed().await.is_ok() {
                        let list = rx.borrow().clone();
                        let _ = tx.send(LiveUpdate::CastDevicesUpdated(list));
                    }
                });
            }
            EngineCommand::StopCastDiscovery => {
                let mut slot = self
                    .cast_discovery
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if let Some(mut svc) = slot.take() {
                    svc.stop();
                }
            }
            EngineCommand::ConnectCastDevice(device) => {
                let cast = self.cast_manager.clone();
                let controller = self.controller.clone();
                self.rt.spawn(async move {
                    let snap = controller.snapshot().await;
                    let Some(track) = snap.current_track else {
                        let _ = tx.send(LiveUpdate::StatusBanner(
                            "Start playing a track before casting to a device".into(),
                        ));
                        return;
                    };
                    let meta = NowPlayingMetadata {
                        track_id: track.id.clone(),
                        title: track.title.clone(),
                        artist: track.artist_display(),
                        album: track.album.as_ref().map(|a| a.title.clone()),
                        artwork_url: track.artwork_url.clone(),
                        duration_ms: snap.duration_ms,
                    };
                    let dev_name = device.name.clone();
                    match cast
                        .connect_and_handover(
                            device,
                            &track.id,
                            meta,
                            snap.position_ms,
                            snap.duration_ms,
                        )
                        .await
                    {
                        Ok(state) => {
                            let _ = tx.send(LiveUpdate::CastSessionUpdated(state));
                            let _ = tx.send(LiveUpdate::StatusBanner(format!(
                                "Casting to {dev_name}"
                            )));
                        }
                        Err(e) => {
                            let _ = tx.send(LiveUpdate::CastSessionUpdated(
                                CastSessionState::Disconnected,
                            ));
                            surface_error(&tx, &format!("Cast connection to {dev_name} failed"), &e);
                        }
                    }
                });
            }
            EngineCommand::DisconnectCast => {
                let cast = self.cast_manager.clone();
                self.rt.spawn(async move {
                    match cast.disconnect().await {
                        Ok(state) => {
                            let _ = tx.send(LiveUpdate::CastSessionUpdated(state));
                            let _ = tx.send(LiveUpdate::StatusBanner(
                                "Returned audio to this device".into(),
                            ));
                        }
                        Err(e) => {
                            let _ = tx.send(LiveUpdate::CastSessionUpdated(
                                CastSessionState::Disconnected,
                            ));
                            surface_error(&tx, "Cast disconnect warning", &e);
                        }
                    }
                });
            }
            EngineCommand::SetCastVolume(vol) => {
                let cast = self.cast_manager.clone();
                self.rt.spawn(async move {
                    if let Err(e) = cast.set_volume(vol.clamp(0.0, 1.0)).await {
                        surface_error(&tx, "Cast volume update failed", &e);
                    }
                    let _ = tx.send(LiveUpdate::CastSessionUpdated(cast.state().await));
                });
            }
            _ => unreachable!("non-cast command routed to dispatch_cast"),
        }
    }

    pub(in crate::live_engine) fn dispatch_updater(&self, cmd: EngineCommand) {
        let updater = self.updater.clone();
        let tx = self.tx.clone();
        match cmd {
            EngineCommand::CheckForUpdates {
                channel,
                skipped_version,
            } => {
                self.rt.spawn(async move {
                    let _ = tx.send(LiveUpdate::UpdaterPhaseUpdated(UpdatePhase::Checking));
                    let phase = updater
                        .check_for_updates(channel, skipped_version.as_deref())
                        .await;
                    let _ = tx.send(LiveUpdate::UpdaterPhaseUpdated(phase));
                });
            }
            EngineCommand::DownloadUpdate(info) => {
                self.rt.spawn(async move {
                    let tx_prog = tx.clone();
                    let info_for_prog = info.clone();
                    let phase = updater
                        .download_update(info, move |received_bytes, total_bytes| {
                            let _ = tx_prog.send(LiveUpdate::UpdaterPhaseUpdated(
                                UpdatePhase::Downloading {
                                    info: info_for_prog.clone(),
                                    received_bytes,
                                    total_bytes,
                                },
                            ));
                        })
                        .await;
                    let _ = tx.send(LiveUpdate::UpdaterPhaseUpdated(phase));
                });
            }
            EngineCommand::CancelUpdateDownload => {
                updater.cancel_download();
                let _ = tx.send(LiveUpdate::UpdaterPhaseUpdated(UpdatePhase::Idle));
            }
            EngineCommand::InstallUpdateOnQuit => match updater.stage_install_on_quit() {
                Ok(msg) => {
                    let _ = tx.send(LiveUpdate::StatusBanner(msg));
                }
                Err(e) => surface_error(&tx, "Install on quit unavailable", &e),
            },
            EngineCommand::RestartToInstallUpdate => match updater.restart_to_install() {
                Ok(msg) => {
                    let _ = tx.send(LiveUpdate::StatusBanner(msg));
                }
                Err(e) => surface_error(&tx, "Restart install unavailable", &e),
            },
            _ => unreachable!("non-updater command routed to dispatch_updater"),
        }
    }
}
