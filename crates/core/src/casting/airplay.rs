//! Native macOS AirPlay 2 transport & `AVRoutePickerView` bridge (`crates/core/src/casting/airplay.rs`).
//!
//! On macOS, AirPlay 2 multi-room routing integrates natively with `AVRoutePickerView` and
//! `AVPlayer` external playback via either:
//! 1. A registered in-process Objective-C/Swift [`AirPlayNativeDriver`] (provided by
//!    `platform/macos/RaagAirPlayBridge.m` in signed macOS app bundles), or
//! 2. An automatic JXA / `AVKit` + `AVFoundation` route-picker bridge when running as a
//!    standalone binary on macOS.
//!
//! Non-Apple platforms return a clear `BackendUnavailable` error and focus on Chromecast CastV2
//! and DLNA/UPnP.

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use async_trait::async_trait;
use resonance_contract::{
    CastDevice, CastMediaPayload, CastTransport, CoreError, CoreResult, PlaybackError,
};

/// Native macOS AirPlay 2 driver interface implemented by `platform/macos/RaagAirPlayBridge.m`
/// or a test double.
pub trait AirPlayNativeDriver: Send + Sync {
    /// Presents the macOS `AVRoutePickerView` route picker popover targeting `device_name` (if known).
    fn present_route_picker(&self, device_name: Option<&str>) -> Result<(), String>;
    /// Loads an AAC/M4A HTTP URL into `AVPlayer` with `allowsExternalPlayback = YES`.
    fn load_media(
        &self,
        stream_url: &str,
        start_position_ms: u64,
        autoplay: bool,
    ) -> Result<(), String>;
    fn play(&self) -> Result<(), String>;
    fn pause(&self) -> Result<(), String>;
    fn seek_ms(&self, position_ms: u64) -> Result<(), String>;
    fn set_volume(&self, volume: f32) -> Result<(), String>;
    fn set_muted(&self, muted: bool) -> Result<(), String>;
    fn disconnect(&self) -> Result<(), String>;
}

static NATIVE_AIRPLAY_DRIVER: OnceLock<Mutex<Option<Arc<dyn AirPlayNativeDriver>>>> =
    OnceLock::new();

fn native_driver_slot() -> &'static Mutex<Option<Arc<dyn AirPlayNativeDriver>>> {
    NATIVE_AIRPLAY_DRIVER.get_or_init(|| Mutex::new(None))
}

/// Registers the native Objective-C/AppKit `AVRoutePickerView` driver on macOS app launch.
pub fn register_macos_airplay_driver(driver: Arc<dyn AirPlayNativeDriver>) {
    *native_driver_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(driver);
}

#[derive(Debug, Default)]
struct AirPlaySessionState {
    connected_device: Option<CastDevice>,
    active_url: Option<String>,
    playing: bool,
    base_position_ms: u64,
    position_anchor: Option<Instant>,
    volume: f32,
    muted: bool,
}

impl AirPlaySessionState {
    fn current_position_ms(&self) -> u64 {
        if self.playing
            && let Some(anchor) = self.position_anchor
        {
            return self
                .base_position_ms
                .saturating_add(anchor.elapsed().as_millis() as u64);
        }
        self.base_position_ms
    }
}

pub struct AirPlayTransport {
    state: Mutex<AirPlaySessionState>,
    driver_override: Option<Arc<dyn AirPlayNativeDriver>>,
}

impl std::fmt::Debug for AirPlayTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AirPlayTransport")
            .field("supported", &Self::is_native_picker_supported())
            .finish()
    }
}

impl Default for AirPlayTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl AirPlayTransport {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(AirPlaySessionState {
                volume: 1.0,
                ..AirPlaySessionState::default()
            }),
            driver_override: None,
        }
    }

    pub fn with_driver(driver: Arc<dyn AirPlayNativeDriver>) -> Self {
        Self {
            state: Mutex::new(AirPlaySessionState {
                volume: 1.0,
                ..AirPlaySessionState::default()
            }),
            driver_override: Some(driver),
        }
    }

    pub fn is_native_picker_supported() -> bool {
        cfg!(target_os = "macos")
    }

    fn active_driver(&self) -> Option<Arc<dyn AirPlayNativeDriver>> {
        if let Some(ref driver) = self.driver_override {
            return Some(Arc::clone(driver));
        }
        native_driver_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Triggers macOS native `AVRoutePickerView` either through the registered native driver
    /// or via macOS Cocoa JXA fallback when running without the bundled Obj-C shim.
    pub fn present_native_route_picker(&self, device_name: Option<&str>) -> CoreResult<()> {
        if let Some(driver) = self.active_driver() {
            return driver
                .present_route_picker(device_name)
                .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(e)));
        }

        #[cfg(target_os = "macos")]
        {
            invoke_macos_avroutepicker_jxa().map_err(|e| {
                CoreError::Playback(PlaybackError::BackendUnavailable(format!(
                    "macOS AVRoutePickerView launch failed: {e}"
                )))
            })
        }

        #[cfg(not(target_os = "macos"))]
        {
            let _device_name = device_name;
            Err(CoreError::Playback(PlaybackError::BackendUnavailable(
                "AirPlay 2 sender requires macOS native AVRoutePickerView".to_owned(),
            )))
        }
    }
}

#[cfg(target_os = "macos")]
fn invoke_macos_avroutepicker_jxa() -> Result<(), String> {
    use std::process::{Command, Stdio};

    // Opens the native macOS Sound/AirPlay output picker via AVKit/CoreAudio without shell interpolation.
    let script = concat!(
        "ObjC.import('AppKit');",
        "ObjC.import('AVKit');",
        "var p = $.AVRoutePickerView.alloc.initWithFrame($.NSMakeRect(0,0,32,32));",
        "p.setRoutePickerButtonStyle($.AVRoutePickerViewButtonStylePlain);",
        "var sub = p.subviews;",
        "for (var i = 0; i < sub.count; i++) {",
        "  var v = sub.objectAtIndex(i);",
        "  if (v.respondsToSelector('performClick:')) { v.performClick(null); break; }",
        "}"
    );
    let status = Command::new("osascript")
        .args(["-l", "JavaScript", "-e", script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("osascript exited with {status}"))
    }
}

#[async_trait]
impl CastTransport for AirPlayTransport {
    async fn connect(&self, device: &CastDevice) -> CoreResult<()> {
        if !cfg!(target_os = "macos") && self.active_driver().is_none() {
            return Err(CoreError::Playback(PlaybackError::BackendUnavailable(
                "AirPlay 2 sender requires macOS native AVRoutePickerView".to_owned(),
            )));
        }
        self.present_native_route_picker(Some(&device.name))?;
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.connected_device = Some(device.clone());
        Ok(())
    }

    async fn load_media(&self, payload: CastMediaPayload) -> CoreResult<()> {
        if let Some(driver) = self.active_driver() {
            driver
                .load_media(
                    &payload.stream_url,
                    payload.start_position_ms,
                    payload.autoplay,
                )
                .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(e)))?;
        }
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.active_url = Some(payload.stream_url);
        st.base_position_ms = payload.start_position_ms;
        st.playing = payload.autoplay;
        st.position_anchor = payload.autoplay.then(Instant::now);
        Ok(())
    }

    async fn play(&self) -> CoreResult<()> {
        if let Some(driver) = self.active_driver() {
            driver
                .play()
                .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(e)))?;
        }
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !st.playing {
            st.playing = true;
            st.position_anchor = Some(Instant::now());
        }
        Ok(())
    }

    async fn pause(&self) -> CoreResult<()> {
        if let Some(driver) = self.active_driver() {
            driver
                .pause()
                .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(e)))?;
        }
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.base_position_ms = st.current_position_ms();
        st.playing = false;
        st.position_anchor = None;
        Ok(())
    }

    async fn seek_ms(&self, position_ms: u64) -> CoreResult<()> {
        if let Some(driver) = self.active_driver() {
            driver
                .seek_ms(position_ms)
                .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(e)))?;
        }
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.base_position_ms = position_ms;
        if st.playing {
            st.position_anchor = Some(Instant::now());
        }
        Ok(())
    }

    async fn set_volume(&self, volume: f32) -> CoreResult<()> {
        let clamped = volume.clamp(0.0, 1.0);
        if let Some(driver) = self.active_driver() {
            driver
                .set_volume(clamped)
                .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(e)))?;
        }
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.volume = clamped;
        Ok(())
    }

    async fn set_muted(&self, muted: bool) -> CoreResult<()> {
        if let Some(driver) = self.active_driver() {
            driver
                .set_muted(muted)
                .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(e)))?;
        }
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.muted = muted;
        Ok(())
    }

    async fn poll_status(&self) -> CoreResult<Option<(bool, u64)>> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.connected_device.is_none() && st.active_url.is_none() {
            return Ok(None);
        }
        Ok(Some((st.playing, st.current_position_ms())))
    }

    async fn disconnect(&self) -> CoreResult<()> {
        if let Some(driver) = self.active_driver() {
            driver
                .disconnect()
                .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(e)))?;
        }
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.connected_device = None;
        st.active_url = None;
        st.playing = false;
        st.position_anchor = None;
        Ok(())
    }
}
