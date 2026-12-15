//! Desktop Native PCM Engine Orchestrator (`crates/core/src/pcm_engine/engine.rs`).
//!
//! Connects [`DualSlotMixer`], [`WsolaTimeStretcher`], [`DspPipeline`], [`SlewResampler`],
//! and a lock-free [`SpscRingBuffer`] so the real-time audio consumer never allocates or locks.

use crate::audio_dsp::{
    DspConfig, DspPipeline, SpscConsumer, SpscProducer, SpscRingBuffer, WsolaTimeStretcher,
};
use crate::pcm_engine::decoder::DecodedPcmTrack;
use crate::pcm_engine::mixer::{DualSlotMixer, MixerTransition};
use crate::pcm_engine::resampler::SlewResampler;

#[derive(Debug, Clone)]
pub struct PcmEngineConfig {
    pub sample_rate: u32,
    pub device_sample_rate: u32,
    pub channels: usize,
    pub ring_capacity_samples: usize,
}

impl Default for PcmEngineConfig {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            device_sample_rate: 48_000,
            channels: 2,
            ring_capacity_samples: 48_000 * 2, // ~1s stereo buffer
        }
    }
}

#[derive(Debug, Clone)]
pub enum PcmEngineCommand {
    UpdateDsp(DspConfig),
    SetSpeed { speed: f32, preserve_pitch: bool },
    SetTrackLoudnessDb(Option<f32>),
    SetVolumeBoost(f32),
    SetSlewRatio(f64),
}

pub struct PcmEngine {
    device_sample_rate: u32,
    channels: usize,
    mixer: DualSlotMixer,
    stretcher: WsolaTimeStretcher,
    dsp: DspPipeline,
    resampler: SlewResampler,
    producer: SpscProducer<f32>,
}

impl PcmEngine {
    pub fn new(config: PcmEngineConfig, dsp_config: &DspConfig) -> (Self, SpscConsumer<f32>) {
        let (producer, consumer) =
            SpscRingBuffer::with_capacity::<f32>(config.ring_capacity_samples);
        let device_sample_rate = config.device_sample_rate.max(8_000);
        let channels = config.channels.max(1);
        let engine = Self {
            device_sample_rate,
            channels,
            mixer: DualSlotMixer::new(config.sample_rate, channels, dsp_config.crossfade_ms),
            stretcher: WsolaTimeStretcher::new(config.sample_rate, channels),
            dsp: DspPipeline::new(config.sample_rate, channels, dsp_config),
            resampler: SlewResampler::new(config.sample_rate, device_sample_rate, channels),
            producer,
        };
        (engine, consumer)
    }

    pub fn device_sample_rate(&self) -> u32 {
        self.device_sample_rate
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn free_slots(&self) -> usize {
        self.producer.free_slots()
    }

    pub fn set_source_sample_rate(&mut self, in_rate: u32) {
        self.resampler.set_rates(in_rate, self.device_sample_rate);
    }

    /// Drops the boost limiter's look-ahead audio on seek / track change.
    pub fn reset_boost_tail(&mut self) {
        self.dsp.reset_boost_tail();
    }

    /// Pushes the boost limiter's look-ahead tail at the end of a track, so its
    /// final milliseconds reach the device instead of dying in the delay line.
    ///
    /// This runs the limiter directly rather than through the full chain: the held
    /// audio is already EQ'd and loudness-normalized, and the silence skipper would
    /// otherwise drop the all-zero flush block.
    pub fn flush_boost_tail(&mut self) {
        let frames = self.dsp.boost.latency_frames();
        if frames == 0 {
            return;
        }
        let mut tail = vec![0.0_f32; frames * self.channels];
        self.dsp.boost.process_interleaved(&mut tail);
        let resampled = self.resampler.process_interleaved(&tail);
        let _ = self.producer.push_slice(&resampled);
    }

    pub fn apply_command(&mut self, cmd: PcmEngineCommand) {
        match cmd {
            PcmEngineCommand::UpdateDsp(cfg) => {
                self.mixer.set_crossfade_ms(cfg.crossfade_ms);
                self.dsp.apply_config(&cfg);
            }
            PcmEngineCommand::SetSpeed {
                speed,
                preserve_pitch,
            } => {
                self.stretcher.set_speed(speed, preserve_pitch);
            }
            PcmEngineCommand::SetTrackLoudnessDb(db) => {
                self.dsp.set_track_loudness_db(db);
            }
            PcmEngineCommand::SetVolumeBoost(boost) => {
                self.dsp.set_volume_boost(boost);
            }
            PcmEngineCommand::SetSlewRatio(ratio) => {
                self.resampler.set_slew_ratio(ratio);
            }
        }
    }

    pub fn load_track_a(&mut self, track: DecodedPcmTrack) {
        self.mixer.load_slot_a(track);
    }

    pub fn stage_track_b(&mut self, track: DecodedPcmTrack) {
        self.mixer.stage_slot_b(track);
    }

    pub fn transition_and_push(&mut self) -> Option<(usize, MixerTransition)> {
        let (mixed, transition) = self.mixer.transition_a_to_b()?;
        let pushed = self.process_and_push(&mixed);
        Some((pushed, transition))
    }

    /// Runs WSOLA -> DspPipeline -> SlewResampler and pushes into the lock-free SPSC ring buffer.
    /// Returns the number of samples written (0 if block was silence-skipped).
    pub fn process_and_push(&mut self, interleaved: &[f32]) -> usize {
        let stretched = self.stretcher.process_interleaved(interleaved);
        let mut processed = stretched;
        if !self.dsp.process_interleaved(&mut processed) {
            return 0;
        }
        let resampled = self.resampler.process_interleaved(&processed);
        self.producer.push_slice(&resampled)
    }
}
