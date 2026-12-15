//! Deterministic `PlayerState` state machine frozen in Phase 0.
//!
//! Allowed lifecycle:
//! `Idle -> Loading -> Buffering -> Playing <-> Paused -> Recovering -> Error`

use serde::{Deserialize, Serialize};

use crate::{CoreError, CoreResult, QueueState, Track};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PlayerState {
    #[default]
    Idle,
    Loading,
    Buffering,
    Playing,
    Paused,
    Recovering,
    Error(String),
}

impl PlayerState {
    pub fn name(&self) -> &'static str {
        match self {
            PlayerState::Idle => "Idle",
            PlayerState::Loading => "Loading",
            PlayerState::Buffering => "Buffering",
            PlayerState::Playing => "Playing",
            PlayerState::Paused => "Paused",
            PlayerState::Recovering => "Recovering",
            PlayerState::Error(_) => "Error",
        }
    }

    pub fn is_playing(&self) -> bool {
        matches!(self, PlayerState::Playing)
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            PlayerState::Loading | PlayerState::Buffering | PlayerState::Recovering
        )
    }

    /// Strict deterministic state transition validation.
    pub fn can_transition_to(&self, next: &PlayerState) -> bool {
        use PlayerState::*;
        if std::mem::discriminant(self) == std::mem::discriminant(next) {
            return true;
        }
        matches!(
            (self, next),
            // Any state can reset to Idle, start Loading a new track, or enter Error.
            (_, Idle)
                | (_, Loading)
                | (_, Error(_))
                // Loading -> Buffering | Playing | Paused
                | (Loading, Buffering)
                | (Loading, Playing)
                | (Loading, Paused)
                // Buffering -> Playing | Paused | Recovering
                | (Buffering, Playing)
                | (Buffering, Paused)
                | (Buffering, Recovering)
                // Playing <-> Paused | Buffering | Recovering
                | (Playing, Paused)
                | (Playing, Buffering)
                | (Playing, Recovering)
                // Paused -> Playing | Buffering | Recovering
                | (Paused, Playing)
                | (Paused, Buffering)
                | (Paused, Recovering)
                // Recovering -> Buffering | Playing | Paused
                | (Recovering, Buffering)
                | (Recovering, Playing)
                | (Recovering, Paused)
        )
    }

    pub fn transition(&mut self, next: PlayerState) -> CoreResult<()> {
        if !self.can_transition_to(&next) {
            return Err(CoreError::InvalidTransition {
                from: self.name().to_owned(),
                to: next.name().to_owned(),
            });
        }
        *self = next;
        Ok(())
    }
}

/// Highest user-facing playback volume: 160% (about +4.1 dB over unity).
///
/// The part up to 1.0 is applied by the native player's own gain; the part above
/// 1.0 is rendered by the DSP boost limiter in `resonance_core::audio_dsp`, so
/// splitting is lossless and the two halves multiply back to the requested level.
pub const MAX_VOLUME: f32 = 1.6;

/// Splits a user volume into `(native player gain, DSP boost)`.
///
/// `player * boost == volume.clamp(0.0, MAX_VOLUME)`; both halves are 1.0 at
/// exactly 100%, which keeps normal listening bit-identical to unity gain.
pub fn split_volume(volume: f32) -> (f32, f32) {
    let v = volume.clamp(0.0, MAX_VOLUME);
    (v.min(1.0), v.max(1.0))
}

#[cfg(test)]
mod volume_split_tests {
    use super::*;

    #[test]
    fn split_volume_reconstructs_the_requested_level() {
        for volume in [0.0, 0.37, 0.999, 1.0, 1.25, 1.6, MAX_VOLUME, 9.0] {
            let (player, boost) = split_volume(volume);
            assert!((0.0..=1.0).contains(&player));
            assert!((1.0..=MAX_VOLUME).contains(&boost));
            let product = player * boost;
            assert!(
                (product - volume.clamp(0.0, MAX_VOLUME)).abs() < 1e-6,
                "split({volume}) = {player} * {boost} = {product}"
            );
        }
    }

    #[test]
    fn split_volume_is_exactly_unity_at_and_below_100_percent() {
        for volume in [0.0, 0.5, 1.0] {
            let (player, boost) = split_volume(volume);
            assert_eq!(player, volume);
            assert_eq!(boost, 1.0);
        }
    }

    #[test]
    fn split_volume_handles_non_finite_and_out_of_range_input() {
        assert_eq!(split_volume(-3.0), (0.0, 1.0));
        assert_eq!(split_volume(f32::MAX), (1.0, MAX_VOLUME));
        // NaN comparisons fall through to unity, never a NaN gain.
        let (player, boost) = split_volume(f32::NAN);
        assert!(player.is_finite() && boost.is_finite());
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerSnapshot {
    pub state: PlayerState,
    pub current_track: Option<Track>,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub buffered_ms: u64,
    /// User volume in `0.0..=MAX_VOLUME`; above `1.0` needs a DSP boost stage.
    pub volume: f32,
    pub queue: QueueState,
    pub active_proxy_url: Option<String>,
    pub sponsorblock_enabled: bool,
    pub last_skipped_segment: Option<String>,
    pub offline_mode: bool,
}

impl Default for PlayerSnapshot {
    fn default() -> Self {
        Self {
            state: PlayerState::Idle,
            current_track: None,
            position_ms: 0,
            duration_ms: 0,
            buffered_ms: 0,
            volume: 1.0,
            queue: QueueState::default(),
            active_proxy_url: None,
            sponsorblock_enabled: true,
            last_skipped_segment: None,
            offline_mode: false,
        }
    }
}
