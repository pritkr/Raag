//! Embedded `libmpv` Desktop Video Backend & Android Media3 Video Bridge.
//!
//! - **Desktop (`desktop-mpv`)**: Links and initializes `libmpv2::Mpv` in-process on a
//!   dedicated background control thread (never blocking the NSH UI thread or Tokio worker).
//!   Supports adaptive A/V (`loadfile` + `audio-add`), WebVTT captions (`sub-add`),
//!   pitch-preserving 2x hold speed (`audio-pitch-correction=yes`), hardware decode
//!   (`hwdec=auto-safe`), audio-only background mode (`vid=no`), fullscreen, and PiP.
//! - **Android (`target_os = "android"`)**: Routes video playback state, background audio
//!   handoff, and Picture-in-Picture controls through the Media3 ExoPlayer bridge.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use async_trait::async_trait;
use resonance_contract::{
    CoreError, CoreResult, PlaybackError, VideoBackend, VideoBackendSnapshot, VideoLoadRequest,
};

#[cfg(all(
    any(target_os = "linux", target_os = "macos", target_os = "windows"),
    feature = "desktop-mpv"
))]
use crossbeam_channel::{Sender, unbounded};

/// Validates that a media or subtitle URL is safe to pass to `libmpv` or Media3.
/// Allows only `https://`, local loopback `http://127.0.0.1` / `http://localhost`,
/// local offline `file://` (without path traversal), or internal `fixture://` URIs.
pub fn is_safe_media_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.len() > 4096 || trimmed.chars().any(|c| c.is_control()) {
        return false;
    }
    if trimmed.starts_with("https://") || trimmed.starts_with("fixture://") {
        return true;
    }
    if let Some(path) = trimmed.strip_prefix("file://") {
        return !path.is_empty() && !path.contains("..");
    }
    if let Some(rest) = trimmed.strip_prefix("http://") {
        let host = rest
            .split(['/', '?', '#'])
            .next()
            .unwrap_or("")
            .split(':')
            .next()
            .unwrap_or("");
        return host == "127.0.0.1" || host == "localhost";
    }
    false
}

#[derive(Debug, Clone)]
struct ClockState {
    backend_name: String,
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
    hwdec_active: bool,
    is_fixture_stream: bool,
    last_tick: Instant,
}

impl ClockState {
    fn new(backend_name: &str) -> Self {
        Self {
            backend_name: backend_name.to_owned(),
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
            hwdec_active: false,
            is_fixture_stream: false,
            last_tick: Instant::now(),
        }
    }

    fn advance(&mut self) {
        let now = Instant::now();
        let elapsed_ms = now.saturating_duration_since(self.last_tick).as_millis() as u64;
        self.last_tick = now;
        if self.is_playing && !self.is_buffering && elapsed_ms > 0 {
            let scaled = ((elapsed_ms as f64) * (self.rate as f64)).round() as u64;
            let next = self.position_ms.saturating_add(scaled);
            self.position_ms = if self.duration_ms > 0 {
                if next >= self.duration_ms {
                    self.is_playing = false;
                    self.duration_ms
                } else {
                    next
                }
            } else {
                next
            };
        }
    }

    fn to_snapshot(&self) -> VideoBackendSnapshot {
        VideoBackendSnapshot {
            backend_name: self.backend_name.clone(),
            video_id: self.video_id.clone(),
            is_playing: self.is_playing,
            is_buffering: self.is_buffering,
            position_ms: self.position_ms,
            duration_ms: self.duration_ms,
            rate: self.rate,
            volume: self.volume,
            is_fullscreen: self.is_fullscreen,
            is_pip: self.is_pip,
            audio_only: self.audio_only,
            hwdec_active: self.hwdec_active,
        }
    }
}

#[cfg(all(
    any(target_os = "linux", target_os = "macos", target_os = "windows"),
    feature = "desktop-mpv"
))]
enum MpvCommand {
    Load(VideoLoadRequest),
    Play,
    Pause,
    Stop,
    SeekMs(u64),
    SetRate(f32),
    SetVolume(f32),
    SetAudioOnly(bool),
    SetCaption(Option<String>),
    SetFullscreen(bool),
    SetPip(bool),
    SyncSnapshot,
}

/// Embedded `libmpv` video backend running `libmpv2::Mpv` on a dedicated non-blocking thread.
pub struct MpvVideoBackend {
    state: Arc<Mutex<ClockState>>,
    #[cfg(all(
        any(target_os = "linux", target_os = "macos", target_os = "windows"),
        feature = "desktop-mpv"
    ))]
    tx: Option<Sender<MpvCommand>>,
    libmpv_active: bool,
}

impl Default for MpvVideoBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl MpvVideoBackend {
    /// Creates an embedded `libmpv` backend. Spawns a dedicated control thread that
    /// initializes `libmpv2::Mpv` with hardware decoding (or `vo=null` in headless CI).
    pub fn new() -> Self {
        let state = Arc::new(Mutex::new(ClockState::new("libmpv")));

        #[cfg(all(
            any(target_os = "linux", target_os = "macos", target_os = "windows"),
            feature = "desktop-mpv"
        ))]
        {
            let (tx, rx) = unbounded::<MpvCommand>();
            let (ready_tx, ready_rx) = crossbeam_channel::bounded::<(bool, bool)>(1);
            let worker_state = Arc::clone(&state);

            let spawn_res = std::thread::Builder::new()
                .name("resonance-libmpv".to_owned())
                .spawn(move || {
                    // macOS and Windows always have a window server; only Linux needs
                    // a compositor environment. `RESONANCE_HEADLESS=1` forces the
                    // `vo=null`/`ao=null` path for CI and headless desktops.
                    let headless_override = std::env::var_os("RESONANCE_HEADLESS")
                        .map(|v| {
                            let v = v.to_string_lossy().trim().to_ascii_lowercase();
                            !matches!(v.as_str(), "" | "0" | "false" | "no" | "off")
                        })
                        .unwrap_or(false);
                    let has_display = if headless_override {
                        false
                    } else if cfg!(any(target_os = "macos", target_os = "windows")) {
                        true
                    } else {
                        std::env::var_os("DISPLAY").is_some()
                            || std::env::var_os("WAYLAND_DISPLAY").is_some()
                    };

                    // libmpv2 implements `SetData` for `String` but not `&str`,
                    // so every textual option has to be owned.
                    let mpv_init = libmpv2::Mpv::with_initializer(|init| {
                        init.set_option("ytdl", String::from("no"))?;
                        init.set_option("terminal", String::from("no"))?;
                        init.set_option("msg-level", String::from("all=error"))?;
                        init.set_option("audio-pitch-correction", String::from("yes"))?;
                        init.set_option("keep-open", String::from("yes"))?;
                        init.set_option("cache", String::from("yes"))?;
                        init.set_option("demuxer-max-bytes", String::from("64MiB"))?;
                        init.set_option("demuxer-max-back-bytes", String::from("32MiB"))?;
                        if has_display {
                            init.set_option("vo", String::from("gpu"))?;
                            init.set_option("hwdec", String::from("auto-safe"))?;
                        } else {
                            init.set_option("vo", String::from("null"))?;
                            init.set_option("ao", String::from("null"))?;
                            init.set_option("hwdec", String::from("no"))?;
                        }
                        Ok(())
                    });

                    let mpv = match mpv_init {
                        Ok(instance) => {
                            let hwdec = instance
                                .get_property::<String>("hwdec-current")
                                .map(|s| !s.is_empty() && s != "no")
                                .unwrap_or(false);
                            if let Ok(mut guard) = worker_state.lock() {
                                guard.backend_name = if has_display {
                                    "libmpv (embedded GPU)".to_owned()
                                } else {
                                    "libmpv (embedded)".to_owned()
                                };
                                guard.hwdec_active = hwdec;
                            }
                            let _ignored = ready_tx.send((true, hwdec)).is_ok();
                            instance
                        }
                        Err(err) => {
                            log::warn!("libmpv init fell back to virtual clock: {err}");
                            if let Ok(mut guard) = worker_state.lock() {
                                guard.backend_name = "libmpv (headless fallback)".to_owned();
                            }
                            let _ignored = ready_tx.send((false, false)).is_ok();
                            return;
                        }
                    };

                    while let Ok(cmd) = rx.recv() {
                        match cmd {
                            MpvCommand::Load(req) => {
                                if req.video_url.starts_with("fixture://") {
                                    let _ignored = mpv.command("stop", &[]).is_ok();
                                    continue;
                                }
                                if let Err(err) =
                                    mpv.command("loadfile", &[&req.video_url, "replace"])
                                {
                                    log::warn!("libmpv loadfile error: {err}");
                                    continue;
                                }
                                if let Some(audio_url) = req.audio_url.as_deref()
                                    && is_safe_media_url(audio_url)
                                    && !audio_url.starts_with("fixture://")
                                {
                                    let _ignored =
                                        mpv.command("audio-add", &[audio_url, "select"]).is_ok();
                                }
                                if let Some(sub_url) = req.caption_url.as_deref()
                                    && is_safe_media_url(sub_url)
                                    && !sub_url.starts_with("fixture://")
                                {
                                    let _ignored =
                                        mpv.command("sub-add", &[sub_url, "select"]).is_ok();
                                }
                                let _ignored = mpv
                                    .set_property(
                                        "vid",
                                        String::from(if req.audio_only { "no" } else { "auto" }),
                                    )
                                    .is_ok();
                                let _ignored =
                                    mpv.set_property("volume", f64::from(req.volume)).is_ok();
                                let rate = (f64::from(req.rate_centi) / 100.0).clamp(0.25, 3.0);
                                let _ignored = mpv.set_property("speed", rate).is_ok();
                                if req.start_position_ms > 0 {
                                    let secs =
                                        format!("{:.3}", req.start_position_ms as f64 / 1000.0);
                                    let _ignored =
                                        mpv.command("seek", &[&secs, "absolute", "exact"]).is_ok();
                                }
                                let _ignored = mpv.set_property("pause", false).is_ok();
                            }
                            MpvCommand::Play => {
                                let _ignored = mpv.set_property("pause", false).is_ok();
                            }
                            MpvCommand::Pause => {
                                let _ignored = mpv.set_property("pause", true).is_ok();
                            }
                            MpvCommand::Stop => {
                                let _ignored = mpv.command("stop", &[]).is_ok();
                            }
                            MpvCommand::SeekMs(ms) => {
                                let secs = format!("{:.3}", ms as f64 / 1000.0);
                                let _ignored =
                                    mpv.command("seek", &[&secs, "absolute", "exact"]).is_ok();
                            }
                            MpvCommand::SetRate(rate) => {
                                let _ignored = mpv
                                    .set_property("speed", f64::from(rate.clamp(0.25, 3.0)))
                                    .is_ok();
                            }
                            MpvCommand::SetVolume(vol) => {
                                let _ignored = mpv
                                    .set_property(
                                        "volume",
                                        f64::from((vol.clamp(0.0, 1.0)) * 100.0),
                                    )
                                    .is_ok();
                            }
                            MpvCommand::SetAudioOnly(audio_only) => {
                                let _ignored = mpv
                                    .set_property(
                                        "vid",
                                        String::from(if audio_only { "no" } else { "auto" }),
                                    )
                                    .is_ok();
                            }
                            MpvCommand::SetCaption(url) => match url {
                                Some(u)
                                    if is_safe_media_url(&u) && !u.starts_with("fixture://") =>
                                {
                                    let _ignored = mpv.command("sub-add", &[&u, "select"]).is_ok();
                                    let _ignored = mpv.set_property("sub-visibility", true).is_ok();
                                }
                                _ => {
                                    let _ignored =
                                        mpv.set_property("sub-visibility", false).is_ok();
                                }
                            },
                            MpvCommand::SetFullscreen(fs) => {
                                let _ignored = mpv.set_property("fullscreen", fs).is_ok();
                            }
                            MpvCommand::SetPip(pip) => {
                                let _ignored = mpv.set_property("ontop", pip).is_ok();
                                let _ignored = mpv.set_property("border", !pip).is_ok();
                            }
                            MpvCommand::SyncSnapshot => {
                                let is_fixture = worker_state
                                    .lock()
                                    .map(|g| g.is_fixture_stream)
                                    .unwrap_or(true);
                                if !is_fixture {
                                    let pos = mpv.get_property::<f64>("time-pos").ok();
                                    let dur = mpv.get_property::<f64>("duration").ok();
                                    let buf = mpv.get_property::<bool>("paused-for-cache").ok();
                                    let hw = mpv
                                        .get_property::<String>("hwdec-current")
                                        .map(|s| !s.is_empty() && s != "no")
                                        .unwrap_or(false);
                                    if let Ok(mut guard) = worker_state.lock() {
                                        if let Some(p) = pos
                                            && p.is_finite()
                                            && p >= 0.0
                                        {
                                            guard.position_ms = (p * 1000.0).round() as u64;
                                        }
                                        if let Some(d) = dur
                                            && d.is_finite()
                                            && d > 0.0
                                        {
                                            guard.duration_ms = (d * 1000.0).round() as u64;
                                        }
                                        if let Some(b) = buf {
                                            guard.is_buffering = b;
                                        }
                                        guard.hwdec_active = hw;
                                    }
                                }
                            }
                        }
                    }
                });

            if spawn_res.is_ok() {
                // Boot runs on the NSH thread, so cap the readiness wait: libmpv
                // normally initializes in well under 100ms, and a slow/hung host
                // falls back to the virtual clock instead of freezing the UI.
                let (ok, _hw) = ready_rx
                    .recv_timeout(std::time::Duration::from_millis(500))
                    .unwrap_or((false, false));
                return Self {
                    state,
                    tx: if ok { Some(tx) } else { None },
                    libmpv_active: ok,
                };
            }
        }

        Self {
            state,
            #[cfg(all(
                any(target_os = "linux", target_os = "macos", target_os = "windows"),
                feature = "desktop-mpv"
            ))]
            tx: None,
            libmpv_active: false,
        }
    }

    /// Returns `true` when the embedded native `libmpv` instance initialized successfully.
    pub fn is_libmpv_active(&self) -> bool {
        self.libmpv_active
    }

    #[cfg(all(
        any(target_os = "linux", target_os = "macos", target_os = "windows"),
        feature = "desktop-mpv"
    ))]
    fn send_cmd(&self, cmd: MpvCommand) {
        if let Some(tx) = &self.tx {
            let _ignored = tx.send(cmd).is_ok();
        }
    }
}

#[async_trait]
impl VideoBackend for MpvVideoBackend {
    fn backend_name(&self) -> &'static str {
        if self.libmpv_active {
            "libmpv (embedded)"
        } else {
            "libmpv (fallback)"
        }
    }

    async fn load_video(&self, req: VideoLoadRequest) -> CoreResult<()> {
        if !is_safe_media_url(&req.video_url) {
            return Err(CoreError::Playback(PlaybackError::BackendUnavailable(
                "rejected unsafe video URL scheme".to_owned(),
            )));
        }
        if let Some(audio) = req.audio_url.as_deref()
            && !is_safe_media_url(audio)
        {
            return Err(CoreError::Playback(PlaybackError::BackendUnavailable(
                "rejected unsafe audio URL scheme".to_owned(),
            )));
        }
        if let Some(caption) = req.caption_url.as_deref()
            && !is_safe_media_url(caption)
        {
            return Err(CoreError::Playback(PlaybackError::BackendUnavailable(
                "rejected unsafe caption URL scheme".to_owned(),
            )));
        }
        let is_fixture = req.video_url.starts_with("fixture://");
        if let Ok(mut guard) = self.state.lock() {
            guard.video_id = Some(req.video_id.clone());
            guard.position_ms = req.start_position_ms;
            guard.is_playing = true;
            guard.is_buffering = false;
            guard.audio_only = req.audio_only;
            guard.volume = (f32::from(req.volume) / 100.0).clamp(0.0, 1.0);
            guard.rate = (f32::from(req.rate_centi) / 100.0).clamp(0.25, 3.0);
            guard.is_fixture_stream = is_fixture;
            guard.last_tick = Instant::now();
        }
        #[cfg(all(
            any(target_os = "linux", target_os = "macos", target_os = "windows"),
            feature = "desktop-mpv"
        ))]
        self.send_cmd(MpvCommand::Load(req));
        Ok(())
    }

    async fn play(&self) -> CoreResult<()> {
        if let Ok(mut guard) = self.state.lock() {
            guard.advance();
            guard.is_playing = true;
        }
        #[cfg(all(
            any(target_os = "linux", target_os = "macos", target_os = "windows"),
            feature = "desktop-mpv"
        ))]
        self.send_cmd(MpvCommand::Play);
        Ok(())
    }

    async fn pause(&self) -> CoreResult<()> {
        if let Ok(mut guard) = self.state.lock() {
            guard.advance();
            guard.is_playing = false;
        }
        #[cfg(all(
            any(target_os = "linux", target_os = "macos", target_os = "windows"),
            feature = "desktop-mpv"
        ))]
        self.send_cmd(MpvCommand::Pause);
        Ok(())
    }

    async fn stop(&self) -> CoreResult<()> {
        if let Ok(mut guard) = self.state.lock() {
            guard.is_playing = false;
            guard.position_ms = 0;
            guard.video_id = None;
        }
        #[cfg(all(
            any(target_os = "linux", target_os = "macos", target_os = "windows"),
            feature = "desktop-mpv"
        ))]
        self.send_cmd(MpvCommand::Stop);
        Ok(())
    }

    async fn seek_ms(&self, position_ms: u64) -> CoreResult<()> {
        if let Ok(mut guard) = self.state.lock() {
            guard.position_ms = position_ms;
            guard.last_tick = Instant::now();
        }
        #[cfg(all(
            any(target_os = "linux", target_os = "macos", target_os = "windows"),
            feature = "desktop-mpv"
        ))]
        self.send_cmd(MpvCommand::SeekMs(position_ms));
        Ok(())
    }

    async fn set_rate(&self, rate: f32) -> CoreResult<()> {
        let clamped = rate.clamp(0.25, 3.0);
        if let Ok(mut guard) = self.state.lock() {
            guard.advance();
            guard.rate = clamped;
        }
        #[cfg(all(
            any(target_os = "linux", target_os = "macos", target_os = "windows"),
            feature = "desktop-mpv"
        ))]
        self.send_cmd(MpvCommand::SetRate(clamped));
        Ok(())
    }

    async fn set_volume(&self, volume: f32) -> CoreResult<()> {
        let clamped = volume.clamp(0.0, 1.0);
        if let Ok(mut guard) = self.state.lock() {
            guard.volume = clamped;
        }
        #[cfg(all(
            any(target_os = "linux", target_os = "macos", target_os = "windows"),
            feature = "desktop-mpv"
        ))]
        self.send_cmd(MpvCommand::SetVolume(clamped));
        Ok(())
    }

    async fn set_audio_only(&self, audio_only: bool) -> CoreResult<()> {
        if let Ok(mut guard) = self.state.lock() {
            guard.audio_only = audio_only;
        }
        #[cfg(all(
            any(target_os = "linux", target_os = "macos", target_os = "windows"),
            feature = "desktop-mpv"
        ))]
        self.send_cmd(MpvCommand::SetAudioOnly(audio_only));
        Ok(())
    }

    async fn set_caption_track(&self, caption_url: Option<String>) -> CoreResult<()> {
        if let Some(url) = caption_url.as_deref()
            && !is_safe_media_url(url)
        {
            return Err(CoreError::Playback(PlaybackError::BackendUnavailable(
                "rejected unsafe caption URL scheme".to_owned(),
            )));
        }
        #[cfg(all(
            any(target_os = "linux", target_os = "macos", target_os = "windows"),
            feature = "desktop-mpv"
        ))]
        self.send_cmd(MpvCommand::SetCaption(caption_url));
        #[cfg(not(all(
            any(target_os = "linux", target_os = "macos", target_os = "windows"),
            feature = "desktop-mpv"
        )))]
        let _ = caption_url;
        Ok(())
    }

    async fn set_fullscreen(&self, fullscreen: bool) -> CoreResult<()> {
        if let Ok(mut guard) = self.state.lock() {
            guard.is_fullscreen = fullscreen;
        }
        #[cfg(all(
            any(target_os = "linux", target_os = "macos", target_os = "windows"),
            feature = "desktop-mpv"
        ))]
        self.send_cmd(MpvCommand::SetFullscreen(fullscreen));
        Ok(())
    }

    async fn set_pip(&self, pip: bool) -> CoreResult<()> {
        if let Ok(mut guard) = self.state.lock() {
            guard.is_pip = pip;
        }
        #[cfg(all(
            any(target_os = "linux", target_os = "macos", target_os = "windows"),
            feature = "desktop-mpv"
        ))]
        self.send_cmd(MpvCommand::SetPip(pip));
        Ok(())
    }

    async fn snapshot(&self) -> VideoBackendSnapshot {
        #[cfg(all(
            any(target_os = "linux", target_os = "macos", target_os = "windows"),
            feature = "desktop-mpv"
        ))]
        self.send_cmd(MpvCommand::SyncSnapshot);

        if let Ok(mut guard) = self.state.lock() {
            if guard.is_fixture_stream || !self.libmpv_active {
                guard.advance();
            }
            return guard.to_snapshot();
        }
        VideoBackendSnapshot::default()
    }
}

/// Android Media3 ExoPlayer video backend bridge.
pub struct AndroidMedia3VideoBackend {
    state: Arc<Mutex<ClockState>>,
    invoker: Arc<dyn super::android::AndroidBridgeInvoker>,
}

impl Default for AndroidMedia3VideoBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl AndroidMedia3VideoBackend {
    pub fn new() -> Self {
        Self::with_invoker(super::android::default_invoker())
    }

    pub fn with_invoker(invoker: Arc<dyn super::android::AndroidBridgeInvoker>) -> Self {
        Self {
            state: Arc::new(Mutex::new(ClockState::new("Media3 ExoPlayer"))),
            invoker,
        }
    }

    fn is_fixture_stream(&self) -> bool {
        self.state
            .lock()
            .map(|guard| guard.is_fixture_stream)
            .unwrap_or(false)
    }
}

#[async_trait]
impl VideoBackend for AndroidMedia3VideoBackend {
    fn backend_name(&self) -> &'static str {
        "Media3 ExoPlayer"
    }

    async fn load_video(&self, req: VideoLoadRequest) -> CoreResult<()> {
        if !is_safe_media_url(&req.video_url) {
            return Err(CoreError::Playback(PlaybackError::BackendUnavailable(
                "rejected unsafe video URL scheme".to_owned(),
            )));
        }
        if let Some(audio_url) = req.audio_url.as_deref()
            && !is_safe_media_url(audio_url)
        {
            return Err(CoreError::Playback(PlaybackError::BackendUnavailable(
                "rejected unsafe audio URL scheme".to_owned(),
            )));
        }
        if let Some(caption_url) = req.caption_url.as_deref()
            && !is_safe_media_url(caption_url)
        {
            return Err(CoreError::Playback(PlaybackError::BackendUnavailable(
                "rejected unsafe caption URL scheme".to_owned(),
            )));
        }
        let is_fixture = req.video_url.starts_with("fixture://");
        if let Ok(mut guard) = self.state.lock() {
            guard.video_id = Some(req.video_id.clone());
            guard.position_ms = req.start_position_ms;
            guard.is_playing = true;
            guard.audio_only = req.audio_only;
            guard.volume = (f32::from(req.volume) / 100.0).clamp(0.0, 1.0);
            guard.rate = (f32::from(req.rate_centi) / 100.0).clamp(0.25, 3.0);
            guard.hwdec_active = true;
            guard.is_fixture_stream = is_fixture;
            guard.last_tick = Instant::now();
        }
        if !is_fixture {
            self.invoker.video_load(&req)?;
        }
        Ok(())
    }

    async fn play(&self) -> CoreResult<()> {
        if let Ok(mut guard) = self.state.lock() {
            guard.advance();
            guard.is_playing = true;
        }
        if !self.is_fixture_stream() {
            self.invoker.video_play()?;
        }
        Ok(())
    }

    async fn pause(&self) -> CoreResult<()> {
        if let Ok(mut guard) = self.state.lock() {
            guard.advance();
            guard.is_playing = false;
        }
        if !self.is_fixture_stream() {
            self.invoker.video_pause()?;
        }
        Ok(())
    }

    async fn stop(&self) -> CoreResult<()> {
        let was_fixture = self.is_fixture_stream();
        if let Ok(mut guard) = self.state.lock() {
            guard.is_playing = false;
            guard.position_ms = 0;
            guard.video_id = None;
            guard.is_fixture_stream = false;
        }
        if !was_fixture {
            self.invoker.video_stop()?;
        }
        Ok(())
    }

    async fn seek_ms(&self, position_ms: u64) -> CoreResult<()> {
        if let Ok(mut guard) = self.state.lock() {
            guard.position_ms = position_ms;
            guard.last_tick = Instant::now();
        }
        if !self.is_fixture_stream() {
            self.invoker.video_seek_ms(position_ms)?;
        }
        Ok(())
    }

    async fn set_rate(&self, rate: f32) -> CoreResult<()> {
        let clamped = rate.clamp(0.25, 3.0);
        if let Ok(mut guard) = self.state.lock() {
            guard.advance();
            guard.rate = clamped;
        }
        if !self.is_fixture_stream() {
            self.invoker.video_set_rate(clamped)?;
        }
        Ok(())
    }

    async fn set_volume(&self, volume: f32) -> CoreResult<()> {
        let clamped = volume.clamp(0.0, 1.0);
        if let Ok(mut guard) = self.state.lock() {
            guard.volume = clamped;
        }
        if !self.is_fixture_stream() {
            self.invoker.video_set_volume(clamped)?;
        }
        Ok(())
    }

    async fn set_audio_only(&self, audio_only: bool) -> CoreResult<()> {
        if let Ok(mut guard) = self.state.lock() {
            guard.audio_only = audio_only;
        }
        if !self.is_fixture_stream() {
            self.invoker.video_set_audio_only(audio_only)?;
        }
        Ok(())
    }

    async fn set_caption_track(&self, caption_url: Option<String>) -> CoreResult<()> {
        if let Some(url) = caption_url.as_deref()
            && !is_safe_media_url(url)
        {
            return Err(CoreError::Playback(PlaybackError::BackendUnavailable(
                "rejected unsafe caption URL scheme".to_owned(),
            )));
        }
        if !self.is_fixture_stream() {
            self.invoker.video_set_caption(caption_url.as_deref())?;
        }
        Ok(())
    }

    async fn set_fullscreen(&self, fullscreen: bool) -> CoreResult<()> {
        if let Ok(mut guard) = self.state.lock() {
            guard.is_fullscreen = fullscreen;
        }
        self.invoker.video_set_fullscreen(fullscreen)?;
        Ok(())
    }

    async fn set_pip(&self, pip: bool) -> CoreResult<()> {
        if let Ok(mut guard) = self.state.lock() {
            guard.is_pip = pip;
        }
        self.invoker.video_set_pip(pip)?;
        Ok(())
    }

    async fn snapshot(&self) -> VideoBackendSnapshot {
        if let Ok(mut guard) = self.state.lock() {
            guard.advance();
            return guard.to_snapshot();
        }
        VideoBackendSnapshot::default()
    }
}
