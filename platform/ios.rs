//! Native iOS Host FFI Bridge (`platform/ios.rs`).
//!
//! Connects Resonance's pure-Rust core to the Swift/Objective-C iOS host in `platform/ios/`:
//! - `AVAudioSession` (`.playback` background audio, interruption & headphone-unplug handling)
//! - `MPRemoteCommandCenter` & `MPNowPlayingInfoCenter` lock-screen / Control Center controls
//! - Keychain Services (`SecItem*`) encrypted `AuthStore` with `FileAuthStore` fallback
//! - `DCAppAttestService` / iOSGuard attestation hook for [`PoTokenProvider`]
//! - Optional CarPlay (`CPTemplateApplicationSceneDelegate`) tab catalog sync
//!
//! Uses a runtime callback table registered by Swift (`raag_ios_register_host_callbacks`)
//! so standalone `cargo build --target aarch64-apple-ios` links with zero undefined symbols.

use std::ffi::{CStr, CString, c_char};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use async_trait::async_trait;
use resonance_contract::{
    AudioBackend, AuthError, AuthSession, AuthStore, CoreResult, CredentialBackendKind,
    MediaCommand, NowPlayingMetadata, PoToken, PoTokenDiagnostics, PoTokenError,
    PoTokenHealthStatus, PoTokenProvider, PoTokenRequest, PoTokenScope, Track,
};
use resonance_core::innertube::FileAuthStore;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// Function-pointer table registered by the Swift iOS host at launch.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct IosHostCallbackTable {
    pub activate_audio_session: Option<extern "C" fn() -> bool>,
    pub load_and_play_url: Option<
        extern "C" fn(
            url: *const c_char,
            title: *const c_char,
            artist: *const c_char,
            duration_ms: u64,
        ) -> bool,
    >,
    pub set_playing: Option<extern "C" fn(playing: bool) -> bool>,
    pub seek_ms: Option<extern "C" fn(position_ms: u64) -> bool>,
    pub set_volume: Option<extern "C" fn(volume: f32) -> bool>,
    pub stop_playback: Option<extern "C" fn() -> bool>,
    pub update_now_playing: Option<
        extern "C" fn(
            title: *const c_char,
            artist: *const c_char,
            album: *const c_char,
            artwork_url: *const c_char,
            duration_ms: u64,
            position_ms: u64,
            playing: bool,
        ),
    >,
    pub keychain_load: Option<extern "C" fn(out_buf: *mut c_char, buf_len: usize) -> isize>,
    pub keychain_save: Option<extern "C" fn(json_utf8: *const c_char) -> bool>,
    pub keychain_clear: Option<extern "C" fn() -> bool>,
    pub app_attest_mint: Option<
        extern "C" fn(binding_utf8: *const c_char, out_buf: *mut c_char, buf_len: usize) -> isize,
    >,
    pub carplay_update_tab:
        Option<extern "C" fn(tab_id: *const c_char, tracks_json: *const c_char)>,
    pub copy_to_pasteboard: Option<extern "C" fn(text_utf8: *const c_char) -> bool>,
}

static IOS_HOST_CALLBACKS: OnceLock<Mutex<IosHostCallbackTable>> = OnceLock::new();
static IOS_MEDIA_CMD_TX: OnceLock<Mutex<Option<UnboundedSender<MediaCommand>>>> = OnceLock::new();

fn callbacks_lock() -> &'static Mutex<IosHostCallbackTable> {
    IOS_HOST_CALLBACKS.get_or_init(|| Mutex::new(IosHostCallbackTable::default()))
}

fn media_cmd_tx_lock() -> &'static Mutex<Option<UnboundedSender<MediaCommand>>> {
    IOS_MEDIA_CMD_TX.get_or_init(|| Mutex::new(None))
}

fn current_callbacks() -> IosHostCallbackTable {
    *callbacks_lock().lock().unwrap_or_else(|e| e.into_inner())
}

/// Registers Swift/Obj-C iOS host callbacks from `RaagIosHostBootstrap.installBridge()`.
#[unsafe(no_mangle)]
pub extern "C" fn raag_ios_register_host_callbacks(table: IosHostCallbackTable) {
    *callbacks_lock().lock().unwrap_or_else(|e| e.into_inner()) = table;
}

/// Dispatches an `MPRemoteCommandCenter`, `AVAudioSession`, or CarPlay command into Rust.
///
/// Command codes:
/// - `1` = Play
/// - `2` = Pause
/// - `3` = TogglePlayPause
/// - `4` = Next
/// - `5` = Previous
/// - `6` = SeekMs (`seek_ms >= 0`)
/// - `7` = Stop
/// - `8` = AudioFocusLostTransient (AVAudioSession interruption began)
/// - `9` = AudioFocusGained (AVAudioSession interruption ended with resume)
/// - `10` = BecomingNoisy (headphone unplug / route change)
#[unsafe(no_mangle)]
pub extern "C" fn raag_ios_dispatch_media_command(cmd_code: i32, seek_ms: i64) -> bool {
    let cmd = match cmd_code {
        1 => MediaCommand::Play,
        2 => MediaCommand::Pause,
        3 => MediaCommand::TogglePlayPause,
        4 => MediaCommand::Next,
        5 => MediaCommand::Previous,
        6 if seek_ms >= 0 => MediaCommand::SeekMs(seek_ms as u64),
        7 => MediaCommand::Stop,
        8 => MediaCommand::AudioFocusLostTransient,
        9 => MediaCommand::AudioFocusGained,
        10 => MediaCommand::BecomingNoisy,
        _ => return false,
    };
    let guard = media_cmd_tx_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(ref tx) = *guard {
        tx.send(cmd).is_ok()
    } else {
        false
    }
}

/// Pushes a CarPlay browse tab (`tab_home`, `tab_downloads`, `tab_library`, `tab_queue`)
/// to `RaagCarPlaySceneDelegate` when running on iOS.
pub fn update_ios_carplay_tab(tab_id: &str, tracks: &[Track]) {
    let cb = current_callbacks();
    let Some(update_fn) = cb.carplay_update_tab else {
        return;
    };
    let Ok(c_tab) = CString::new(tab_id) else {
        return;
    };
    let Ok(json) = serde_json::to_string(tracks) else {
        return;
    };
    let Ok(c_json) = CString::new(json) else {
        return;
    };
    update_fn(c_tab.as_ptr(), c_json.as_ptr());
}

/// Copies UTF-8 text to `UIPasteboard.general` on iOS when the native host is registered.
pub fn copy_to_ios_pasteboard(text: &str) -> Result<(), String> {
    let cb = current_callbacks();
    let Some(copy_fn) = cb.copy_to_pasteboard else {
        return Err("iOS pasteboard callback not registered".to_owned());
    };
    let c_text = CString::new(text).map_err(|_| "clipboard text contains NUL".to_owned())?;
    if copy_fn(c_text.as_ptr()) {
        Ok(())
    } else {
        Err("iOS UIPasteboard copy failed".to_owned())
    }
}

/// Native iOS `AudioBackend` bridging `AVAudioSession`, `AVPlayer`, and `MPRemoteCommandCenter`.
pub struct IosMediaBridge {
    playing: AtomicBool,
    position_ms: AtomicU64,
    cmd_rx: Mutex<Option<UnboundedReceiver<MediaCommand>>>,
}

impl Default for IosMediaBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl IosMediaBridge {
    pub fn new() -> Self {
        let (tx, rx) = unbounded_channel();
        *media_cmd_tx_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(tx);
        if let Some(activate) = current_callbacks().activate_audio_session {
            let _ok = activate();
        }
        Self {
            playing: AtomicBool::new(false),
            position_ms: AtomicU64::new(0),
            cmd_rx: Mutex::new(Some(rx)),
        }
    }
}

#[async_trait]
impl AudioBackend for IosMediaBridge {
    async fn load_and_play(&self, proxy_url: &str, meta: NowPlayingMetadata) -> CoreResult<()> {
        self.playing.store(true, Ordering::SeqCst);
        self.position_ms.store(0, Ordering::SeqCst);
        let cb = current_callbacks();
        if let Some(load_fn) = cb.load_and_play_url
            && let (Ok(c_url), Ok(c_title), Ok(c_artist)) = (
                CString::new(proxy_url),
                CString::new(meta.title.as_str()),
                CString::new(meta.artist.as_str()),
            )
        {
            let _ok = load_fn(
                c_url.as_ptr(),
                c_title.as_ptr(),
                c_artist.as_ptr(),
                meta.duration_ms,
            );
        }
        self.update_now_playing(meta, true, 0).await;
        Ok(())
    }

    async fn play(&self) -> CoreResult<()> {
        self.playing.store(true, Ordering::SeqCst);
        if let Some(f) = current_callbacks().set_playing {
            let _ok = f(true);
        }
        Ok(())
    }

    async fn pause(&self) -> CoreResult<()> {
        self.playing.store(false, Ordering::SeqCst);
        if let Some(f) = current_callbacks().set_playing {
            let _ok = f(false);
        }
        Ok(())
    }

    async fn stop(&self) -> CoreResult<()> {
        self.playing.store(false, Ordering::SeqCst);
        self.position_ms.store(0, Ordering::SeqCst);
        if let Some(f) = current_callbacks().stop_playback {
            let _ok = f();
        }
        Ok(())
    }

    async fn seek_ms(&self, position_ms: u64) -> CoreResult<()> {
        self.position_ms.store(position_ms, Ordering::SeqCst);
        if let Some(f) = current_callbacks().seek_ms {
            let _ok = f(position_ms);
        }
        Ok(())
    }

    async fn set_volume(&self, volume: f32) -> CoreResult<()> {
        // AVPlayer volume is 0.0..=1.0; the boost half needs an AVAudioEngine
        // graph, which `AudioDspCapability` reports as unavailable here.
        let (player_gain, _boost) = resonance_contract::split_volume(volume);
        if let Some(f) = current_callbacks().set_volume {
            let _ok = f(player_gain);
        }
        Ok(())
    }

    async fn position_ms(&self) -> u64 {
        self.position_ms.load(Ordering::Relaxed)
    }

    async fn update_now_playing(&self, meta: NowPlayingMetadata, playing: bool, position_ms: u64) {
        self.playing.store(playing, Ordering::SeqCst);
        self.position_ms.store(position_ms, Ordering::SeqCst);
        if let Some(update_fn) = current_callbacks().update_now_playing
            && let (Ok(c_title), Ok(c_artist), Ok(c_album), Ok(c_art)) = (
                CString::new(meta.title.as_str()),
                CString::new(meta.artist.as_str()),
                CString::new(meta.album.as_deref().unwrap_or("")),
                CString::new(meta.artwork_url.as_deref().unwrap_or("")),
            )
        {
            update_fn(
                c_title.as_ptr(),
                c_artist.as_ptr(),
                c_album.as_ptr(),
                c_art.as_ptr(),
                meta.duration_ms,
                position_ms,
                playing,
            );
        }
    }

    fn take_command_receiver(&self) -> Option<UnboundedReceiver<MediaCommand>> {
        self.cmd_rx.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

/// iOS Keychain Services `AuthStore` (`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`)
/// with automatic encrypted `FileAuthStore` fallback when running headless/simulator tests.
pub struct IosKeychainAuthStore {
    fallback: FileAuthStore,
}

impl IosKeychainAuthStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            fallback: FileAuthStore::new(data_dir),
        }
    }

    pub fn active_backend_kind() -> CredentialBackendKind {
        if current_callbacks().keychain_load.is_some() {
            CredentialBackendKind::OsKeyring
        } else {
            CredentialBackendKind::EncryptedFallbackFile
        }
    }
}

impl AuthStore for IosKeychainAuthStore {
    fn load_session(&self) -> Result<Option<AuthSession>, AuthError> {
        if let Some(load_fn) = current_callbacks().keychain_load {
            let mut buf = vec![0u8; 32 * 1024];
            let written = load_fn(buf.as_mut_ptr() as *mut c_char, buf.len());
            if written > 0 && (written as usize) < buf.len() {
                // SAFETY: Swift wrote a NUL-terminated UTF-8 string within `buf[..=written]`.
                let c_str = unsafe { CStr::from_ptr(buf.as_ptr() as *const c_char) };
                if let Ok(json) = c_str.to_str()
                    && let Ok(session) = serde_json::from_str::<AuthSession>(json)
                {
                    return Ok(Some(session));
                }
            }
        }
        self.fallback.load_session()
    }

    fn save_session(&self, session: &AuthSession) -> Result<(), AuthError> {
        if let Some(save_fn) = current_callbacks().keychain_save
            && let Ok(json) = serde_json::to_string(session)
            && let Ok(c_json) = CString::new(json)
            && save_fn(c_json.as_ptr())
        {
            return Ok(());
        }
        self.fallback.save_session(session)
    }

    fn clear_session(&self) -> Result<(), AuthError> {
        if let Some(clear_fn) = current_callbacks().keychain_clear {
            let _ok = clear_fn();
        }
        self.fallback.clear_session()
    }
}

/// iOS `DCAppAttestService` / iOSGuard PO-token provider hook.
pub struct IosAppAttestPoTokenProvider;

impl Default for IosAppAttestPoTokenProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl IosAppAttestPoTokenProvider {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl PoTokenProvider for IosAppAttestPoTokenProvider {
    async fn mint_token(&self, req: &PoTokenRequest) -> Result<PoToken, PoTokenError> {
        let Some(mint_fn) = current_callbacks().app_attest_mint else {
            return Err(PoTokenError::Unavailable(
                "iOS AppAttest bridge callback not registered".to_owned(),
            ));
        };
        let raw_binding = match req.scope {
            PoTokenScope::Player | PoTokenScope::Subs => req.video_id.as_str(),
            PoTokenScope::Gvs => req.identity_key().unwrap_or(req.video_id.as_str()),
        };
        let binding = raw_binding.trim();
        let c_binding = CString::new(binding)
            .map_err(|_| PoTokenError::MintFailed("invalid content binding".to_owned()))?;
        let mut buf = vec![0u8; 4096];
        let written = mint_fn(
            c_binding.as_ptr(),
            buf.as_mut_ptr() as *mut c_char,
            buf.len(),
        );
        if written <= 0 || (written as usize) >= buf.len() {
            return Err(PoTokenError::MintFailed(
                "DCAppAttestService returned empty attestation".to_owned(),
            ));
        }
        // SAFETY: Swift wrote a NUL-terminated UTF-8 attestation token within `buf[..=written]`.
        let c_str = unsafe { CStr::from_ptr(buf.as_ptr() as *const c_char) };
        let token = c_str
            .to_str()
            .map_err(|_| PoTokenError::MintFailed("non-UTF8 AppAttest token".to_owned()))?
            .to_owned();

        Ok(PoToken {
            value: token,
            scope: req.scope,
            expires_at_unix_secs: resonance_core::unix_secs().saturating_add(6 * 3600),
        })
    }

    fn invalidate(&self, _scope: PoTokenScope) {}

    fn provider_name(&self) -> &'static str {
        "ios-app-attest"
    }

    fn diagnostics(&self) -> PoTokenDiagnostics {
        let ready = current_callbacks().app_attest_mint.is_some();
        PoTokenDiagnostics {
            status: if ready {
                PoTokenHealthStatus::Healthy
            } else {
                PoTokenHealthStatus::DegradedColdStart
            },
            active_provider: self.provider_name().to_owned(),
            detail: if ready {
                "DCAppAttestService iOSGuard bridge active".to_owned()
            } else {
                "iOS AppAttest bridge unavailable (Simulator or host not linked)".to_owned()
            },
            degraded_fallback_active: !ready,
            last_checked_unix_secs: resonance_core::unix_secs(),
        }
    }
}
