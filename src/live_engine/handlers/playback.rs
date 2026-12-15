//! Serial FIFO playback-command actor executing all playback, queue, speed, and DSP
//! commands in strict arrival order so rapid user taps never interleave out of order.

use std::sync::Arc;

use crossbeam_channel::Sender;
use resonance_contract::CastSessionState;
use resonance_core::casting::CastManager;
use resonance_core::playback::PlaybackController;
use resonance_core::providers::HybridMusicProvider;
use tokio::sync::mpsc::UnboundedReceiver;

use super::{expand_autoplay_for_current, fetch_and_send_related, surface_error};
use crate::live_engine::{EngineCommand, LiveUpdate};

pub(in crate::live_engine) async fn run_playback_actor(
    mut rx: UnboundedReceiver<EngineCommand>,
    controller: Arc<PlaybackController>,
    provider: Arc<HybridMusicProvider>,
    cast: Arc<CastManager>,
    tx: Sender<LiveUpdate>,
    #[cfg(target_os = "android")] android_bridge: Arc<crate::platform::android::AndroidMediaBridge>,
    #[cfg(not(target_os = "android"))] pcm_backend: Option<
        Arc<crate::platform::pcm_backend::PcmAudioBackend>,
    >,
) {
    while let Some(cmd) = rx.recv().await {
        match cmd {
            EngineCommand::PlayTrack(track) => {
                let seed_id = track.id.clone();
                if let Err(e) = controller.play_track(track).await {
                    surface_error(&tx, "Playback failed", &e);
                }
                let _ignored = tx
                    .send(LiveUpdate::PoTokenDiagnostics(
                        provider.po_token_diagnostics(),
                    ))
                    .is_ok();
                // Offload autoplay/related fetches so they never stall subsequent playback commands.
                let ctrl_bg = controller.clone();
                let prov_bg = provider.clone();
                let tx_bg = tx.clone();
                tokio::spawn(async move {
                    if let Err(e) = ctrl_bg.expand_autoplay_queue(&seed_id).await {
                        log::debug!("autoplay queue expansion skipped: {e}");
                    }
                    fetch_and_send_related(&prov_bg, &tx_bg, seed_id).await;
                });
            }
            EngineCommand::PlayQueue {
                tracks,
                start_index,
                shuffle,
            } => {
                if let Err(e) = controller.play_tracks(tracks, start_index).await {
                    surface_error(&tx, "Playback failed", &e);
                    continue;
                }
                if shuffle {
                    controller.set_shuffle(true).await;
                }
                let _ignored = tx
                    .send(LiveUpdate::PoTokenDiagnostics(
                        provider.po_token_diagnostics(),
                    ))
                    .is_ok();
                let ctrl_bg = controller.clone();
                let prov_bg = provider.clone();
                let tx_bg = tx.clone();
                tokio::spawn(async move {
                    expand_autoplay_for_current(&ctrl_bg, &prov_bg, &tx_bg).await;
                });
            }
            EngineCommand::PlayNext(track) => {
                if let Err(e) = controller.play_next(track).await {
                    surface_error(&tx, "Play Next failed", &e);
                }
            }
            EngineCommand::PlayLast(track) => {
                if let Err(e) = controller.play_last(track).await {
                    surface_error(&tx, "Add to Queue failed", &e);
                }
            }
            EngineCommand::NextTrack => match controller.next().await {
                Ok(()) => {
                    let ctrl_bg = controller.clone();
                    let prov_bg = provider.clone();
                    let tx_bg = tx.clone();
                    tokio::spawn(async move {
                        expand_autoplay_for_current(&ctrl_bg, &prov_bg, &tx_bg).await;
                    });
                }
                Err(e) => surface_error(&tx, "Next track failed", &e),
            },
            EngineCommand::PreviousTrack => match controller.previous().await {
                Ok(()) => {
                    let ctrl_bg = controller.clone();
                    let prov_bg = provider.clone();
                    let tx_bg = tx.clone();
                    tokio::spawn(async move {
                        expand_autoplay_for_current(&ctrl_bg, &prov_bg, &tx_bg).await;
                    });
                }
                Err(e) => surface_error(&tx, "Previous track failed", &e),
            },
            EngineCommand::JumpQueue(index) => match controller.jump_to_queue_index(index).await {
                Ok(()) => {
                    let ctrl_bg = controller.clone();
                    let prov_bg = provider.clone();
                    let tx_bg = tx.clone();
                    tokio::spawn(async move {
                        expand_autoplay_for_current(&ctrl_bg, &prov_bg, &tx_bg).await;
                    });
                }
                Err(e) => surface_error(&tx, "Queue jump failed", &e),
            },
            EngineCommand::MoveQueueItem { from, to } => {
                if let Err(e) = controller.reorder_queue(from, to).await {
                    surface_error(&tx, "Queue reorder failed", &e);
                }
            }
            EngineCommand::RemoveQueueItem(index) => {
                if let Err(e) = controller.remove_from_queue(index).await {
                    surface_error(&tx, "Queue remove failed", &e);
                }
            }
            EngineCommand::ClearUpNext => {
                if let Err(e) = controller.clear_up_next().await {
                    surface_error(&tx, "Clear Up Next failed", &e);
                }
            }
            EngineCommand::ClearQueue => {
                if let Err(e) = controller.clear_queue().await {
                    surface_error(&tx, "Clear queue failed", &e);
                }
            }
            EngineCommand::Pause => {
                if let Err(e) = controller.pause().await {
                    surface_error(&tx, "Pause failed", &e);
                }
            }
            EngineCommand::TogglePlayPause => {
                if let CastSessionState::Connected { playing, .. } = cast.state().await {
                    let res = if playing {
                        cast.pause().await
                    } else {
                        cast.play().await
                    };
                    match res {
                        Ok(()) => {
                            let _ignored = tx
                                .send(LiveUpdate::CastSessionUpdated(cast.state().await))
                                .is_ok();
                        }
                        Err(e) => surface_error(&tx, "Cast playback toggle failed", &e),
                    }
                    continue;
                }
                if let Err(e) = controller.toggle_play_pause().await {
                    surface_error(&tx, "Playback failed", &e);
                }
            }
            EngineCommand::SeekMs(position_ms) => {
                if matches!(cast.state().await, CastSessionState::Connected { .. }) {
                    if let Err(e) = cast.seek_ms(position_ms).await {
                        surface_error(&tx, "Cast seek failed", &e);
                    } else {
                        let _ignored = tx
                            .send(LiveUpdate::CastSessionUpdated(cast.state().await))
                            .is_ok();
                    }
                    continue;
                }
                if let Err(e) = controller.seek_ms(position_ms).await {
                    surface_error(&tx, "Seek failed", &e);
                }
            }
            EngineCommand::SetVolume(volume) => {
                let level = volume.clamp(0.0, resonance_contract::MAX_VOLUME);
                if let Err(e) = controller.set_volume(level).await {
                    log::warn!("set_volume failed: {e}");
                }
            }
            EngineCommand::SetShuffle(enabled) => {
                controller.set_shuffle(enabled).await;
            }
            EngineCommand::SetRepeatMode(mode) => {
                controller.set_repeat_mode(mode).await;
            }
            EngineCommand::SetAutoplayRadio(enabled) => {
                controller.set_autoplay_radio(enabled).await;
            }
            EngineCommand::SetSponsorBlock(enabled) => {
                controller.set_sponsorblock_enabled(enabled).await;
            }
            EngineCommand::SetSleepTimer(state) => {
                controller.set_sleep_timer(state).await;
                let _ignored = tx.send(LiveUpdate::SleepTimerUpdated(state)).is_ok();
            }
            EngineCommand::SetPlaybackSpeed {
                speed,
                preserve_pitch,
            } => {
                let clamped = speed.clamp(0.25, 3.0);
                #[cfg(not(target_os = "android"))]
                {
                    if let Some(ref pcm) = pcm_backend {
                        pcm.set_playback_speed(clamped, preserve_pitch);
                    } else {
                        let _ = preserve_pitch;
                        crate::platform::nsh_audio::nsh_audio_bus().send_control(
                            crate::platform::nsh_audio::NshAudioControl::SetPlaybackSpeed(clamped),
                        );
                    }
                }
                #[cfg(target_os = "android")]
                {
                    if crate::platform::android::android_jni_host_available() {
                        if let Err(e) = android_bridge
                            .set_playback_speed(clamped, preserve_pitch)
                            .await
                        {
                            surface_error(&tx, "Playback speed update failed", &e);
                        }
                    } else {
                        let _ = preserve_pitch;
                        crate::platform::nsh_audio::nsh_audio_bus().send_control(
                            crate::platform::nsh_audio::NshAudioControl::SetPlaybackSpeed(clamped),
                        );
                    }
                }
            }
            EngineCommand::UpdateDsp(cfg) => {
                #[cfg(not(target_os = "android"))]
                {
                    if let Some(ref pcm) = pcm_backend {
                        pcm.set_dsp_config(cfg);
                    } else {
                        crate::platform::nsh_audio::nsh_audio_bus().send_control(
                            crate::platform::nsh_audio::NshAudioControl::UpdateDsp(cfg),
                        );
                    }
                }
                #[cfg(target_os = "android")]
                {
                    crate::platform::android::update_android_dsp(&cfg);
                }
            }
            _ => unreachable!("non-playback command routed to playback actor"),
        }
    }
}
