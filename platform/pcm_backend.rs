//! Desktop Native PCM `AudioBackend` (`platform/pcm_backend.rs`).
//!
//! Real-Time Audio Thread Contract (`RtAudioRenderCallback::render`):
//! - ZERO heap allocations, ZERO mutex locks, ZERO syscalls, ZERO logging.
//! - Communicates exclusively via lock-free atomics and `SpscConsumer<f32>`.
//! - Applies a 5 ms exponential de-click ramp on play/pause/seek transitions and
//!   64-frame fade-to-zero on ring-buffer underruns.
//!
//! When compiled with `desktop-pcm` on Linux/macOS/Windows, [`PcmAudioBackend::try_start_live_output`]
//! opens the default OS audio output stream via `cpal` (CoreAudio / WASAPI / PipeWire / ALSA),
//! decodes streams via [`UniversalPcmDecoder`] (Symphonia AAC/M4A/FLAC/MP3/Vorbis/ALAC/WAV),
//! processes WSOLA time-stretching, 10-band EQ, ReplayGain, silence skip, and slew resampling
//! through [`PcmEngine`], and streams samples lock-free to the OS hardware callback.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use resonance_contract::{
    AudioBackend, AudioTelemetry, CoreResult, MediaCommand, NowPlayingMetadata, PlayerState,
};
use resonance_core::audio_dsp::{DspConfig, SpscConsumer};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::platform::desktop::SystemMediaControlsBridge;

/// Lock-free real-time render callback state for OS audio output (`cpal` / CoreAudio / WASAPI / PipeWire).
pub struct RtAudioRenderCallback {
    consumer: SpscConsumer<f32>,
    channels: usize,
    sample_rate: u32,
    playing: Arc<AtomicBool>,
    target_gain_bits: Arc<AtomicU64>,
    frames_played: Arc<AtomicU64>,
    current_gain: f32,
    ramp_coeff: f32,
}

impl RtAudioRenderCallback {
    pub fn new(
        consumer: SpscConsumer<f32>,
        sample_rate: u32,
        channels: usize,
        playing: Arc<AtomicBool>,
        target_gain_bits: Arc<AtomicU64>,
        frames_played: Arc<AtomicU64>,
    ) -> Self {
        let sr = sample_rate.max(8_000) as f32;
        // 5 ms exponential de-click time constant
        let tau_samples = (0.005 * sr).max(1.0);
        let ramp_coeff = 1.0 - (-1.0 / tau_samples).exp();
        Self {
            consumer,
            channels: channels.max(1),
            sample_rate: sample_rate.max(8_000),
            playing,
            target_gain_bits,
            frames_played,
            current_gain: 0.0,
            ramp_coeff,
        }
    }

    /// Real-time audio callback entry point.
    ///
    /// Strictly lock-free, allocation-free, syscall-free, and log-free.
    #[inline]
    pub fn render(&mut self, out: &mut [f32]) {
        let is_playing = self.playing.load(Ordering::Relaxed);
        let target_gain = if is_playing {
            f32::from_bits(self.target_gain_bits.load(Ordering::Relaxed) as u32).clamp(0.0, 1.0)
        } else {
            0.0
        };

        if !is_playing && self.current_gain < 1e-5 {
            out.fill(0.0);
            self.current_gain = 0.0;
            return;
        }

        let popped = self.consumer.pop_with_underrun_fade(out, self.channels);
        let ch = self.channels;
        for frame in out.chunks_exact_mut(ch) {
            self.current_gain += (target_gain - self.current_gain) * self.ramp_coeff;
            let g = self.current_gain;
            for s in frame.iter_mut() {
                *s *= g;
            }
        }

        let played = (popped / ch) as u64;
        if played > 0 {
            self.frames_played.fetch_add(played, Ordering::Relaxed);
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
}

#[cfg(all(
    feature = "desktop-pcm",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
enum PcmWorkerCmd {
    LoadTrack {
        generation: u64,
        track: resonance_core::pcm_engine::DecodedPcmTrack,
    },
    SeekMs(u64),
    Stop,
    UpdateDsp(DspConfig),
    /// The part of the user volume above 100%, rendered by `DspPipeline`'s limiter.
    SetVolumeBoost(f32),
    SetSpeed {
        speed: f32,
        preserve_pitch: bool,
    },
    SetSlewRatio(f64),
    Shutdown,
}

/// Desktop Native PCM `AudioBackend` integrating `SystemMediaControlsBridge`, live `cpal`
/// hardware output, Symphonia multi-codec decoding, and lock-free RT telemetry.
pub struct PcmAudioBackend {
    playing: Arc<AtomicBool>,
    target_gain_bits: Arc<AtomicU64>,
    frames_played: Arc<AtomicU64>,
    seek_base_ms: AtomicU64,
    active_generation: Arc<AtomicU64>,
    #[cfg(all(
        feature = "desktop-pcm",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    decode_seq: Arc<AtomicU64>,
    sample_rate: u32,
    active_url: Mutex<Option<String>>,
    last_meta: Mutex<Option<NowPlayingMetadata>>,
    dsp_config: Mutex<DspConfig>,
    media_controls: SystemMediaControlsBridge,
    telemetry_tx: UnboundedSender<AudioTelemetry>,
    telemetry_rx: Mutex<Option<UnboundedReceiver<AudioTelemetry>>>,
    #[cfg(all(
        feature = "desktop-pcm",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    worker_tx: Option<crossbeam_channel::Sender<PcmWorkerCmd>>,
    #[cfg(all(
        feature = "desktop-pcm",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    rt_handle: Option<tokio::runtime::Handle>,
}

impl PcmAudioBackend {
    pub fn new(sample_rate: u32) -> Self {
        Self::with_hwnd(sample_rate, None)
    }

    pub fn with_hwnd(sample_rate: u32, hwnd: Option<*mut c_void>) -> Self {
        let (telemetry_tx, telemetry_rx) = unbounded_channel();
        Self {
            playing: Arc::new(AtomicBool::new(false)),
            target_gain_bits: Arc::new(AtomicU64::new(1.0_f32.to_bits() as u64)),
            frames_played: Arc::new(AtomicU64::new(0)),
            seek_base_ms: AtomicU64::new(0),
            active_generation: Arc::new(AtomicU64::new(0)),
            #[cfg(all(
                feature = "desktop-pcm",
                any(target_os = "linux", target_os = "macos", target_os = "windows")
            ))]
            decode_seq: Arc::new(AtomicU64::new(0)),
            sample_rate: sample_rate.max(8_000),
            active_url: Mutex::new(None),
            last_meta: Mutex::new(None),
            dsp_config: Mutex::new(DspConfig::default()),
            media_controls: SystemMediaControlsBridge::new(hwnd),
            telemetry_tx,
            telemetry_rx: Mutex::new(Some(telemetry_rx)),
            #[cfg(all(
                feature = "desktop-pcm",
                any(target_os = "linux", target_os = "macos", target_os = "windows")
            ))]
            worker_tx: None,
            #[cfg(all(
                feature = "desktop-pcm",
                any(target_os = "linux", target_os = "macos", target_os = "windows")
            ))]
            rt_handle: None,
        }
    }

    /// Attempts to open the default desktop OS audio output device via `cpal` and start
    /// the dedicated `PcmEngine` DSP worker thread. Returns `Err` cleanly on headless systems
    /// or when `desktop-pcm` is disabled so callers can fall back to `NshAudioBackend`.
    #[cfg(all(
        feature = "desktop-pcm",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    pub fn try_start_live_output(
        rt_handle: tokio::runtime::Handle,
        initial_dsp: DspConfig,
    ) -> Result<Self, String> {
        let playing = Arc::new(AtomicBool::new(false));
        let target_gain_bits = Arc::new(AtomicU64::new(1.0_f32.to_bits() as u64));
        let frames_played = Arc::new(AtomicU64::new(0));
        let active_generation = Arc::new(AtomicU64::new(0));
        let (telemetry_tx, telemetry_rx) = unbounded_channel();
        let (worker_tx, worker_rx) = crossbeam_channel::unbounded::<PcmWorkerCmd>();
        let (init_tx, init_rx) = crossbeam_channel::bounded::<Result<(u32, usize), String>>(1);

        let w_playing = playing.clone();
        let w_gain = target_gain_bits.clone();
        let w_frames = frames_played.clone();
        let w_tel = telemetry_tx.clone();
        let w_dsp = initial_dsp.clone();

        std::thread::Builder::new()
            .name("raag-pcm-output".to_owned())
            .spawn(move || {
                run_cpal_worker(
                    w_dsp, w_playing, w_gain, w_frames, w_tel, worker_rx, init_tx,
                );
            })
            .map_err(|e| format!("failed to spawn raag-pcm-output thread: {e}"))?;

        let (sample_rate, _channels) =
            init_rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .map_err(|e| format!("timed out initializing OS audio output: {e}"))??;

        Ok(Self {
            playing,
            target_gain_bits,
            frames_played,
            seek_base_ms: AtomicU64::new(0),
            active_generation,
            decode_seq: Arc::new(AtomicU64::new(0)),
            sample_rate: sample_rate.max(8_000),
            active_url: Mutex::new(None),
            last_meta: Mutex::new(None),
            dsp_config: Mutex::new(initial_dsp),
            media_controls: SystemMediaControlsBridge::new(None),
            telemetry_tx,
            telemetry_rx: Mutex::new(Some(telemetry_rx)),
            worker_tx: Some(worker_tx),
            rt_handle: Some(rt_handle),
        })
    }

    #[cfg(not(all(
        feature = "desktop-pcm",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    )))]
    pub fn try_start_live_output(
        _rt_handle: tokio::runtime::Handle,
        _initial_dsp: DspConfig,
    ) -> Result<Self, String> {
        Err("desktop-pcm feature is not enabled for this target".to_owned())
    }

    pub fn create_rt_callback(
        &self,
        consumer: SpscConsumer<f32>,
        channels: usize,
    ) -> RtAudioRenderCallback {
        RtAudioRenderCallback::new(
            consumer,
            self.sample_rate,
            channels,
            self.playing.clone(),
            self.target_gain_bits.clone(),
            self.frames_played.clone(),
        )
    }

    pub fn set_dsp_config(&self, config: DspConfig) {
        *self.dsp_config.lock().unwrap_or_else(|e| e.into_inner()) = config.clone();
        #[cfg(all(
            feature = "desktop-pcm",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        if let Some(ref tx) = self.worker_tx {
            let _ignored = tx.send(PcmWorkerCmd::UpdateDsp(config)).is_ok();
        }
    }

    pub fn set_playback_speed(&self, speed: f32, preserve_pitch: bool) {
        let clamped = speed.clamp(0.25, 3.0);
        #[cfg(all(
            feature = "desktop-pcm",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        if let Some(ref tx) = self.worker_tx {
            let _ignored = tx
                .send(PcmWorkerCmd::SetSpeed {
                    speed: clamped,
                    preserve_pitch,
                })
                .is_ok();
        }
        #[cfg(not(all(
            feature = "desktop-pcm",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )))]
        {
            let _ = (clamped, preserve_pitch);
        }
    }

    pub fn set_slew_ratio(&self, ratio: f64) {
        #[cfg(all(
            feature = "desktop-pcm",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        if let Some(ref tx) = self.worker_tx {
            let _ignored = tx.send(PcmWorkerCmd::SetSlewRatio(ratio)).is_ok();
        }
        #[cfg(not(all(
            feature = "desktop-pcm",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )))]
        {
            let _ = ratio;
        }
    }

    pub fn dsp_config(&self) -> DspConfig {
        self.dsp_config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn media_controls(&self) -> &SystemMediaControlsBridge {
        &self.media_controls
    }

    fn computed_position_ms(&self) -> u64 {
        let frames = self.frames_played.load(Ordering::Relaxed);
        let elapsed_ms = (frames * 1000) / (self.sample_rate as u64);
        self.seek_base_ms.load(Ordering::Relaxed) + elapsed_ms
    }
}

impl Drop for PcmAudioBackend {
    fn drop(&mut self) {
        #[cfg(all(
            feature = "desktop-pcm",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        if let Some(ref tx) = self.worker_tx {
            let _ignored = tx.send(PcmWorkerCmd::Shutdown).is_ok();
        }
    }
}

#[async_trait]
impl AudioBackend for PcmAudioBackend {
    async fn load_and_play(&self, proxy_url: &str, meta: NowPlayingMetadata) -> CoreResult<()> {
        *self.active_url.lock().unwrap_or_else(|e| e.into_inner()) = Some(proxy_url.to_owned());
        *self.last_meta.lock().unwrap_or_else(|e| e.into_inner()) = Some(meta.clone());
        self.frames_played.store(0, Ordering::SeqCst);
        self.seek_base_ms.store(0, Ordering::SeqCst);
        self.playing.store(true, Ordering::SeqCst);
        self.media_controls.sync_metadata(&meta);
        self.media_controls.sync_playback(true, 0, true);

        #[cfg(all(
            feature = "desktop-pcm",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        if let (Some(worker_tx), Some(rt_handle)) = (&self.worker_tx, &self.rt_handle) {
            let my_seq = self.decode_seq.fetch_add(1, Ordering::SeqCst) + 1;
            let generation = self.active_generation.load(Ordering::SeqCst);
            let _ignored = self
                .telemetry_tx
                .send(AudioTelemetry::Buffering {
                    generation,
                    buffering: true,
                })
                .is_ok();
            spawn_fetch_and_decode(
                rt_handle.clone(),
                proxy_url.to_owned(),
                generation,
                my_seq,
                self.decode_seq.clone(),
                worker_tx.clone(),
                self.telemetry_tx.clone(),
            );
        }

        Ok(())
    }

    async fn play(&self) -> CoreResult<()> {
        self.playing.store(true, Ordering::SeqCst);
        let generation = self.active_generation.load(Ordering::SeqCst);
        let _ignored = self
            .telemetry_tx
            .send(AudioTelemetry::StateChanged {
                generation,
                state: PlayerState::Playing,
            })
            .is_ok();
        let has_track = self
            .active_url
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
            || self
                .last_meta
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some();
        self.media_controls
            .sync_playback(true, self.computed_position_ms(), has_track);
        Ok(())
    }

    async fn pause(&self) -> CoreResult<()> {
        self.playing.store(false, Ordering::SeqCst);
        let generation = self.active_generation.load(Ordering::SeqCst);
        let _ignored = self
            .telemetry_tx
            .send(AudioTelemetry::StateChanged {
                generation,
                state: PlayerState::Paused,
            })
            .is_ok();
        let has_track = self
            .active_url
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
            || self
                .last_meta
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some();
        self.media_controls
            .sync_playback(false, self.computed_position_ms(), has_track);
        Ok(())
    }

    async fn stop(&self) -> CoreResult<()> {
        self.playing.store(false, Ordering::SeqCst);
        self.frames_played.store(0, Ordering::SeqCst);
        self.seek_base_ms.store(0, Ordering::SeqCst);
        #[cfg(all(
            feature = "desktop-pcm",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        {
            self.decode_seq.fetch_add(1, Ordering::SeqCst);
            if let Some(ref tx) = self.worker_tx {
                let _ignored = tx.send(PcmWorkerCmd::Stop).is_ok();
            }
        }
        *self.active_url.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.last_meta.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.media_controls.sync_playback(false, 0, false);
        Ok(())
    }

    async fn seek_ms(&self, position_ms: u64) -> CoreResult<()> {
        self.frames_played.store(0, Ordering::SeqCst);
        self.seek_base_ms.store(position_ms, Ordering::SeqCst);
        #[cfg(all(
            feature = "desktop-pcm",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        if let Some(ref tx) = self.worker_tx {
            let _ignored = tx.send(PcmWorkerCmd::SeekMs(position_ms)).is_ok();
        }
        let has_track = self
            .active_url
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
            || self
                .last_meta
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some();
        self.media_controls.sync_playback(
            self.playing.load(Ordering::SeqCst),
            position_ms,
            has_track,
        );
        Ok(())
    }

    async fn set_volume(&self, volume: f32) -> CoreResult<()> {
        // Up to 100% rides the RT gain ramp on the decoded stream; above 100% is
        // pre-gain into the DSP limiter, so the two multiply back to `volume`.
        let (player_gain, boost) = resonance_contract::split_volume(volume);
        self.target_gain_bits
            .store(player_gain.to_bits() as u64, Ordering::SeqCst);
        #[cfg(all(
            feature = "desktop-pcm",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        if let Some(ref tx) = self.worker_tx {
            let _ignored = tx.send(PcmWorkerCmd::SetVolumeBoost(boost)).is_ok();
        }
        #[cfg(not(all(
            feature = "desktop-pcm",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )))]
        let _ = boost;
        Ok(())
    }

    async fn position_ms(&self) -> u64 {
        self.computed_position_ms()
    }

    async fn update_now_playing(&self, meta: NowPlayingMetadata, playing: bool, position_ms: u64) {
        *self.last_meta.lock().unwrap_or_else(|e| e.into_inner()) = Some(meta.clone());
        self.playing.store(playing, Ordering::SeqCst);
        self.media_controls.sync_metadata(&meta);
        self.media_controls
            .sync_playback(playing, position_ms, true);
    }

    fn take_command_receiver(&self) -> Option<UnboundedReceiver<MediaCommand>> {
        self.media_controls.take_command_receiver()
    }

    fn take_telemetry_receiver(&self) -> Option<UnboundedReceiver<AudioTelemetry>> {
        self.telemetry_rx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    fn set_active_generation(&self, generation: u64) {
        self.active_generation.store(generation, Ordering::SeqCst);
    }
}

#[cfg(all(
    feature = "desktop-pcm",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
fn render_to_i16(rt_cb: &mut RtAudioRenderCallback, scratch: &mut [f32], out: &mut [i16]) {
    let chunk_cap = scratch.len().max(1);
    for out_chunk in out.chunks_mut(chunk_cap) {
        let n = out_chunk.len();
        let buf = &mut scratch[..n];
        rt_cb.render(buf);
        for (dst, &src) in out_chunk.iter_mut().zip(buf.iter()) {
            *dst = (src.clamp(-1.0, 1.0) * (i16::MAX as f32)) as i16;
        }
    }
}

#[cfg(all(
    feature = "desktop-pcm",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
fn render_to_u16(rt_cb: &mut RtAudioRenderCallback, scratch: &mut [f32], out: &mut [u16]) {
    let chunk_cap = scratch.len().max(1);
    for out_chunk in out.chunks_mut(chunk_cap) {
        let n = out_chunk.len();
        let buf = &mut scratch[..n];
        rt_cb.render(buf);
        for (dst, &src) in out_chunk.iter_mut().zip(buf.iter()) {
            let norm = (src.clamp(-1.0, 1.0) * 0.5) + 0.5;
            *dst = (norm * (u16::MAX as f32)) as u16;
        }
    }
}

#[cfg(all(
    feature = "desktop-pcm",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
fn run_cpal_worker(
    initial_dsp: DspConfig,
    playing: Arc<AtomicBool>,
    target_gain_bits: Arc<AtomicU64>,
    frames_played: Arc<AtomicU64>,
    telemetry_tx: UnboundedSender<AudioTelemetry>,
    cmd_rx: crossbeam_channel::Receiver<PcmWorkerCmd>,
    init_tx: crossbeam_channel::Sender<Result<(u32, usize), String>>,
) {
    use cpal::SampleFormat;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use resonance_core::pcm_engine::{
        DecodedPcmTrack, PcmEngine, PcmEngineCommand, PcmEngineConfig,
    };

    let host = cpal::default_host();
    let Some(device) = host.default_output_device() else {
        let _ignored = init_tx
            .send(Err("no default OS audio output device available".to_owned()))
            .is_ok();
        return;
    };
    let supported = match device.default_output_config() {
        Ok(cfg) => cfg,
        Err(err) => {
            let _ignored = init_tx
                .send(Err(format!("default_output_config failed: {err}")))
                .is_ok();
            return;
        }
    };

    let device_sr = supported.sample_rate().max(8_000);
    let device_ch = (supported.channels() as usize).max(1);
    let sample_format = supported.sample_format();
    let stream_cfg = supported.config();

    let (mut engine, consumer) = PcmEngine::new(
        PcmEngineConfig {
            sample_rate: device_sr,
            device_sample_rate: device_sr,
            channels: device_ch,
            ring_capacity_samples: (device_sr as usize) * device_ch,
        },
        &initial_dsp,
    );

    let mut rt_cb = RtAudioRenderCallback::new(
        consumer,
        device_sr,
        device_ch,
        playing.clone(),
        target_gain_bits,
        frames_played.clone(),
    );

    let err_fn = |_err: cpal::Error| {};
    let stream_res = match sample_format {
        SampleFormat::F32 => device.build_output_stream(
            stream_cfg,
            move |data: &mut [f32], _| {
                rt_cb.render(data);
            },
            err_fn,
            None,
        ),
        SampleFormat::I16 => {
            let mut scratch = vec![0.0_f32; 4096 * device_ch];
            device.build_output_stream(
                stream_cfg,
                move |data: &mut [i16], _| {
                    render_to_i16(&mut rt_cb, &mut scratch, data);
                },
                err_fn,
                None,
            )
        }
        SampleFormat::U16 => {
            let mut scratch = vec![0.0_f32; 4096 * device_ch];
            device.build_output_stream(
                stream_cfg,
                move |data: &mut [u16], _| {
                    render_to_u16(&mut rt_cb, &mut scratch, data);
                },
                err_fn,
                None,
            )
        }
        other => {
            let _ignored = init_tx
                .send(Err(format!(
                    "unsupported OS audio sample format: {other:?}"
                )))
                .is_ok();
            return;
        }
    };

    let stream = match stream_res {
        Ok(s) => s,
        Err(err) => {
            let _ignored = init_tx
                .send(Err(format!("build_output_stream failed: {err}")))
                .is_ok();
            return;
        }
    };

    if let Err(err) = stream.play() {
        let _ignored = init_tx
            .send(Err(format!("cpal stream.play failed: {err}")))
            .is_ok();
        return;
    }

    let _ignored = init_tx.send(Ok((device_sr, device_ch))).is_ok();

    let mut active_track: Option<DecodedPcmTrack> = None;
    let mut track_generation: u64 = 0;
    let mut cursor_frame: usize = 0;
    let mut ended_emitted = false;
    let mut last_progress_at = std::time::Instant::now();
    let chunk_frames: usize = 2048;

    loop {
        match cmd_rx.recv_timeout(std::time::Duration::from_millis(5)) {
            Ok(cmd) => match cmd {
                PcmWorkerCmd::LoadTrack { generation, track } => {
                    let normalized = track.into_channel_count(device_ch);
                    let dur_ms = normalized.duration_ms();
                    engine.set_source_sample_rate(normalized.sample_rate);
                    active_track = Some(normalized);
                    track_generation = generation;
                    cursor_frame = 0;
                    ended_emitted = false;
                    engine.reset_boost_tail();
                    frames_played.store(0, Ordering::SeqCst);
                    let _ignored = telemetry_tx
                        .send(AudioTelemetry::Buffering {
                            generation,
                            buffering: false,
                        })
                        .is_ok();
                    let _ignored = telemetry_tx
                        .send(AudioTelemetry::Loaded {
                            generation,
                            duration_ms: dur_ms,
                        })
                        .is_ok();
                    let _ignored = telemetry_tx
                        .send(AudioTelemetry::StateChanged {
                            generation,
                            state: if playing.load(Ordering::Relaxed) {
                                PlayerState::Playing
                            } else {
                                PlayerState::Paused
                            },
                        })
                        .is_ok();
                }
                PcmWorkerCmd::SeekMs(position_ms) => {
                    if let Some(ref tr) = active_track {
                        let total_frames = tr.trimmed_samples().len() / device_ch;
                        let target_frame =
                            ((position_ms.saturating_mul(tr.sample_rate as u64)) / 1000) as usize;
                        cursor_frame = target_frame.min(total_frames);
                        ended_emitted = false;
                    }
                    engine.reset_boost_tail();
                }
                PcmWorkerCmd::Stop => {
                    active_track = None;
                    cursor_frame = 0;
                    ended_emitted = false;
                    engine.reset_boost_tail();
                }
                PcmWorkerCmd::UpdateDsp(cfg) => {
                    engine.apply_command(PcmEngineCommand::UpdateDsp(cfg));
                }
                PcmWorkerCmd::SetVolumeBoost(boost) => {
                    engine.apply_command(PcmEngineCommand::SetVolumeBoost(boost));
                }
                PcmWorkerCmd::SetSpeed {
                    speed,
                    preserve_pitch,
                } => {
                    engine.apply_command(PcmEngineCommand::SetSpeed {
                        speed,
                        preserve_pitch,
                    });
                }
                PcmWorkerCmd::SetSlewRatio(ratio) => {
                    engine.apply_command(PcmEngineCommand::SetSlewRatio(ratio));
                }
                PcmWorkerCmd::Shutdown => break,
            },
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }

        if let Some(ref tr) = active_track {
            let trimmed = tr.trimmed_samples();
            let total_frames = trimmed.len() / device_ch;
            if playing.load(Ordering::Relaxed) && cursor_frame < total_frames {
                let min_free = chunk_frames * device_ch * 4;
                while cursor_frame < total_frames && engine.free_slots() >= min_free {
                    let end_frame = (cursor_frame + chunk_frames).min(total_frames);
                    let start_sample = cursor_frame * device_ch;
                    let end_sample = end_frame * device_ch;
                    let _pushed = engine.process_and_push(&trimmed[start_sample..end_sample]);
                    cursor_frame = end_frame;
                }
            }

            if cursor_frame >= total_frames && !ended_emitted {
                ended_emitted = true;
                // The limiter holds the last few milliseconds; render them now.
                engine.flush_boost_tail();
                let _ignored = telemetry_tx
                    .send(AudioTelemetry::Ended {
                        generation: track_generation,
                    })
                    .is_ok();
            } else if last_progress_at.elapsed() >= std::time::Duration::from_millis(250) {
                last_progress_at = std::time::Instant::now();
                let pos_ms = ((cursor_frame as u64) * 1000) / (tr.sample_rate.max(1) as u64);
                let _ignored = telemetry_tx
                    .send(AudioTelemetry::Progress {
                        generation: track_generation,
                        position_ms: pos_ms,
                        duration_ms: Some(tr.duration_ms()),
                    })
                    .is_ok();
            }
        }
    }

    drop(stream);
}

#[cfg(all(
    feature = "desktop-pcm",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
fn infer_hint_extension(url: &str, content_type: Option<&str>) -> Option<&'static str> {
    if let Some(ct) = content_type {
        let lower = ct.to_ascii_lowercase();
        if lower.contains("mp4") || lower.contains("aac") || lower.contains("m4a") {
            return Some("m4a");
        }
        if lower.contains("flac") {
            return Some("flac");
        }
        if lower.contains("mpeg") || lower.contains("mp3") {
            return Some("mp3");
        }
        if lower.contains("ogg") || lower.contains("vorbis") {
            return Some("ogg");
        }
        if lower.contains("wav") {
            return Some("wav");
        }
        if lower.contains("webm") || lower.contains("matroska") {
            return Some("mkv");
        }
    }
    let path_part = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    for ext in ["m4a", "mp4", "flac", "mp3", "ogg", "wav", "mkv", "aac"] {
        if path_part.ends_with(&format!(".{ext}")) {
            return Some(ext);
        }
    }
    if url.contains("itag=140") || url.contains("itag=141") {
        return Some("m4a");
    }
    None
}

#[cfg(all(
    feature = "desktop-pcm",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
fn spawn_fetch_and_decode(
    rt_handle: tokio::runtime::Handle,
    proxy_url: String,
    generation: u64,
    my_seq: u64,
    decode_seq: Arc<AtomicU64>,
    worker_tx: crossbeam_channel::Sender<PcmWorkerCmd>,
    telemetry_tx: UnboundedSender<AudioTelemetry>,
) {
    rt_handle.spawn(async move {
        let fetch_and_decode = |url: String| async move {
            let (bytes, hint) = if let Some(path_str) = url.strip_prefix("file://") {
                let data = tokio::fs::read(path_str)
                    .await
                    .map_err(|e| format!("local audio read failed: {e}"))?;
                (data, infer_hint_extension(path_str, None))
            } else {
                let client = reqwest::Client::builder()
                    .timeout(std::time::Duration::from_secs(30))
                    .build()
                    .map_err(|e| format!("http client init failed: {e}"))?;
                let resp = client
                    .get(&url)
                    .send()
                    .await
                    .map_err(|e| format!("audio stream request failed: {e}"))?;
                if !resp.status().is_success() {
                    return Err(format!("audio stream HTTP {}", resp.status().as_u16()));
                }
                let ct = resp
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                let hint = infer_hint_extension(&url, ct.as_deref());
                let data = resp
                    .bytes()
                    .await
                    .map_err(|e| format!("audio stream read failed: {e}"))?
                    .to_vec();
                (data, hint)
            };

            tokio::task::spawn_blocking(move || {
                resonance_core::pcm_engine::UniversalPcmDecoder::decode_bytes(bytes, hint)
                    .map_err(|e| e.to_string())
            })
            .await
            .map_err(|e| format!("PCM decode task join failed: {e}"))?
        };

        let mut result = fetch_and_decode(proxy_url.clone()).await;

        // Automatic pure-Rust AAC fallback if the loopback URL served WebM/Opus (`itag=251`).
        if result.is_err() && proxy_url.contains("itag=251") {
            let aac_url = proxy_url.replace("itag=251", "itag=140");
            if let Ok(track) = fetch_and_decode(aac_url).await {
                result = Ok(track);
            }
        }

        if decode_seq.load(Ordering::SeqCst) != my_seq {
            return;
        }

        match result {
            Ok(track) => {
                let _ignored = worker_tx
                    .send(PcmWorkerCmd::LoadTrack { generation, track })
                    .is_ok();
            }
            Err(message) => {
                let _ignored = telemetry_tx
                    .send(AudioTelemetry::Buffering {
                        generation,
                        buffering: false,
                    })
                    .is_ok();
                let _ignored = telemetry_tx
                    .send(AudioTelemetry::Failed {
                        generation,
                        message,
                    })
                    .is_ok();
            }
        }
    });
}
