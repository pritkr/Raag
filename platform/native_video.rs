//! Native-NSH-video logical backend.
//!
//! The in-app video surface is drawn and decoded by NSH's own `<video>` element
//! (AVPlayerLayer on macOS, MediaPlayer/SurfaceView on Android, GStreamer on Linux).
//! This backend intentionally does **not** open a second player: it only records the
//! load request, transport state, rate and volume so the existing `VideoBackend`
//! contract, diagnostics and tests keep working. Position and duration are reported
//! by the element's `on_progress` / `on_load` events.

use std::sync::Mutex;

use async_trait::async_trait;
use resonance_contract::{
    CoreError, CoreResult, PlaybackError, VideoBackend, VideoBackendSnapshot, VideoLoadRequest,
};

use super::mpv_video::is_safe_media_url;

#[derive(Debug, Clone)]
struct NativeVideoState {
    video_id: Option<String>,
    is_playing: bool,
    is_buffering: bool,
    position_ms: u64,
    duration_ms: u64,
    rate: f32,
    volume: f32,
    is_fullscreen: bool,
    is_pip: bool,
    audio_only: bool,
}

impl Default for NativeVideoState {
    fn default() -> Self {
        Self {
            video_id: None,
            is_playing: false,
            is_buffering: false,
            position_ms: 0,
            duration_ms: 0,
            rate: 1.0,
            volume: 0.85,
            is_fullscreen: false,
            is_pip: false,
            audio_only: false,
        }
    }
}

/// Logical companion for NSH's native `<video>` element.
#[derive(Debug)]
pub struct NativeVideoBackend {
    state: Mutex<NativeVideoState>,
}

impl NativeVideoBackend {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(NativeVideoState::default()),
        }
    }

    fn update(&self, f: impl FnOnce(&mut NativeVideoState)) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut guard);
    }
}

impl Default for NativeVideoBackend {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl VideoBackend for NativeVideoBackend {
    fn backend_name(&self) -> &'static str {
        "nsh-video"
    }

    async fn load_video(&self, req: VideoLoadRequest) -> CoreResult<()> {
        if !is_safe_media_url(&req.video_url) {
            return Err(CoreError::Playback(PlaybackError::BackendUnavailable(
                "unsupported or unsafe video URL".to_owned(),
            )));
        }
        self.update(|s| {
            s.video_id = Some(req.video_id);
            s.is_playing = true;
            s.is_buffering = true;
            s.position_ms = req.start_position_ms;
            s.duration_ms = 0;
            s.rate = f32::from(req.rate_centi) / 100.0;
            s.volume = f32::from(req.volume) / 100.0;
            s.audio_only = req.audio_only;
        });
        Ok(())
    }

    async fn play(&self) -> CoreResult<()> {
        self.update(|s| s.is_playing = true);
        Ok(())
    }

    async fn pause(&self) -> CoreResult<()> {
        self.update(|s| s.is_playing = false);
        Ok(())
    }

    async fn stop(&self) -> CoreResult<()> {
        self.update(|s| {
            s.is_playing = false;
            s.is_buffering = false;
        });
        Ok(())
    }

    async fn seek_ms(&self, position_ms: u64) -> CoreResult<()> {
        self.update(|s| s.position_ms = position_ms);
        Ok(())
    }

    async fn set_rate(&self, rate: f32) -> CoreResult<()> {
        self.update(|s| s.rate = rate.clamp(0.25, 3.0));
        Ok(())
    }

    async fn set_volume(&self, volume: f32) -> CoreResult<()> {
        self.update(|s| s.volume = volume.clamp(0.0, 1.0));
        Ok(())
    }

    async fn set_audio_only(&self, audio_only: bool) -> CoreResult<()> {
        self.update(|s| s.audio_only = audio_only);
        Ok(())
    }

    async fn set_caption_track(&self, _caption_url: Option<String>) -> CoreResult<()> {
        // Captions are rendered from the app's own caption overlay.
        Ok(())
    }

    async fn set_fullscreen(&self, fullscreen: bool) -> CoreResult<()> {
        self.update(|s| s.is_fullscreen = fullscreen);
        Ok(())
    }

    async fn set_pip(&self, pip: bool) -> CoreResult<()> {
        self.update(|s| s.is_pip = pip);
        Ok(())
    }

    async fn snapshot(&self) -> VideoBackendSnapshot {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        VideoBackendSnapshot {
            backend_name: "nsh-video".to_owned(),
            video_id: s.video_id.clone(),
            is_playing: s.is_playing,
            is_buffering: s.is_buffering,
            position_ms: s.position_ms,
            duration_ms: s.duration_ms,
            rate: s.rate,
            volume: s.volume,
            is_fullscreen: s.is_fullscreen,
            is_pip: s.is_pip,
            audio_only: s.audio_only,
            hwdec_active: true,
        }
    }
}
