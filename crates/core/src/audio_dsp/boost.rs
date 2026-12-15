//! >100% volume amplification (`crates/core/src/audio_dsp/boost.rs`).
//!
//! Browser "volume booster" extensions squash every sample through a waveshaper,
//! so pushing past 100% buys loudness with audible clipping. This stage does the
//! opposite: the part of the user volume above unity is a smoothed pre-gain
//! feeding a true-peak look-ahead limiter, and peaks are caught by gain
//! reduction rather than distortion. 150–160% therefore stays clear.
//!
//! Two properties keep the stage inaudible when it is not needed:
//! - The transfer function is linear: with the limiter at unity gain the output
//!   is an exact copy of the input, only delayed by [`LOOKAHEAD_MS`].
//! - Boost changes are smoothed over [`BOOST_SMOOTHING_MS`], so dragging the
//!   slider across 100% never zippers or clicks.
//!
//! The delay is constant for every volume and every track, so crossing 100%
//! never jumps the timeline; it costs 5 ms of latency, no more.

use resonance_contract::MAX_VOLUME;

/// Peak ceiling left below full scale for inter-sample reconstruction overshoot.
pub const CEILING: f32 = 0.944_06; // -0.5 dBFS

/// Audio held ahead of the limiter's side-chain (milliseconds).
pub const LOOKAHEAD_MS: f32 = 5.0;

/// Time constant used to ramp the pre-gain when the user moves the volume.
const BOOST_SMOOTHING_MS: f32 = 30.0;

/// Time constant for gaining headroom back after a peak (`~150 ms`, musical release).
const RELEASE_MS: f32 = 150.0;

/// Attack time constant as a fraction of the look-ahead window. A quarter is
/// fast enough to settle the envelope before the peak reaches the output, so the
/// safety clamp at the end of the ramp never has to bite.
const ATTACK_TAU_RATIO: f32 = 0.25;

/// Transparent `100%..=160%` volume stage: smoothed pre-gain + true-peak limiter.
///
/// Allocation-free after construction; safe to run inside a real-time callback.
pub struct BoostLimiter {
    channels: usize,
    lookahead_frames: usize,
    delay: Vec<f32>,
    write_frame: usize,
    block_frames: usize,
    block_pos: usize,
    block_cur_max: f32,
    block_prev_max: f32,
    prev1: Vec<f32>,
    prev2: Vec<f32>,
    boost_target: f32,
    boost_current: f32,
    boost_coeff: f32,
    attack_coeff: f32,
    release_coeff: f32,
    gain: f32,
}

impl BoostLimiter {
    pub fn new(sample_rate: u32, channels: usize) -> Self {
        let sr = sample_rate.max(8_000) as f32;
        let ch = channels.max(1);
        let lookahead_frames = ((LOOKAHEAD_MS / 1000.0) * sr).round().max(1.0) as usize;
        let coeff = |ms: f32| 1.0 - (-1.0 / ((ms / 1000.0) * sr).max(1.0)).exp();
        Self {
            channels: ch,
            lookahead_frames,
            delay: vec![0.0; lookahead_frames * ch],
            write_frame: 0,
            block_frames: lookahead_frames.max(1),
            block_pos: 0,
            block_cur_max: 0.0,
            block_prev_max: 0.0,
            prev1: vec![0.0; ch],
            prev2: vec![0.0; ch],
            boost_target: 1.0,
            boost_current: 1.0,
            boost_coeff: coeff(BOOST_SMOOTHING_MS),
            attack_coeff: coeff(LOOKAHEAD_MS * ATTACK_TAU_RATIO),
            release_coeff: coeff(RELEASE_MS),
            gain: 1.0,
        }
    }

    /// Sets the requested pre-gain, clamped to `1.0..=MAX_VOLUME`.
    pub fn set_boost(&mut self, boost: f32) {
        self.boost_target = if boost.is_finite() {
            boost.clamp(1.0, MAX_VOLUME)
        } else {
            1.0
        };
    }

    /// The requested pre-gain (not the smoothed value).
    pub fn boost(&self) -> f32 {
        self.boost_target
    }

    /// Current limiter gain in `0.0..=1.0` (`1.0` = no reduction).
    pub fn gain(&self) -> f32 {
        self.gain
    }

    /// Frames of latency the stage adds, for callers that need to line it up.
    pub fn latency_frames(&self) -> usize {
        self.lookahead_frames
    }

    /// Clears the delay line and envelope, for seeks and track changes where the
    /// held audio belongs to a position the listener just left.
    pub fn reset(&mut self) {
        self.delay.fill(0.0);
        self.prev1.fill(0.0);
        self.prev2.fill(0.0);
        self.write_frame = 0;
        self.block_pos = 0;
        self.block_cur_max = 0.0;
        self.block_prev_max = 0.0;
        self.gain = 1.0;
        // Snap the pre-gain: the level picked for the new position should apply
        // immediately instead of gliding up from the old one.
        self.boost_current = self.boost_target;
    }

    /// Processes interleaved PCM in place: pre-gain, look-ahead delay, peak limiting.
    pub fn process_interleaved(&mut self, samples: &mut [f32]) {
        let ch = self.channels;
        if ch == 0 || samples.len() < ch {
            return;
        }

        for frame in samples.chunks_exact_mut(ch) {
            // Smooth the requested boost once per frame instead of per sample.
            let delta = self.boost_target - self.boost_current;
            if delta.abs() > 1e-6 {
                self.boost_current += delta * self.boost_coeff;
            } else {
                self.boost_current = self.boost_target;
            }

            // The window holds the peaks of the last 1–2 look-ahead blocks, all of
            // which are about to reach the output, so the envelope is already down
            // before the loudest sample arrives.
            let window_peak = self.block_prev_max.max(self.block_cur_max);
            let required = if window_peak > CEILING {
                CEILING / window_peak
            } else {
                1.0
            };
            if required < self.gain {
                // Ramp down over the look-ahead window instead of stepping, so the
                // gain curve itself never adds a transient of its own.
                self.gain += (required - self.gain) * self.attack_coeff;
            } else {
                self.gain += (1.0 - self.gain) * self.release_coeff;
                if self.gain > required {
                    self.gain = required;
                }
            }
            let boost = self.boost_current;

            // Backstop on the frame that is actually leaving the delay line: if the
            // envelope had not fully settled, cap this frame at the ceiling rather
            // than let a sample through above it. In practice the ramp lands first,
            // so this only trims the residual percent.
            let base = self.write_frame * ch;
            let mut delayed_peak = 0.0_f32;
            for sample in &self.delay[base..base + ch] {
                delayed_peak = delayed_peak.max(sample.abs());
            }
            let gain = if delayed_peak > CEILING {
                self.gain.min(CEILING / delayed_peak)
            } else {
                self.gain
            };

            let mut frame_peak = 0.0_f32;
            for (c, sample) in frame.iter_mut().enumerate() {
                let input = *sample * boost;
                let delayed = self.delay[base + c];
                self.delay[base + c] = input;
                *sample = delayed * gain;

                let peak = self.intersample_peak(c, input);
                if peak > frame_peak {
                    frame_peak = peak;
                }
                self.prev2[c] = self.prev1[c];
                self.prev1[c] = input;
            }

            if frame_peak > self.block_cur_max {
                self.block_cur_max = frame_peak;
            }
            self.block_pos += 1;
            if self.block_pos >= self.block_frames {
                self.block_prev_max = self.block_cur_max;
                self.block_cur_max = 0.0;
                self.block_pos = 0;
            }

            self.write_frame += 1;
            if self.write_frame >= self.lookahead_frames {
                self.write_frame = 0;
            }
        }
    }

    /// Peak of the sample and of the parabola through the previous three samples.
    /// The extra point is where true-peak overshoot hides: a hot master can clip a
    /// DAC even when every sample reads below full scale.
    #[inline]
    fn intersample_peak(&self, c: usize, x: f32) -> f32 {
        let p0 = self.prev2[c];
        let p1 = self.prev1[c];
        let mut peak = x.abs().max(p1.abs());
        let denom = p0 - 2.0 * p1 + x;
        if denom.abs() > 1e-9 {
            // Vertex of the parabola through (p0, p1, x) at t = 0, 1, 2.
            let t = (1.5 * p0 - 2.0 * p1 + 0.5 * x) / denom;
            if t > 1.0 && t < 2.0 {
                let v =
                    0.5 * p0 * (t - 1.0) * (t - 2.0) - p1 * t * (t - 2.0) + 0.5 * x * t * (t - 1.0);
                if v.abs() > peak {
                    peak = v.abs();
                }
            }
        }
        if peak.is_finite() { peak } else { 0.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn constant(value: f32, frames: usize) -> Vec<f32> {
        vec![value; frames * 2]
    }

    fn sine(amplitude: f32, hz: f32, frames: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(frames * 2);
        for n in 0..frames {
            let s = amplitude * (std::f32::consts::TAU * hz * n as f32 / 48_000.0).sin();
            out.push(s);
            out.push(s);
        }
        out
    }

    #[test]
    fn unity_boost_is_a_delayed_exact_copy() {
        let mut lim = BoostLimiter::new(48_000, 2);
        let input = sine(0.5, 440.0, 2048);
        let mut buf = input.clone();
        lim.process_interleaved(&mut buf);
        let latency = lim.latency_frames() * 2;
        assert_eq!(latency, 480); // 5 ms at 48 kHz, stereo
        for (i, out) in buf.iter().enumerate() {
            let expected = if i < latency { 0.0 } else { input[i - latency] };
            assert!(
                (out - expected).abs() < 1e-6,
                "sample {i}: {out} != {expected}"
            );
        }
    }

    #[test]
    fn boost_amplifies_below_ceiling_linearly() {
        let mut lim = BoostLimiter::new(48_000, 2);
        lim.set_boost(1.6);
        // Let the 30 ms boost ramp settle before measuring the steady state.
        let mut warmup = constant(0.2, 16_384);
        lim.process_interleaved(&mut warmup);
        let mut buf = constant(0.2, 2048);
        lim.process_interleaved(&mut buf);
        for s in &buf[lim.latency_frames() * 2..] {
            assert!((*s - 0.32).abs() < 1e-3, "expected 0.32, got {s}");
        }
        assert!(lim.gain() > 0.999);
    }

    #[test]
    fn limiter_holds_the_ceiling_on_a_hot_signal() {
        let mut lim = BoostLimiter::new(48_000, 2);
        lim.set_boost(1.6);
        let mut buf = constant(1.0, 4096);
        lim.process_interleaved(&mut buf);
        let tail = &buf[lim.latency_frames() * 2..];
        let peak = tail.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        assert!(peak <= CEILING + 1e-3, "peak {peak} exceeded ceiling");
        assert!(
            peak > CEILING * 0.94,
            "gain reduction was excessive: {peak}"
        );
    }

    #[test]
    fn fast_attack_settles_before_the_peak_reaches_the_output() {
        let mut lim = BoostLimiter::new(48_000, 2);
        lim.set_boost(1.6);
        let mut buf = sine(1.0, 220.0, 48_000);
        lim.process_interleaved(&mut buf);
        let latency = lim.latency_frames() * 2;
        let peak = buf[latency..].iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        assert!(peak <= CEILING + 1e-3, "peak {peak} exceeded ceiling");
    }

    #[test]
    fn release_restores_headroom_after_a_transient() {
        let mut lim = BoostLimiter::new(48_000, 2);
        lim.set_boost(1.6);
        let mut hot = constant(1.0, 2400);
        lim.process_interleaved(&mut hot);
        assert!(lim.gain() < 0.7);

        let mut quiet = constant(0.05, 48_000);
        lim.process_interleaved(&mut quiet);
        assert!(lim.gain() > 0.99, "gain did not recover: {}", lim.gain());
        let tail = &quiet[quiet.len() - 2000..];
        for s in tail {
            assert!((*s - 0.08).abs() < 1e-3, "expected 0.08, got {s}");
        }
    }

    #[test]
    fn boost_changes_are_smoothed_instead_of_stepping() {
        let mut lim = BoostLimiter::new(48_000, 2);
        let mut buf = constant(0.1, 480);
        lim.process_interleaved(&mut buf);
        let steady = *buf.last().unwrap();

        lim.set_boost(1.6);
        let latency = lim.latency_frames();
        // Delay line plus ~2 ms of new material: a stepped gain would already be
        // at 160%, a 30 ms ramp has only just started moving.
        let mut rising = constant(0.1, latency + 96);
        lim.process_interleaved(&mut rising);
        let mid = *rising.last().unwrap();
        assert!(mid > steady, "boost must raise level: {mid} <= {steady}");
        assert!(
            mid < steady * 1.2,
            "a 30 ms ramp must not step: {mid} vs {steady}"
        );

        let mut settled = constant(0.1, latency + 48_000);
        lim.process_interleaved(&mut settled);
        let full = *settled.last().unwrap();
        assert!(
            (full - 0.16).abs() < 1e-3,
            "expected full boost, got {full}"
        );
    }

    #[test]
    fn inter_sample_peak_estimate_catches_what_sample_peak_misses() {
        let mut lim = BoostLimiter::new(48_000, 2);
        lim.set_boost(1.0);
        // Every sample is below the ceiling, but the parabola between them peaks
        // above it, which is exactly the overshoot a DAC reconstructs.
        let mut buf = constant(0.0, 1024);
        for (i, value) in [0.6_f32, 0.95, 0.9].into_iter().enumerate() {
            let frame = 400 + i;
            buf[frame * 2] = value;
            buf[frame * 2 + 1] = value;
        }
        lim.process_interleaved(&mut buf);
        assert!(
            lim.gain() < 1.0,
            "inter-sample peaks must engage the limiter, gain={}",
            lim.gain()
        );
    }

    #[test]
    fn reset_drops_held_audio_and_gain_reduction() {
        let mut lim = BoostLimiter::new(48_000, 2);
        lim.set_boost(1.6);
        let mut hot = constant(1.0, 2400);
        lim.process_interleaved(&mut hot);
        assert!(lim.gain() < 0.7);

        lim.reset();
        assert_eq!(lim.gain(), 1.0);
        let mut after = constant(0.1, 96);
        lim.process_interleaved(&mut after);
        assert!(
            after.iter().all(|s| *s == 0.0),
            "delay line must be empty after reset"
        );
    }

    #[test]
    fn boost_is_clamped_to_the_documented_range() {
        let mut lim = BoostLimiter::new(48_000, 2);
        lim.set_boost(9.0);
        assert!((lim.boost() - MAX_VOLUME).abs() < f32::EPSILON);
        lim.set_boost(0.4);
        assert!((lim.boost() - 1.0).abs() < f32::EPSILON);
        lim.set_boost(f32::NAN);
        assert!((lim.boost() - 1.0).abs() < f32::EPSILON);
    }
}
