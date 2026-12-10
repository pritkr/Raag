//! Focused [`AppEngine`] domain command handlers split by responsibility.

pub(super) mod auth;
pub(super) mod catalog;
pub(super) mod offline_local;
pub(super) mod playback;
pub(super) mod rooms_cast;
pub(super) mod video;

use std::fmt::Display;
use std::sync::Arc;

use crossbeam_channel::Sender;
use resonance_contract::MusicProvider;
use resonance_core::innertube::auth::redact_secrets;
use resonance_core::playback::PlaybackController;
use resonance_core::providers::HybridMusicProvider;

use super::LiveUpdate;

/// Redacts sensitive tokens, logs at `warn`, and surfaces a user-visible status banner.
pub(super) fn surface_error(tx: &Sender<LiveUpdate>, context: &str, err: impl Display) {
    let redacted = redact_secrets(&err.to_string());
    log::warn!("{context}: {redacted}");
    let _ignored = tx
        .send(LiveUpdate::StatusBanner(format!("{context}: {redacted}")))
        .is_ok();
}

pub(super) async fn expand_autoplay_for_current(
    controller: &Arc<PlaybackController>,
    provider: &Arc<HybridMusicProvider>,
    tx: &Sender<LiveUpdate>,
) {
    if let Some(track) = controller.snapshot().await.current_track {
        if let Err(e) = controller.expand_autoplay_queue(&track.id).await {
            log::debug!("autoplay expansion skipped for {}: {e}", track.id);
        }
        fetch_and_send_related(provider, tx, track.id).await;
    }
}

pub(super) async fn fetch_and_send_related(
    provider: &Arc<HybridMusicProvider>,
    tx: &Sender<LiveUpdate>,
    video_id: String,
) {
    match provider.autoplay_next(&video_id).await {
        Ok(related) => {
            let _ignored = tx
                .send(LiveUpdate::RelatedTracksLoaded {
                    video_id,
                    tracks: related,
                })
                .is_ok();
        }
        Err(e) => {
            log::debug!("related tracks fetch skipped for {video_id}: {e}");
        }
    }
}
