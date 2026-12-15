//! Android Media Lifecycle, Keystore & Sign-In Bidirectional JNI Bridge (`ResonanceNativeBridge.kt`).
//!
//! Connects Rust `AudioBackend` & `AuthStore` to Kotlin Media3/ExoPlayer (`PlaybackForegroundService.kt`),
//! `KeystoreBridge.kt` (`AndroidKeyStore` AES-256-GCM), and `MainActivity.kt` (`; wv`-stripped WebView).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
#[cfg(target_os = "android")]
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use resonance_contract::{
    AudioBackend, AudioTelemetry, AuthError, AuthSession, AuthStore, CoreError, CoreResult,
    CredentialBackendKind, MediaCommand, NowPlayingMetadata, PlaybackError, PlayerState, PoToken,
    PoTokenDiagnostics, PoTokenError, PoTokenHealthStatus, PoTokenProvider, PoTokenRequest,
    PoTokenScope, VideoLoadRequest,
};
use resonance_core::innertube::FileAuthStore;
use resonance_core::innertube::auth::{extract_cookie, redact_secrets};
use resonance_core::potoken::validate_botguard_binding;
use resonance_core::unix_secs;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub const ANDROID_KEYSTORE_KEY: &str = "ytmusic_auth_session_v1";

// Inbound MediaCommand opcodes — must stay 1:1 with `ResonanceNativeBridge.kt`
pub const CMD_PLAY: i32 = 1;
pub const CMD_PAUSE: i32 = 2;
pub const CMD_TOGGLE_PLAY_PAUSE: i32 = 3;
pub const CMD_NEXT: i32 = 4;
pub const CMD_PREVIOUS: i32 = 5;
pub const CMD_SEEK_MS: i32 = 6;
pub const CMD_BECOMING_NOISY: i32 = 7;
pub const CMD_AUDIO_FOCUS_LOST_TRANSIENT: i32 = 8;
pub const CMD_AUDIO_FOCUS_GAINED: i32 = 9;
pub const CMD_STOP: i32 = 10;

// Inbound ExoPlayer state codes — must stay 1:1 with `ResonanceNativeBridge.kt`
pub const STATE_ERROR: i32 = -1;
pub const STATE_IDLE: i32 = 1;
pub const STATE_BUFFERING: i32 = 2;
pub const STATE_READY: i32 = 3;
pub const STATE_ENDED: i32 = 4;
pub const STATE_PLAYING: i32 = 5;
pub const STATE_PAUSED: i32 = 6;

/// Ensures `<data_dir>/downloads` exists and contains an empty `.nomedia` sentinel
/// so Android `MediaStore` does not index internal app downloads.
pub fn ensure_downloads_dir(data_dir: &Path) -> std::io::Result<PathBuf> {
    let dir = data_dir.join("downloads");
    std::fs::create_dir_all(&dir)?;
    let nomedia = dir.join(".nomedia");
    if !nomedia.exists()
        && let Err(err) = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&nomedia)
    {
        log::debug!("failed to create .nomedia marker: {err}");
    }
    Ok(dir)
}

/// Returns `true` only for `http://127.0.0.1[:port]/...` or `http://localhost[:port]/...`.
pub fn is_loopback_http_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return false;
    }
    let (host, port) = match authority.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    if let Some(p) = port
        && (p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    host == "127.0.0.1" || host == "localhost"
}

/// Recorded outbound bridge calls for deterministic offline verification.
#[derive(Debug, Clone, PartialEq)]
pub enum BridgeCall {
    LoadAndPlay {
        url: String,
        title: String,
        artist: String,
        duration_ms: u64,
        generation: u64,
    },
    Play,
    Pause,
    Stop,
    SeekMs(u64),
    SetVolume(f32),
    SetPlaybackSpeed {
        speed: f32,
        preserve_pitch: bool,
    },
    UpdateMetadata {
        title: String,
        playing: bool,
        position_ms: u64,
    },
    KeystoreWrite {
        key: String,
    },
    KeystoreRead {
        key: String,
    },
    KeystoreDelete {
        key: String,
    },
    LaunchSignInWebView,
    MintBotGuardPoToken {
        identifier: String,
    },
    VideoLoad {
        video_id: String,
        url: String,
        audio_only: bool,
    },
    VideoPlay,
    VideoPause,
    VideoStop,
    VideoSeekMs(u64),
    VideoSetRate(f32),
    VideoSetVolume(f32),
    VideoSetAudioOnly(bool),
    VideoSetCaption(Option<String>),
    VideoSetFullscreen(bool),
    VideoSetPip(bool),
}

/// Telemetry & auth callbacks delivered from Kotlin `ResonanceNativeBridge` into Rust.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AndroidTelemetryEvent {
    Progress {
        generation: u64,
        position_ms: u64,
        duration_ms: u64,
    },
    PlaybackState {
        generation: u64,
        state_code: i32,
        error_msg: Option<String>,
    },
    AuthCookiesCaptured {
        cookie_header: String,
    },
    AuthWebViewCancelled,
}

/// Testable seam abstracting outbound Rust -> Kotlin JNI calls.
pub trait AndroidBridgeInvoker: Send + Sync {
    fn audio_load_and_play(
        &self,
        url: &str,
        meta: &NowPlayingMetadata,
        generation: u64,
    ) -> CoreResult<()>;
    fn audio_play(&self) -> CoreResult<()>;
    fn audio_pause(&self) -> CoreResult<()>;
    fn audio_stop(&self) -> CoreResult<()>;
    fn audio_seek_ms(&self, position_ms: u64) -> CoreResult<()>;
    fn audio_set_volume(&self, volume: f32) -> CoreResult<()>;
    fn audio_set_playback_speed(&self, speed: f32, preserve_pitch: bool) -> CoreResult<()>;
    fn audio_update_metadata(&self, meta: &NowPlayingMetadata, playing: bool, position_ms: u64);

    fn keystore_write(&self, key: &str, plaintext: &str) -> Result<bool, String>;
    fn keystore_read(&self, key: &str) -> Result<Option<String>, String>;
    fn keystore_delete(&self, key: &str) -> Result<(), String>;

    fn launch_sign_in_webview(&self) -> CoreResult<()>;
    fn mint_botguard_po_token(&self, identifier: &str) -> Result<Option<String>, String>;

    fn video_load(&self, _req: &VideoLoadRequest) -> CoreResult<()> {
        Ok(())
    }
    fn video_play(&self) -> CoreResult<()> {
        Ok(())
    }
    fn video_pause(&self) -> CoreResult<()> {
        Ok(())
    }
    fn video_stop(&self) -> CoreResult<()> {
        Ok(())
    }
    fn video_seek_ms(&self, _position_ms: u64) -> CoreResult<()> {
        Ok(())
    }
    fn video_set_rate(&self, _rate: f32) -> CoreResult<()> {
        Ok(())
    }
    fn video_set_volume(&self, _volume: f32) -> CoreResult<()> {
        Ok(())
    }
    fn video_set_audio_only(&self, _audio_only: bool) -> CoreResult<()> {
        Ok(())
    }
    fn video_set_caption(&self, _caption_url: Option<&str>) -> CoreResult<()> {
        Ok(())
    }
    fn video_set_fullscreen(&self, _fullscreen: bool) -> CoreResult<()> {
        Ok(())
    }
    fn video_set_pip(&self, _pip: bool) -> CoreResult<()> {
        Ok(())
    }
}

/// Deterministic in-memory `AndroidBridgeInvoker` used on desktop CI / `cargo test`.
#[derive(Default)]
pub struct MockAndroidBridgeInvoker {
    calls: Mutex<Vec<BridgeCall>>,
    keystore: Mutex<HashMap<String, String>>,
    fail_keystore_write: AtomicBool,
    fail_keystore_read: AtomicBool,
    fail_keystore_delete: AtomicBool,
    botguard_po_token: Mutex<Option<String>>,
    fail_botguard: AtomicBool,
}

impl MockAndroidBridgeInvoker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_keystore_write_failure(&self, fail: bool) {
        self.fail_keystore_write.store(fail, Ordering::SeqCst);
    }

    pub fn set_keystore_read_failure(&self, fail: bool) {
        self.fail_keystore_read.store(fail, Ordering::SeqCst);
    }

    pub fn set_keystore_delete_failure(&self, fail: bool) {
        self.fail_keystore_delete.store(fail, Ordering::SeqCst);
    }

    pub fn set_botguard_po_token(&self, token: Option<String>) {
        *self
            .botguard_po_token
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = token;
    }

    pub fn set_botguard_failure(&self, fail: bool) {
        self.fail_botguard.store(fail, Ordering::SeqCst);
    }

    pub fn calls(&self) -> Vec<BridgeCall> {
        self.calls.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn keystore_snapshot(&self) -> HashMap<String, String> {
        self.keystore
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl AndroidBridgeInvoker for MockAndroidBridgeInvoker {
    fn audio_load_and_play(
        &self,
        url: &str,
        meta: &NowPlayingMetadata,
        generation: u64,
    ) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::LoadAndPlay {
                url: url.to_owned(),
                title: meta.title.clone(),
                artist: meta.artist.clone(),
                duration_ms: meta.duration_ms,
                generation,
            });
        Ok(())
    }

    fn audio_play(&self) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::Play);
        Ok(())
    }

    fn audio_pause(&self) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::Pause);
        Ok(())
    }

    fn audio_stop(&self) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::Stop);
        Ok(())
    }

    fn audio_seek_ms(&self, position_ms: u64) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::SeekMs(position_ms));
        Ok(())
    }

    fn audio_set_volume(&self, volume: f32) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::SetVolume(volume));
        Ok(())
    }

    fn audio_set_playback_speed(&self, speed: f32, preserve_pitch: bool) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::SetPlaybackSpeed {
                speed,
                preserve_pitch,
            });
        Ok(())
    }

    fn audio_update_metadata(&self, meta: &NowPlayingMetadata, playing: bool, position_ms: u64) {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::UpdateMetadata {
                title: meta.title.clone(),
                playing,
                position_ms,
            });
    }

    fn keystore_write(&self, key: &str, plaintext: &str) -> Result<bool, String> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::KeystoreWrite {
                key: key.to_owned(),
            });
        if self.fail_keystore_write.load(Ordering::SeqCst) {
            return Err("simulated hardware keystore write failure".to_owned());
        }
        self.keystore
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.to_owned(), plaintext.to_owned());
        Ok(true)
    }

    fn keystore_read(&self, key: &str) -> Result<Option<String>, String> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::KeystoreRead {
                key: key.to_owned(),
            });
        if self.fail_keystore_read.load(Ordering::SeqCst) {
            return Err("simulated hardware keystore read failure".to_owned());
        }
        Ok(self
            .keystore
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .cloned())
    }

    fn keystore_delete(&self, key: &str) -> Result<(), String> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::KeystoreDelete {
                key: key.to_owned(),
            });
        if self.fail_keystore_delete.load(Ordering::SeqCst) {
            return Err("simulated hardware keystore delete failure".to_owned());
        }
        self.keystore
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
        Ok(())
    }

    fn launch_sign_in_webview(&self) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::LaunchSignInWebView);
        Ok(())
    }

    fn mint_botguard_po_token(&self, identifier: &str) -> Result<Option<String>, String> {
        self.calls.lock().unwrap_or_else(|e| e.into_inner()).push(
            BridgeCall::MintBotGuardPoToken {
                identifier: identifier.to_owned(),
            },
        );
        if self.fail_botguard.load(Ordering::SeqCst) {
            return Err("simulated android BotGuard WebView failure".to_owned());
        }
        Ok(self
            .botguard_po_token
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone())
    }

    fn video_load(&self, req: &VideoLoadRequest) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::VideoLoad {
                video_id: req.video_id.clone(),
                url: req.video_url.clone(),
                audio_only: req.audio_only,
            });
        Ok(())
    }

    fn video_play(&self) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::VideoPlay);
        Ok(())
    }

    fn video_pause(&self) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::VideoPause);
        Ok(())
    }

    fn video_stop(&self) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::VideoStop);
        Ok(())
    }

    fn video_seek_ms(&self, position_ms: u64) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::VideoSeekMs(position_ms));
        Ok(())
    }

    fn video_set_rate(&self, rate: f32) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::VideoSetRate(rate));
        Ok(())
    }

    fn video_set_volume(&self, volume: f32) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::VideoSetVolume(volume));
        Ok(())
    }

    fn video_set_audio_only(&self, audio_only: bool) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::VideoSetAudioOnly(audio_only));
        Ok(())
    }

    fn video_set_caption(&self, caption_url: Option<&str>) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::VideoSetCaption(
                caption_url.map(ToOwned::to_owned),
            ));
        Ok(())
    }

    fn video_set_fullscreen(&self, fullscreen: bool) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::VideoSetFullscreen(fullscreen));
        Ok(())
    }

    fn video_set_pip(&self, pip: bool) -> CoreResult<()> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(BridgeCall::VideoSetPip(pip));
        Ok(())
    }
}

#[cfg(target_os = "android")]
struct AndroidJniHost {
    vm: jni::JavaVM,
    bridge_class: jni::objects::Global<jni::objects::JClass<'static>>,
    _files_dir: String,
    _cache_dir: String,
}

#[cfg(target_os = "android")]
static ANDROID_JNI_HOST: OnceLock<AndroidJniHost> = OnceLock::new();

/// `true` once the Kotlin host has installed its JNI bridge.
///
/// `nsh package` APKs run NSH's generic `AppActivity` without the optional
/// Gradle host, so Android falls back to NSH's native audio player instead of
/// failing every playback attempt with `AndroidJniHost not initialized`.
#[cfg(target_os = "android")]
pub fn android_jni_host_available() -> bool {
    ANDROID_JNI_HOST.get().is_some()
}

#[cfg(target_os = "android")]
pub struct JniBridgeInvoker;

/// Bridges [`jni::errors::Error`] into the string errors used by [`AndroidBridgeInvoker`].
#[cfg(target_os = "android")]
#[derive(Debug)]
struct JniBridgeError(String);

#[cfg(target_os = "android")]
impl From<jni::errors::Error> for JniBridgeError {
    fn from(err: jni::errors::Error) -> Self {
        Self(redact_secrets(&format!("JNI error: {err}")))
    }
}

#[cfg(target_os = "android")]
impl JniBridgeInvoker {
    pub fn new() -> Self {
        Self
    }

    fn with_env<F, R>(&self, f: F) -> Result<R, String>
    where
        F: FnOnce(&mut jni::Env<'_>, &jni::objects::JClass<'_>) -> Result<R, String>,
    {
        let host = ANDROID_JNI_HOST
            .get()
            .ok_or_else(|| "AndroidJniHost not initialized".to_owned())?;
        let cls: &jni::objects::JClass<'_> = &host.bridge_class;
        host.vm
            .attach_current_thread(|env| -> Result<Result<R, String>, JniBridgeError> {
                let result = env
                    .with_local_frame(32, |frame_env| -> jni::errors::Result<Result<R, String>> {
                        Ok(f(frame_env, cls))
                    })
                    .map_err(JniBridgeError::from)?;
                if env.exception_check() {
                    let _ = env.exception_clear();
                    return Err(JniBridgeError(
                        "Kotlin JNI call threw an exception".to_owned(),
                    ));
                }
                Ok(result)
            })
            .map_err(|e| e.0)?
    }
}

#[cfg(target_os = "android")]
impl AndroidBridgeInvoker for JniBridgeInvoker {
    fn audio_load_and_play(
        &self,
        url: &str,
        meta: &NowPlayingMetadata,
        generation: u64,
    ) -> CoreResult<()> {
        self.with_env(|env, cls| {
            let j_url = env
                .new_string(url)
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let j_title = env
                .new_string(&meta.title)
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let j_artist = env
                .new_string(&meta.artist)
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let j_album = env
                .new_string(meta.album.as_deref().unwrap_or(""))
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let j_artwork = env
                .new_string(meta.artwork_url.as_deref().unwrap_or(""))
                .map_err(|e| redact_secrets(&e.to_string()))?;
            env.call_static_method(
                cls,
                jni::jni_str!("audioLoadAndPlay"),
                jni::jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;JJ)V"),
                &[
                    jni::JValue::Object(&j_url),
                    jni::JValue::Object(&j_title),
                    jni::JValue::Object(&j_artist),
                    jni::JValue::Object(&j_album),
                    jni::JValue::Object(&j_artwork),
                    jni::JValue::Long(meta.duration_ms as i64),
                    jni::JValue::Long(generation as i64),
                ],
            )
            .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
        .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(redact_secrets(&e))))
    }

    fn audio_play(&self) -> CoreResult<()> {
        self.with_env(|env, cls| {
            env.call_static_method(cls, jni::jni_str!("audioPlay"), jni::jni_sig!("()V"), &[])
                .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
        .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(redact_secrets(&e))))
    }

    fn audio_pause(&self) -> CoreResult<()> {
        self.with_env(|env, cls| {
            env.call_static_method(cls, jni::jni_str!("audioPause"), jni::jni_sig!("()V"), &[])
                .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
        .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(redact_secrets(&e))))
    }

    fn audio_stop(&self) -> CoreResult<()> {
        self.with_env(|env, cls| {
            env.call_static_method(cls, jni::jni_str!("audioStop"), jni::jni_sig!("()V"), &[])
                .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
        .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(redact_secrets(&e))))
    }

    fn audio_seek_ms(&self, position_ms: u64) -> CoreResult<()> {
        self.with_env(|env, cls| {
            env.call_static_method(
                cls,
                jni::jni_str!("audioSeekMs"),
                jni::jni_sig!("(J)V"),
                &[jni::JValue::Long(position_ms as i64)],
            )
            .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
        .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(redact_secrets(&e))))
    }

    fn audio_set_volume(&self, volume: f32) -> CoreResult<()> {
        self.with_env(|env, cls| {
            env.call_static_method(
                cls,
                jni::jni_str!("audioSetVolume"),
                jni::jni_sig!("(F)V"),
                &[jni::JValue::Float(volume)],
            )
            .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
        .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(redact_secrets(&e))))
    }

    fn audio_set_playback_speed(&self, speed: f32, preserve_pitch: bool) -> CoreResult<()> {
        self.with_env(|env, cls| {
            env.call_static_method(
                cls,
                jni::jni_str!("audioSetPlaybackSpeed"),
                jni::jni_sig!("(FZ)V"),
                &[jni::JValue::Float(speed), jni::JValue::Bool(preserve_pitch)],
            )
            .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
        .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(redact_secrets(&e))))
    }

    fn audio_update_metadata(&self, meta: &NowPlayingMetadata, playing: bool, position_ms: u64) {
        let _ = self.with_env(|env, cls| {
            let j_title = env
                .new_string(&meta.title)
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let j_artist = env
                .new_string(&meta.artist)
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let j_album = env
                .new_string(meta.album.as_deref().unwrap_or(""))
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let j_artwork = env
                .new_string(meta.artwork_url.as_deref().unwrap_or(""))
                .map_err(|e| redact_secrets(&e.to_string()))?;
            env.call_static_method(
                cls,
                jni::jni_str!("audioUpdateMetadata"),
                jni::jni_sig!(
                    "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;ZJ)V"
                ),
                &[
                    jni::JValue::Object(&j_title),
                    jni::JValue::Object(&j_artist),
                    jni::JValue::Object(&j_album),
                    jni::JValue::Object(&j_artwork),
                    jni::JValue::Bool(playing),
                    jni::JValue::Long(position_ms as i64),
                ],
            )
            .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        });
    }

    fn keystore_write(&self, key: &str, plaintext: &str) -> Result<bool, String> {
        self.with_env(|env, cls| {
            let j_key = env
                .new_string(key)
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let j_val = env
                .new_string(plaintext)
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let res = env
                .call_static_method(
                    cls,
                    jni::jni_str!("keystoreWrite"),
                    jni::jni_sig!("(Ljava/lang/String;Ljava/lang/String;)Z"),
                    &[jni::JValue::Object(&j_key), jni::JValue::Object(&j_val)],
                )
                .map_err(|e| redact_secrets(&e.to_string()))?;
            res.z().map_err(|e| redact_secrets(&e.to_string()))
        })
    }

    fn keystore_read(&self, key: &str) -> Result<Option<String>, String> {
        self.with_env(|env, cls| {
            let j_key = env
                .new_string(key)
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let res = env
                .call_static_method(
                    cls,
                    jni::jni_str!("keystoreRead"),
                    jni::jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"),
                    &[jni::JValue::Object(&j_key)],
                )
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let obj = res.l().map_err(|e| redact_secrets(&e.to_string()))?;
            if obj.is_null() {
                return Ok(None);
            }
            let jstr = env
                .cast_local::<jni::objects::JString>(obj)
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let rust_str = jstr
                .try_to_string(env)
                .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(Some(rust_str))
        })
    }

    fn keystore_delete(&self, key: &str) -> Result<(), String> {
        self.with_env(|env, cls| {
            let j_key = env
                .new_string(key)
                .map_err(|e| redact_secrets(&e.to_string()))?;
            env.call_static_method(
                cls,
                jni::jni_str!("keystoreDelete"),
                jni::jni_sig!("(Ljava/lang/String;)V"),
                &[jni::JValue::Object(&j_key)],
            )
            .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
    }

    fn launch_sign_in_webview(&self) -> CoreResult<()> {
        self.with_env(|env, cls| {
            env.call_static_method(
                cls,
                jni::jni_str!("launchSignInWebView"),
                jni::jni_sig!("()V"),
                &[],
            )
            .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
        .map_err(|e| CoreError::Auth(AuthError::Keystore(redact_secrets(&e))))
    }

    fn mint_botguard_po_token(&self, identifier: &str) -> Result<Option<String>, String> {
        self.with_env(|env, cls| {
            let j_ident = env
                .new_string(identifier)
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let res = env
                .call_static_method(
                    cls,
                    jni::jni_str!("mintBotGuardPoToken"),
                    jni::jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"),
                    &[jni::JValue::Object(&j_ident)],
                )
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let obj = res.l().map_err(|e| redact_secrets(&e.to_string()))?;
            if obj.is_null() {
                return Ok(None);
            }
            let jstr = env
                .cast_local::<jni::objects::JString>(obj)
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let rust_str = jstr
                .try_to_string(env)
                .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(Some(rust_str))
        })
    }

    fn video_load(&self, req: &VideoLoadRequest) -> CoreResult<()> {
        self.with_env(|env, cls| {
            let j_id = env
                .new_string(&req.video_id)
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let j_title = env
                .new_string(&req.title)
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let j_channel = env
                .new_string(&req.channel_name)
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let j_video_url = env
                .new_string(&req.video_url)
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let j_audio_url = env
                .new_string(req.audio_url.as_deref().unwrap_or(""))
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let j_caption_url = env
                .new_string(req.caption_url.as_deref().unwrap_or(""))
                .map_err(|e| redact_secrets(&e.to_string()))?;
            let volume = (f32::from(req.volume) / 100.0).clamp(0.0, 1.0);
            let rate = (f32::from(req.rate_centi) / 100.0).clamp(0.25, 3.0);
            env.call_static_method(
                cls,
                jni::jni_str!("videoLoad"),
                jni::jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;JZFF)V"),
                &[
                    jni::JValue::Object(&j_id),
                    jni::JValue::Object(&j_title),
                    jni::JValue::Object(&j_channel),
                    jni::JValue::Object(&j_video_url),
                    jni::JValue::Object(&j_audio_url),
                    jni::JValue::Object(&j_caption_url),
                    jni::JValue::Long(req.start_position_ms as i64),
                    jni::JValue::Bool(req.audio_only),
                    jni::JValue::Float(volume),
                    jni::JValue::Float(rate),
                ],
            )
            .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
        .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(redact_secrets(&e))))
    }

    fn video_play(&self) -> CoreResult<()> {
        self.with_env(|env, cls| {
            env.call_static_method(cls, jni::jni_str!("videoPlay"), jni::jni_sig!("()V"), &[])
                .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
        .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(redact_secrets(&e))))
    }

    fn video_pause(&self) -> CoreResult<()> {
        self.with_env(|env, cls| {
            env.call_static_method(cls, jni::jni_str!("videoPause"), jni::jni_sig!("()V"), &[])
                .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
        .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(redact_secrets(&e))))
    }

    fn video_stop(&self) -> CoreResult<()> {
        self.with_env(|env, cls| {
            env.call_static_method(cls, jni::jni_str!("videoStop"), jni::jni_sig!("()V"), &[])
                .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
        .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(redact_secrets(&e))))
    }

    fn video_seek_ms(&self, position_ms: u64) -> CoreResult<()> {
        self.with_env(|env, cls| {
            env.call_static_method(
                cls,
                jni::jni_str!("videoSeekMs"),
                jni::jni_sig!("(J)V"),
                &[jni::JValue::Long(position_ms as i64)],
            )
            .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
        .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(redact_secrets(&e))))
    }

    fn video_set_rate(&self, rate: f32) -> CoreResult<()> {
        self.with_env(|env, cls| {
            env.call_static_method(
                cls,
                jni::jni_str!("videoSetRate"),
                jni::jni_sig!("(F)V"),
                &[jni::JValue::Float(rate.clamp(0.25, 3.0))],
            )
            .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
        .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(redact_secrets(&e))))
    }

    fn video_set_volume(&self, volume: f32) -> CoreResult<()> {
        self.with_env(|env, cls| {
            env.call_static_method(
                cls,
                jni::jni_str!("videoSetVolume"),
                jni::jni_sig!("(F)V"),
                &[jni::JValue::Float(volume.clamp(0.0, 1.0))],
            )
            .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
        .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(redact_secrets(&e))))
    }

    fn video_set_audio_only(&self, audio_only: bool) -> CoreResult<()> {
        self.with_env(|env, cls| {
            env.call_static_method(
                cls,
                jni::jni_str!("videoSetAudioOnly"),
                jni::jni_sig!("(Z)V"),
                &[jni::JValue::Bool(audio_only)],
            )
            .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
        .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(redact_secrets(&e))))
    }

    fn video_set_caption(&self, caption_url: Option<&str>) -> CoreResult<()> {
        self.with_env(|env, cls| {
            let j_url = env
                .new_string(caption_url.unwrap_or(""))
                .map_err(|e| redact_secrets(&e.to_string()))?;
            env.call_static_method(
                cls,
                jni::jni_str!("videoSetCaption"),
                jni::jni_sig!("(Ljava/lang/String;)V"),
                &[jni::JValue::Object(&j_url)],
            )
            .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
        .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(redact_secrets(&e))))
    }

    fn video_set_fullscreen(&self, fullscreen: bool) -> CoreResult<()> {
        self.with_env(|env, cls| {
            env.call_static_method(
                cls,
                jni::jni_str!("videoSetFullscreen"),
                jni::jni_sig!("(Z)V"),
                &[jni::JValue::Bool(fullscreen)],
            )
            .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
        .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(redact_secrets(&e))))
    }

    fn video_set_pip(&self, pip: bool) -> CoreResult<()> {
        self.with_env(|env, cls| {
            env.call_static_method(
                cls,
                jni::jni_str!("videoSetPip"),
                jni::jni_sig!("(Z)V"),
                &[jni::JValue::Bool(pip)],
            )
            .map_err(|e| redact_secrets(&e.to_string()))?;
            Ok(())
        })
        .map_err(|e| CoreError::Playback(PlaybackError::BackendUnavailable(redact_secrets(&e))))
    }
}

pub(crate) fn default_invoker() -> Arc<dyn AndroidBridgeInvoker> {
    #[cfg(target_os = "android")]
    {
        Arc::new(JniBridgeInvoker::new())
    }
    #[cfg(not(target_os = "android"))]
    {
        Arc::new(MockAndroidBridgeInvoker::new())
    }
}

static ANDROID_CMD_TX: Mutex<Option<UnboundedSender<MediaCommand>>> = Mutex::new(None);
static ANDROID_TELEMETRY_TX: Mutex<Option<UnboundedSender<AudioTelemetry>>> = Mutex::new(None);
static ANDROID_AUTH_COOKIE_TX: Mutex<Option<UnboundedSender<String>>> = Mutex::new(None);
static ANDROID_ACTIVE_GENERATION: AtomicU64 = AtomicU64::new(0);
static ANDROID_REPORTED_POSITION_MS: AtomicU64 = AtomicU64::new(0);
static ANDROID_REPORTED_DURATION_MS: AtomicU64 = AtomicU64::new(0);
static ANDROID_REPORTED_PLAYING: AtomicBool = AtomicBool::new(false);

/// Decodes an ExoPlayer state code from Kotlin `PlaybackForegroundService` into
/// a platform-agnostic [`AudioTelemetry`] event.
pub fn decode_android_playback_state(
    generation: u64,
    state_code: i32,
    error_msg: Option<String>,
) -> Option<AudioTelemetry> {
    match state_code {
        2 => Some(AudioTelemetry::Buffering {
            generation,
            buffering: true,
        }),
        3 => Some(AudioTelemetry::Buffering {
            generation,
            buffering: false,
        }),
        4 => Some(AudioTelemetry::Ended { generation }),
        5 => Some(AudioTelemetry::StateChanged {
            generation,
            state: PlayerState::Playing,
        }),
        6 => Some(AudioTelemetry::StateChanged {
            generation,
            state: PlayerState::Paused,
        }),
        -1 => Some(AudioTelemetry::Failed {
            generation,
            message: error_msg.unwrap_or_else(|| "Android Media3 playback error".to_owned()),
        }),
        _ => None,
    }
}

/// Registers and returns a fresh receiver for WebView-captured YouTube Music sign-in cookies.
pub fn subscribe_android_auth_cookies() -> UnboundedReceiver<String> {
    let (tx, rx) = unbounded_channel();
    *ANDROID_AUTH_COOKIE_TX
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(tx);
    rx
}

pub struct AndroidMediaBridge {
    invoker: Arc<dyn AndroidBridgeInvoker>,
    generation: AtomicU64,
    external_generation: AtomicU64,
    external_generation_pending: AtomicBool,
    playing: AtomicBool,
    position_ms: AtomicU64,
    active_url: Mutex<Option<String>>,
    cmd_rx: Mutex<Option<UnboundedReceiver<MediaCommand>>>,
    telemetry_rx: Mutex<Option<UnboundedReceiver<AudioTelemetry>>>,
    auth_cookie_rx: Mutex<Option<UnboundedReceiver<String>>>,
}

impl AndroidMediaBridge {
    pub fn new() -> Self {
        Self::with_invoker(default_invoker())
    }

    pub fn with_invoker(invoker: Arc<dyn AndroidBridgeInvoker>) -> Self {
        let (tx, rx) = unbounded_channel();
        *ANDROID_CMD_TX.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
        let (tel_tx, tel_rx) = unbounded_channel();
        *ANDROID_TELEMETRY_TX
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(tel_tx);
        let auth_rx = subscribe_android_auth_cookies();
        Self {
            invoker,
            generation: AtomicU64::new(0),
            external_generation: AtomicU64::new(0),
            external_generation_pending: AtomicBool::new(false),
            playing: AtomicBool::new(false),
            position_ms: AtomicU64::new(0),
            active_url: Mutex::new(None),
            cmd_rx: Mutex::new(Some(rx)),
            telemetry_rx: Mutex::new(Some(tel_rx)),
            auth_cookie_rx: Mutex::new(Some(auth_rx)),
        }
    }

    pub fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub fn take_auth_cookie_receiver(&self) -> Option<UnboundedReceiver<String>> {
        self.auth_cookie_rx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    /// Invoked from Kotlin `ResonanceNativeBridge` (MediaSession / BecomingNoisy / AudioFocus).
    pub fn dispatch_from_jni(cmd: MediaCommand) {
        if let Some(tx) = ANDROID_CMD_TX
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            let _sent = tx.send(cmd).is_ok();
        }
    }

    pub fn dispatch_audio_telemetry_from_jni(event: AudioTelemetry) {
        if let Some(tx) = ANDROID_TELEMETRY_TX
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            let _sent = tx.send(event).is_ok();
        }
    }

    pub fn dispatch_auth_cookies_from_jni(cookie_header: String) {
        if let Some(tx) = ANDROID_AUTH_COOKIE_TX
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            let _sent = tx.send(cookie_header).is_ok();
        }
    }

    pub fn dispatch_telemetry_from_jni(event: AndroidTelemetryEvent) {
        match event {
            AndroidTelemetryEvent::Progress {
                generation,
                position_ms,
                duration_ms,
            } => Self::dispatch_audio_telemetry_from_jni(AudioTelemetry::Progress {
                generation,
                position_ms,
                duration_ms: (duration_ms > 0).then_some(duration_ms),
            }),
            AndroidTelemetryEvent::PlaybackState {
                generation,
                state_code,
                error_msg,
            } => {
                if let Some(tel) = decode_android_playback_state(generation, state_code, error_msg)
                {
                    Self::dispatch_audio_telemetry_from_jni(tel);
                }
            }
            AndroidTelemetryEvent::AuthCookiesCaptured { cookie_header } => {
                Self::dispatch_auth_cookies_from_jni(cookie_header);
            }
            AndroidTelemetryEvent::AuthWebViewCancelled => {
                log::info!("android auth webview sign-in cancelled");
            }
        }
    }

    pub async fn set_playback_speed(&self, speed: f32, preserve_pitch: bool) -> CoreResult<()> {
        self.invoker.audio_set_playback_speed(speed, preserve_pitch)
    }

    pub fn launch_sign_in_webview(&self) -> CoreResult<()> {
        self.invoker.launch_sign_in_webview()
    }
}

impl Default for AndroidMediaBridge {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl AudioBackend for AndroidMediaBridge {
    fn set_active_generation(&self, generation: u64) {
        self.generation.store(generation, Ordering::SeqCst);
        self.external_generation.store(generation, Ordering::SeqCst);
        self.external_generation_pending
            .store(true, Ordering::SeqCst);
        ANDROID_ACTIVE_GENERATION.store(generation, Ordering::SeqCst);
    }

    async fn load_and_play(&self, proxy_url: &str, meta: NowPlayingMetadata) -> CoreResult<()> {
        if !is_loopback_http_url(proxy_url) {
            return Err(CoreError::Playback(PlaybackError::BackendUnavailable(
                format!(
                    "rejected non-loopback Android stream URL: {}",
                    redact_secrets(proxy_url)
                ),
            )));
        }
        let generation = if self
            .external_generation_pending
            .swap(false, Ordering::SeqCst)
        {
            self.external_generation.load(Ordering::SeqCst)
        } else {
            self.generation.fetch_add(1, Ordering::SeqCst) + 1
        };
        self.generation.store(generation, Ordering::SeqCst);
        ANDROID_ACTIVE_GENERATION.store(generation, Ordering::SeqCst);
        ANDROID_REPORTED_POSITION_MS.store(0, Ordering::SeqCst);
        ANDROID_REPORTED_DURATION_MS.store(meta.duration_ms, Ordering::SeqCst);
        ANDROID_REPORTED_PLAYING.store(true, Ordering::SeqCst);

        self.invoker
            .audio_load_and_play(proxy_url, &meta, generation)?;
        *self.active_url.lock().unwrap_or_else(|e| e.into_inner()) = Some(proxy_url.to_owned());
        self.position_ms.store(0, Ordering::SeqCst);
        self.playing.store(true, Ordering::SeqCst);
        log::info!(
            "AndroidMediaBridge: handed loopback URL {} ({}) [gen={}] to Media3 ForegroundService",
            redact_secrets(proxy_url),
            meta.title,
            generation
        );
        Ok(())
    }

    async fn play(&self) -> CoreResult<()> {
        self.invoker.audio_play()?;
        self.playing.store(true, Ordering::SeqCst);
        ANDROID_REPORTED_PLAYING.store(true, Ordering::SeqCst);
        Ok(())
    }

    async fn pause(&self) -> CoreResult<()> {
        self.invoker.audio_pause()?;
        self.playing.store(false, Ordering::SeqCst);
        ANDROID_REPORTED_PLAYING.store(false, Ordering::SeqCst);
        Ok(())
    }

    async fn stop(&self) -> CoreResult<()> {
        self.invoker.audio_stop()?;
        self.playing.store(false, Ordering::SeqCst);
        self.position_ms.store(0, Ordering::SeqCst);
        ANDROID_REPORTED_PLAYING.store(false, Ordering::SeqCst);
        ANDROID_REPORTED_POSITION_MS.store(0, Ordering::SeqCst);
        Ok(())
    }

    async fn seek_ms(&self, position_ms: u64) -> CoreResult<()> {
        self.invoker.audio_seek_ms(position_ms)?;
        self.position_ms.store(position_ms, Ordering::SeqCst);
        ANDROID_REPORTED_POSITION_MS.store(position_ms, Ordering::SeqCst);
        Ok(())
    }

    async fn set_volume(&self, volume: f32) -> CoreResult<()> {
        // Kotlin splits this into ExoPlayer's 0..=1 gain and the Media3 DSP
        // processor's boost, so `ResonanceDspAudioProcessor` owns the upper range.
        self.invoker
            .audio_set_volume(volume.clamp(0.0, resonance_contract::MAX_VOLUME))
    }

    async fn position_ms(&self) -> u64 {
        let reported = ANDROID_REPORTED_POSITION_MS.load(Ordering::SeqCst);
        if reported > 0 {
            reported
        } else {
            self.position_ms.load(Ordering::SeqCst)
        }
    }

    async fn update_now_playing(&self, meta: NowPlayingMetadata, playing: bool, position_ms: u64) {
        self.invoker
            .audio_update_metadata(&meta, playing, position_ms);
        self.playing.store(playing, Ordering::SeqCst);
        self.position_ms.store(position_ms, Ordering::SeqCst);
        ANDROID_REPORTED_PLAYING.store(playing, Ordering::SeqCst);
        ANDROID_REPORTED_POSITION_MS.store(position_ms, Ordering::SeqCst);
    }

    fn take_command_receiver(&self) -> Option<UnboundedReceiver<MediaCommand>> {
        self.cmd_rx.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    fn take_telemetry_receiver(&self) -> Option<UnboundedReceiver<AudioTelemetry>> {
        self.telemetry_rx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }
}

static ACTIVE_ANDROID_BACKEND: AtomicU8 = AtomicU8::new(0); // 0 = OsKeyring, 1 = EncryptedFallbackFile, 2 = MemoryOnly

fn encode_backend_kind(kind: CredentialBackendKind) -> u8 {
    match kind {
        CredentialBackendKind::OsKeyring => 0,
        CredentialBackendKind::EncryptedFallbackFile => 1,
        CredentialBackendKind::MemoryOnly => 2,
    }
}

fn decode_backend_kind(val: u8) -> CredentialBackendKind {
    match val {
        0 => CredentialBackendKind::OsKeyring,
        2 => CredentialBackendKind::MemoryOnly,
        _ => CredentialBackendKind::EncryptedFallbackFile,
    }
}

pub fn active_android_backend_kind() -> CredentialBackendKind {
    decode_backend_kind(ACTIVE_ANDROID_BACKEND.load(Ordering::SeqCst))
}

/// Android `AuthStore` backed by `KeystoreBridge.kt` (`AndroidKeyStore` AES-256-GCM)
/// via `ResonanceNativeBridge`, falling back deterministically to `0o600` `FileAuthStore`
/// if hardware Keystore fails, and wiping BOTH on `clear_session()`.
pub struct AndroidKeystoreAuthStore {
    invoker: Arc<dyn AndroidBridgeInvoker>,
    fallback: FileAuthStore,
    backend: Mutex<CredentialBackendKind>,
}

impl AndroidKeystoreAuthStore {
    pub fn with_android_keystore(data_dir: &Path) -> Self {
        Self::new(default_invoker(), FileAuthStore::new(data_dir))
    }

    pub fn new(invoker: Arc<dyn AndroidBridgeInvoker>, fallback: FileAuthStore) -> Self {
        ACTIVE_ANDROID_BACKEND.store(
            encode_backend_kind(CredentialBackendKind::OsKeyring),
            Ordering::SeqCst,
        );
        Self {
            invoker,
            fallback,
            backend: Mutex::new(CredentialBackendKind::OsKeyring),
        }
    }

    fn set_backend(&self, kind: CredentialBackendKind) {
        *self.backend.lock().unwrap_or_else(|e| e.into_inner()) = kind;
        ACTIVE_ANDROID_BACKEND.store(encode_backend_kind(kind), Ordering::SeqCst);
    }

    pub fn backend_kind(&self) -> CredentialBackendKind {
        *self.backend.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl AuthStore for AndroidKeystoreAuthStore {
    fn load_session(&self) -> Result<Option<AuthSession>, AuthError> {
        match self.invoker.keystore_read(ANDROID_KEYSTORE_KEY) {
            Ok(Some(json)) => {
                let session = serde_json::from_str::<AuthSession>(&json).map_err(|e| {
                    AuthError::Keystore(format!(
                        "corrupt android keystore session: {}",
                        redact_secrets(&e.to_string())
                    ))
                })?;
                self.set_backend(CredentialBackendKind::OsKeyring);
                Ok(Some(session))
            }
            Ok(None) => match self.fallback.load_session()? {
                Some(session) => {
                    self.set_backend(CredentialBackendKind::EncryptedFallbackFile);
                    Ok(Some(session))
                }
                None => {
                    self.set_backend(CredentialBackendKind::OsKeyring);
                    Ok(None)
                }
            },
            Err(err) => {
                log::warn!(
                    "Android Keystore unavailable ({}); falling back to 0600 file store",
                    redact_secrets(&err)
                );
                self.set_backend(CredentialBackendKind::EncryptedFallbackFile);
                self.fallback.load_session()
            }
        }
    }

    fn save_session(&self, session: &AuthSession) -> Result<(), AuthError> {
        let has_sapisid = extract_cookie(&session.cookie_header, "SAPISID").is_some();
        let has_3papisid = extract_cookie(&session.cookie_header, "__Secure-3PAPISID").is_some();
        if !has_sapisid && !has_3papisid {
            return Err(AuthError::MissingCookie(
                "SAPISID or __Secure-3PAPISID".to_owned(),
            ));
        }

        let json = serde_json::to_string(session)
            .map_err(|e| AuthError::Keystore(redact_secrets(&e.to_string())))?;

        match self.invoker.keystore_write(ANDROID_KEYSTORE_KEY, &json) {
            Ok(true) => {
                // Remove any stale fallback file so old credentials cannot resurrect.
                if let Err(err) = self.fallback.clear_session() {
                    log::debug!("failed to clear fallback session after keystore write: {err}");
                }
                self.set_backend(CredentialBackendKind::OsKeyring);
                Ok(())
            }
            Ok(false) => {
                log::warn!(
                    "Android Keystore write returned false; falling back to 0600 file store"
                );
                self.set_backend(CredentialBackendKind::EncryptedFallbackFile);
                self.fallback.save_session(session)
            }
            Err(err) => {
                log::warn!(
                    "Android Keystore write failed ({}); falling back to 0600 file store",
                    redact_secrets(&err)
                );
                self.set_backend(CredentialBackendKind::EncryptedFallbackFile);
                self.fallback.save_session(session)
            }
        }
    }

    fn clear_session(&self) -> Result<(), AuthError> {
        // Always wipe BOTH Keystore and fallback so stale credentials cannot resurrect.
        if let Err(err) = self.invoker.keystore_delete(ANDROID_KEYSTORE_KEY) {
            log::warn!(
                "Android Keystore delete failed during sign-out ({}); continuing fallback cleanup",
                redact_secrets(&err)
            );
        }
        self.fallback.clear_session()
    }
}

const ANDROID_BOTGUARD_TTL_SECS: u64 = 6 * 3600;

/// Zero-setup Android `PoTokenProvider` backed by `BotGuardAttestationBridge.kt`
/// via `ResonanceNativeBridge.mintBotGuardPoToken(identifier)`.
///
/// Runs the blocking WebView JNI call on Tokio's blocking pool so neither the async
/// runtime nor the NSH engine thread is ever stalled.
pub struct AndroidBotGuardPoTokenProvider {
    invoker: Arc<dyn AndroidBridgeInvoker>,
    last_diag: Mutex<PoTokenDiagnostics>,
}

impl AndroidBotGuardPoTokenProvider {
    pub fn new() -> Self {
        Self::with_invoker(default_invoker())
    }

    pub fn with_invoker(invoker: Arc<dyn AndroidBridgeInvoker>) -> Self {
        Self {
            invoker,
            last_diag: Mutex::new(PoTokenDiagnostics {
                status: PoTokenHealthStatus::Healthy,
                active_provider: "android-webview-botguard".to_owned(),
                detail: "Android ephemeral WebView BotGuard ready".to_owned(),
                degraded_fallback_active: false,
                last_checked_unix_secs: unix_secs(),
            }),
        }
    }

    fn record_diag(&self, status: PoTokenHealthStatus, detail: String, degraded: bool) {
        let mut guard = self.last_diag.lock().unwrap_or_else(|e| e.into_inner());
        guard.status = status;
        guard.active_provider = self.provider_name().to_owned();
        guard.detail = redact_secrets(&detail);
        guard.degraded_fallback_active = degraded;
        guard.last_checked_unix_secs = unix_secs();
    }
}

impl Default for AndroidBotGuardPoTokenProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl PoTokenProvider for AndroidBotGuardPoTokenProvider {
    async fn mint_token(&self, req: &PoTokenRequest) -> Result<PoToken, PoTokenError> {
        let raw_binding = match req.scope {
            PoTokenScope::Player | PoTokenScope::Subs => req.video_id.as_str(),
            PoTokenScope::Gvs => req.identity_key().unwrap_or(req.video_id.as_str()),
        };
        let binding = raw_binding.trim().to_owned();
        validate_botguard_binding(&binding)?;

        let invoker = Arc::clone(&self.invoker);
        let jni_result =
            tokio::task::spawn_blocking(move || invoker.mint_botguard_po_token(&binding))
                .await
                .map_err(|e| {
                    let msg = format!("android botguard worker failed: {e}");
                    self.record_diag(PoTokenHealthStatus::DegradedColdStart, msg.clone(), true);
                    PoTokenError::Unavailable(redact_secrets(&msg))
                })?;

        match jni_result {
            Ok(Some(raw_tok)) => {
                let trimmed = raw_tok.trim().to_owned();
                if trimmed.len() < 16 || trimmed.len() > 1024 {
                    let msg = "android botguard returned invalid PO token length".to_owned();
                    self.record_diag(PoTokenHealthStatus::DegradedColdStart, msg.clone(), true);
                    return Err(PoTokenError::MintFailed(msg));
                }
                self.record_diag(
                    PoTokenHealthStatus::Healthy,
                    "Minted via Android ephemeral WebView BotGuard".to_owned(),
                    false,
                );
                Ok(PoToken {
                    value: trimmed,
                    scope: req.scope,
                    expires_at_unix_secs: unix_secs().saturating_add(ANDROID_BOTGUARD_TTL_SECS),
                })
            }
            Ok(None) => {
                let msg = "android botguard WebView returned no token".to_owned();
                self.record_diag(PoTokenHealthStatus::DegradedColdStart, msg.clone(), true);
                Err(PoTokenError::Unavailable(msg))
            }
            Err(err) => {
                let redacted = redact_secrets(&err);
                self.record_diag(
                    PoTokenHealthStatus::DegradedColdStart,
                    redacted.clone(),
                    true,
                );
                Err(PoTokenError::Unavailable(redacted))
            }
        }
    }

    fn invalidate(&self, _scope: PoTokenScope) {
        self.record_diag(
            PoTokenHealthStatus::Healthy,
            "Android BotGuard token invalidated; next request will re-attest".to_owned(),
            false,
        );
    }

    fn provider_name(&self) -> &'static str {
        "android-webview-botguard"
    }

    fn diagnostics(&self) -> PoTokenDiagnostics {
        self.last_diag
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

static ANDROID_BACK_HANDLER_ACTIVE: AtomicBool = AtomicBool::new(false);
static ANDROID_BACK_PRESSED_TX: Mutex<Option<UnboundedSender<()>>> = Mutex::new(None);

/// Registers and returns a receiver notified whenever Android system/predictive back is
/// consumed by the Rust navigation stack.
pub fn subscribe_android_back_pressed() -> UnboundedReceiver<()> {
    let (tx, rx) = unbounded_channel();
    *ANDROID_BACK_PRESSED_TX
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(tx);
    rx
}

/// Allows the NSH UI/store to register whether a non-root route or modal can consume back.
pub fn set_android_back_can_pop(can_pop: bool) {
    ANDROID_BACK_HANDLER_ACTIVE.store(can_pop, Ordering::SeqCst);
}

/// Handles system/predictive back from `MainActivity`; returns `true` if NSH should consume it
/// and emits an inbound back event so the store pops the active route.
pub fn handle_inbound_back_pressed() -> bool {
    let can_pop = ANDROID_BACK_HANDLER_ACTIVE.load(Ordering::SeqCst);
    if can_pop
        && let Some(tx) = ANDROID_BACK_PRESSED_TX
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
    {
        let _sent = tx.send(()).is_ok();
    }
    can_pop
}

/// Decodes and dispatches an inbound media command opcode from `ResonanceNativeBridge`.
pub fn handle_inbound_media_command(opcode: i32, arg_ms: i64) -> Option<MediaCommand> {
    let cmd = match opcode {
        CMD_PLAY => MediaCommand::Play,
        CMD_PAUSE => MediaCommand::Pause,
        CMD_TOGGLE_PLAY_PAUSE => MediaCommand::TogglePlayPause,
        CMD_NEXT => MediaCommand::Next,
        CMD_PREVIOUS => MediaCommand::Previous,
        CMD_SEEK_MS => MediaCommand::SeekMs(arg_ms.max(0) as u64),
        CMD_BECOMING_NOISY => MediaCommand::BecomingNoisy,
        CMD_AUDIO_FOCUS_LOST_TRANSIENT => MediaCommand::AudioFocusLostTransient,
        CMD_AUDIO_FOCUS_GAINED => MediaCommand::AudioFocusGained,
        CMD_STOP => MediaCommand::Stop,
        _ => return None,
    };
    AndroidMediaBridge::dispatch_from_jni(cmd);
    Some(cmd)
}

/// Filters stale generations and records inbound playback progress from ExoPlayer.
pub fn handle_inbound_playback_progress(
    generation: u64,
    position_ms: u64,
    duration_ms: u64,
) -> bool {
    let active = ANDROID_ACTIVE_GENERATION.load(Ordering::SeqCst);
    if generation < active {
        return false;
    }
    ANDROID_REPORTED_POSITION_MS.store(position_ms, Ordering::SeqCst);
    ANDROID_REPORTED_DURATION_MS.store(duration_ms, Ordering::SeqCst);
    AndroidMediaBridge::dispatch_telemetry_from_jni(AndroidTelemetryEvent::Progress {
        generation,
        position_ms,
        duration_ms,
    });
    true
}

/// Filters stale generations and records inbound ExoPlayer state transitions.
pub fn handle_inbound_playback_state(
    generation: u64,
    state_code: i32,
    error_msg: Option<String>,
) -> bool {
    let active = ANDROID_ACTIVE_GENERATION.load(Ordering::SeqCst);
    if generation < active {
        return false;
    }
    match state_code {
        STATE_PLAYING => ANDROID_REPORTED_PLAYING.store(true, Ordering::SeqCst),
        STATE_ENDED | STATE_PAUSED | STATE_ERROR => {
            ANDROID_REPORTED_PLAYING.store(false, Ordering::SeqCst)
        }
        _ => {}
    }
    let redacted_error = error_msg.map(|m| redact_secrets(&m));
    AndroidMediaBridge::dispatch_telemetry_from_jni(AndroidTelemetryEvent::PlaybackState {
        generation,
        state_code,
        error_msg: redacted_error,
    });
    true
}

/// Validates and dispatches captured YouTube Music sign-in cookies from WebView.
pub fn handle_inbound_auth_cookies(cookie_header: &str) -> bool {
    let has_sapisid = extract_cookie(cookie_header, "SAPISID").is_some();
    let has_3papisid = extract_cookie(cookie_header, "__Secure-3PAPISID").is_some();
    if !has_sapisid && !has_3papisid {
        return false;
    }
    AndroidMediaBridge::dispatch_telemetry_from_jni(AndroidTelemetryEvent::AuthCookiesCaptured {
        cookie_header: cookie_header.to_owned(),
    });
    true
}

/// Dispatches WebView sign-in cancellation from `WebViewSignInActivity`.
pub fn handle_inbound_auth_cancelled() {
    AndroidMediaBridge::dispatch_telemetry_from_jni(AndroidTelemetryEvent::AuthWebViewCancelled);
}

/// C-ABI JNI callbacks invoked by `dev.resonance.ytmusic.ResonanceNativeBridge`.
/// Every JNI export is wrapped in `catch_unwind` so a Rust panic can never unwind across FFI.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_resonance_ytmusic_ResonanceNativeBridge_nativeInitHost<'caller>(
    mut env: jni::EnvUnowned<'caller>,
    _class: jni::objects::JClass<'caller>,
    bridge_class: jni::objects::JClass<'caller>,
    files_dir: jni::objects::JString<'caller>,
    cache_dir: jni::objects::JString<'caller>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let Ok(vm) = env.get_java_vm() else {
            return Ok(());
        };
        let Ok(global_bridge) = env.new_global_ref(bridge_class) else {
            return Ok(());
        };
        let files_str = files_dir.try_to_string(env).unwrap_or_default();
        let cache_str = cache_dir.try_to_string(env).unwrap_or_default();
        if !files_str.is_empty() && !cache_str.is_empty() {
            resonance_core::storage::set_android_app_paths(
                PathBuf::from(&files_str),
                PathBuf::from(&cache_str),
            );
        }
        let _ = ANDROID_JNI_HOST.set(AndroidJniHost {
            vm,
            bridge_class: global_bridge,
            _files_dir: files_str,
            _cache_dir: cache_str,
        });
        Ok(())
    })
    .resolve::<jni::errors::LogErrorAndDefault>();
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_resonance_ytmusic_ResonanceNativeBridge_nativeOnMediaCommand(
    _env: jni::EnvUnowned<'_>,
    _class: jni::objects::JClass<'_>,
    opcode: jni::sys::jint,
    arg_ms: jni::sys::jlong,
) {
    let _ = std::panic::catch_unwind(|| {
        let _ = handle_inbound_media_command(opcode, arg_ms);
    });
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_resonance_ytmusic_ResonanceNativeBridge_nativeOnPlaybackProgress(
    _env: jni::EnvUnowned<'_>,
    _class: jni::objects::JClass<'_>,
    generation: jni::sys::jlong,
    position_ms: jni::sys::jlong,
    duration_ms: jni::sys::jlong,
) {
    let _ = std::panic::catch_unwind(|| {
        let _ = handle_inbound_playback_progress(
            generation.max(0) as u64,
            position_ms.max(0) as u64,
            duration_ms.max(0) as u64,
        );
    });
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_resonance_ytmusic_ResonanceNativeBridge_nativeOnPlaybackState<
    'caller,
>(
    mut env: jni::EnvUnowned<'caller>,
    _class: jni::objects::JClass<'caller>,
    generation: jni::sys::jlong,
    state_code: jni::sys::jint,
    error_msg: jni::objects::JString<'caller>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let msg = if error_msg.is_null() {
            None
        } else {
            error_msg.try_to_string(env).ok()
        };
        let _ = handle_inbound_playback_state(generation.max(0) as u64, state_code, msg);
        Ok(())
    })
    .resolve::<jni::errors::LogErrorAndDefault>();
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_resonance_ytmusic_ResonanceNativeBridge_nativeInitPaths<'caller>(
    mut env: jni::EnvUnowned<'caller>,
    _class: jni::objects::JClass<'caller>,
    files_dir: jni::objects::JString<'caller>,
    cache_dir: jni::objects::JString<'caller>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let files_str = files_dir.try_to_string(env).unwrap_or_default();
        let cache_str = cache_dir.try_to_string(env).unwrap_or_default();
        if !files_str.is_empty() && !cache_str.is_empty() {
            resonance_core::storage::set_android_app_paths(
                PathBuf::from(files_str),
                PathBuf::from(cache_str),
            );
        }
        Ok(())
    })
    .resolve::<jni::errors::LogErrorAndDefault>();
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_resonance_ytmusic_ResonanceNativeBridge_nativeOnBackPressed(
    _env: jni::EnvUnowned<'_>,
    _class: jni::objects::JClass<'_>,
) -> jni::sys::jboolean {
    std::panic::catch_unwind(handle_inbound_back_pressed).unwrap_or(false)
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_resonance_ytmusic_ResonanceNativeBridge_nativeOnAuthCookiesCaptured<
    'caller,
>(
    mut env: jni::EnvUnowned<'caller>,
    _class: jni::objects::JClass<'caller>,
    cookie_header: jni::objects::JString<'caller>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        if !cookie_header.is_null()
            && let Ok(cookies_str) = cookie_header.try_to_string(env)
        {
            let _ = handle_inbound_auth_cookies(&cookies_str);
        }
        Ok(())
    })
    .resolve::<jni::errors::LogErrorAndDefault>();
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_resonance_ytmusic_ResonanceNativeBridge_nativeOnWebViewCancelled(
    _env: jni::EnvUnowned<'_>,
    _class: jni::objects::JClass<'_>,
) {
    let _ = std::panic::catch_unwind(|| {
        handle_inbound_auth_cancelled();
    });
}

/// Non-blocking in-memory snapshot served immediately to Android Auto Binder queries.
#[derive(Debug, Clone, Default)]
pub struct AndroidAutoBrowseCache {
    pub downloads: Vec<resonance_contract::Track>,
    pub home: Vec<resonance_contract::Track>,
    pub library: Vec<resonance_contract::Track>,
    pub queue: Vec<resonance_contract::Track>,
}

static ANDROID_AUTO_BROWSE_CACHE: std::sync::OnceLock<Mutex<AndroidAutoBrowseCache>> =
    std::sync::OnceLock::new();

fn auto_browse_cache() -> &'static Mutex<AndroidAutoBrowseCache> {
    ANDROID_AUTO_BROWSE_CACHE.get_or_init(|| Mutex::new(AndroidAutoBrowseCache::default()))
}

pub fn update_android_auto_tab(tab_id: &str, tracks: Vec<resonance_contract::Track>) {
    if let Ok(mut cache) = auto_browse_cache().lock() {
        match tab_id {
            "tab_downloads" => cache.downloads = tracks,
            "tab_home" => cache.home = tracks,
            "tab_library" => cache.library = tracks,
            "tab_queue" => cache.queue = tracks,
            _ => {}
        }
    }
}

pub fn serialize_android_auto_children_json(parent_id: &str) -> String {
    let tracks = auto_browse_cache()
        .lock()
        .ok()
        .map(|c| match parent_id {
            "tab_downloads" => c.downloads.clone(),
            "tab_home" => c.home.clone(),
            "tab_library" => c.library.clone(),
            "tab_queue" => c.queue.clone(),
            _ => Vec::new(),
        })
        .unwrap_or_default();

    let items: Vec<serde_json::Value> = tracks
        .into_iter()
        .take(100)
        .map(|t| {
            serde_json::json!({
                "id": t.id,
                "title": t.title,
                "artist": t.artist_display(),
                "album": t.album.as_ref().map(|a| a.title.as_str()).unwrap_or(""),
                "artwork_url": t.artwork_url.unwrap_or_default(),
            })
        })
        .collect();
    serde_json::to_string(&items).unwrap_or_else(|_| "[]".to_owned())
}

static LAST_ANDROID_DSP_CONFIG: std::sync::OnceLock<Mutex<resonance_core::audio_dsp::DspConfig>> =
    std::sync::OnceLock::new();

fn last_android_dsp_config() -> &'static Mutex<resonance_core::audio_dsp::DspConfig> {
    LAST_ANDROID_DSP_CONFIG
        .get_or_init(|| Mutex::new(resonance_core::audio_dsp::DspConfig::default()))
}

/// Thread-safe handle owned by Android's `ResonanceDspAudioProcessor` across JNI calls.
///
/// Reuses a single `f32` scratch buffer so real-time audio callbacks perform zero heap
/// allocations after warmup.
pub struct AndroidDspHandle {
    pipeline: Mutex<resonance_core::audio_dsp::DspPipeline>,
    scratch: Mutex<Vec<f32>>,
}

impl AndroidDspHandle {
    pub fn new(sample_rate: u32, channel_count: usize) -> Self {
        let cfg = last_android_dsp_config()
            .lock()
            .map(|c| c.clone())
            .unwrap_or_default();
        Self {
            pipeline: Mutex::new(resonance_core::audio_dsp::DspPipeline::new(
                sample_rate.max(8_000),
                channel_count.clamp(1, 8),
                &cfg,
            )),
            scratch: Mutex::new(Vec::with_capacity(4096)),
        }
    }

    pub fn update_config(
        &self,
        loudness_enabled: bool,
        silence_skip_enabled: bool,
        eq_gains_db: [f32; 10],
        track_loudness_db: Option<f32>,
    ) {
        let has_eq = eq_gains_db.iter().any(|g| g.abs() >= 0.01);
        let cfg = resonance_core::audio_dsp::DspConfig {
            loudness_normalization: loudness_enabled,
            eq_preset: if has_eq {
                resonance_core::audio_dsp::EqPreset::Custom
            } else {
                resonance_core::audio_dsp::EqPreset::Flat
            },
            eq_gains_db,
            silence_skip_enabled,
            crossfade_ms: 0,
        };
        if let Ok(mut guard) = last_android_dsp_config().lock() {
            *guard = cfg.clone();
        }
        if let Ok(mut pipeline) = self.pipeline.lock() {
            pipeline.apply_config(&cfg);
            if let Some(db) = track_loudness_db {
                pipeline.set_track_loudness_db(Some(db));
            }
        }
    }

    /// Applies the `100%..=160%` part of the user volume to this pipeline.
    pub fn set_volume_boost(&self, boost: f32) {
        if let Ok(mut pipeline) = self.pipeline.lock() {
            pipeline.set_volume_boost(boost);
        }
    }

    /// Processes little-endian PCM-16 or PCM-F32 bytes from `input` into `output`.
    /// Returns `true` to keep the processed audio block, or `false` if skipped as silence.
    pub fn process_pcm_bytes(&self, input: &[u8], output: &mut [u8], is_float: bool) -> bool {
        if input.is_empty() || output.len() < input.len() {
            return true;
        }
        let Ok(mut pipeline) = self.pipeline.lock() else {
            output[..input.len()].copy_from_slice(input);
            return true;
        };
        let Ok(mut scratch) = self.scratch.lock() else {
            output[..input.len()].copy_from_slice(input);
            return true;
        };

        if is_float {
            if !input.len().is_multiple_of(4) {
                output[..input.len()].copy_from_slice(input);
                return true;
            }
            let samples = input.len() / 4;
            scratch.clear();
            let additional = samples.saturating_sub(scratch.capacity());
            scratch.reserve(additional);
            for chunk in input.as_chunks::<4>().0 {
                scratch.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            }
            let keep = pipeline.process_interleaved(&mut scratch[..samples]);
            if keep {
                for (i, sample) in scratch.iter().copied().enumerate() {
                    let bytes = sample.to_le_bytes();
                    let off = i * 4;
                    output[off..off + 4].copy_from_slice(&bytes);
                }
            }
            keep
        } else {
            if !input.len().is_multiple_of(2) {
                output[..input.len()].copy_from_slice(input);
                return true;
            }
            let samples = input.len() / 2;
            scratch.clear();
            let additional = samples.saturating_sub(scratch.capacity());
            scratch.reserve(additional);
            for chunk in input.as_chunks::<2>().0 {
                let s = i16::from_le_bytes([chunk[0], chunk[1]]);
                scratch.push(s as f32 / 32768.0);
            }
            let keep = pipeline.process_interleaved(&mut scratch[..samples]);
            if keep {
                for (i, sample) in scratch.iter().copied().enumerate() {
                    let pcm = (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                    let bytes = pcm.to_le_bytes();
                    let off = i * 2;
                    output[off..off + 2].copy_from_slice(&bytes);
                }
            }
            keep
        }
    }
}

/// Pushes live `DspConfig` changes to Android's Media3 `ResonanceDspAudioProcessor`.
pub fn update_android_dsp(cfg: &resonance_core::audio_dsp::DspConfig) {
    if let Ok(mut guard) = last_android_dsp_config().lock() {
        *guard = cfg.clone();
    }
    #[cfg(target_os = "android")]
    {
        if let Some(host) = ANDROID_JNI_HOST.get() {
            let _ = host
                .vm
                .attach_current_thread(|env| -> Result<(), JniBridgeError> {
                    let Ok(gains_arr) = env.new_float_array(10) else {
                        return Ok(());
                    };
                    if gains_arr.set_region(env, 0, &cfg.eq_gains_db).is_err() {
                        return Ok(());
                    }
                    let class: &jni::objects::JClass<'_> = &host.bridge_class;
                    let _ = env.call_static_method(
                        class,
                        jni::jni_str!("audioUpdateDsp"),
                        jni::jni_sig!("(ZZ[FF)V"),
                        &[
                            jni::JValue::Bool(cfg.loudness_normalization),
                            jni::JValue::Bool(cfg.silence_skip_enabled),
                            jni::JValue::Object(&gains_arr),
                            jni::JValue::Float(f32::NAN),
                        ],
                    );
                    Ok(())
                });
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = cfg;
    }
}

/// Copies UTF-8 text to the Android system clipboard via `ResonanceNativeBridge.copyToClipboard`.
#[cfg(target_os = "android")]
pub fn copy_to_android_clipboard(text: &str) -> Result<(), String> {
    let host = ANDROID_JNI_HOST
        .get()
        .ok_or_else(|| "Android JNI host not initialized".to_owned())?;
    let class: &jni::objects::JClass<'_> = &host.bridge_class;
    let ok = host
        .vm
        .attach_current_thread(|env| -> Result<bool, JniBridgeError> {
            let jtext = env.new_string(text).map_err(JniBridgeError::from)?;
            let ok = env
                .call_static_method(
                    class,
                    jni::jni_str!("copyToClipboard"),
                    jni::jni_sig!("(Ljava/lang/String;)Z"),
                    &[jni::JValue::Object(&jtext)],
                )
                .and_then(|v| v.z())
                .map_err(JniBridgeError::from)?;
            Ok(ok)
        })
        .map_err(|e| e.0)?;
    if ok {
        Ok(())
    } else {
        Err("Android clipboard unavailable".to_owned())
    }
}

static DSP_HANDLE_NEXT_ID: AtomicU64 = AtomicU64::new(1);
static DSP_HANDLE_REGISTRY: std::sync::OnceLock<Mutex<HashMap<i64, Arc<AndroidDspHandle>>>> =
    std::sync::OnceLock::new();

fn dsp_handle_registry() -> &'static Mutex<HashMap<i64, Arc<AndroidDspHandle>>> {
    DSP_HANDLE_REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers a new [`AndroidDspHandle`] in the safe handle table and returns its opaque ID.
/// Eliminates raw pointer use-after-free / double-free across JNI threads.
pub fn create_dsp_handle(sample_rate: u32, channel_count: usize) -> i64 {
    let id = DSP_HANDLE_NEXT_ID.fetch_add(1, Ordering::Relaxed) as i64;
    let handle = Arc::new(AndroidDspHandle::new(sample_rate, channel_count));
    dsp_handle_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, handle);
    id
}

/// Resolves an opaque DSP handle ID to a reference-counted [`AndroidDspHandle`].
pub fn get_dsp_handle(handle_id: i64) -> Option<Arc<AndroidDspHandle>> {
    if handle_id <= 0 {
        return None;
    }
    dsp_handle_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&handle_id)
        .cloned()
}

/// Removes an opaque DSP handle ID from the registry (idempotent; safe against double-destroy).
pub fn destroy_dsp_handle(handle_id: i64) -> bool {
    if handle_id <= 0 {
        return false;
    }
    dsp_handle_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&handle_id)
        .is_some()
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_resonance_ytmusic_ResonanceDspAudioProcessor_nativeCreateDspHandle(
    _env: jni::EnvUnowned<'_>,
    _class: jni::objects::JClass<'_>,
    sample_rate: jni::sys::jint,
    channel_count: jni::sys::jint,
) -> jni::sys::jlong {
    std::panic::catch_unwind(|| {
        let sr = sample_rate.max(8_000) as u32;
        let ch = channel_count.clamp(1, 8) as usize;
        create_dsp_handle(sr, ch) as jni::sys::jlong
    })
    .unwrap_or(0)
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_resonance_ytmusic_ResonanceDspAudioProcessor_nativeProcessPcm<
    'caller,
>(
    mut env: jni::EnvUnowned<'caller>,
    _class: jni::objects::JClass<'caller>,
    handle: jni::sys::jlong,
    input_buffer: jni::objects::JByteBuffer<'caller>,
    input_offset: jni::sys::jint,
    byte_length: jni::sys::jint,
    output_buffer: jni::objects::JByteBuffer<'caller>,
    is_float: jni::sys::jboolean,
) -> jni::sys::jboolean {
    env.with_env(|env| -> jni::errors::Result<bool> {
        if handle <= 0 || input_offset < 0 || byte_length <= 0 {
            return Ok(true);
        }
        let Some(dsp) = get_dsp_handle(handle) else {
            return Ok(true);
        };
        let Ok(in_ptr) = env.get_direct_buffer_address(&input_buffer) else {
            return Ok(true);
        };
        let Ok(in_cap) = env.get_direct_buffer_capacity(&input_buffer) else {
            return Ok(true);
        };
        let Ok(out_ptr) = env.get_direct_buffer_address(&output_buffer) else {
            return Ok(true);
        };
        let Ok(out_cap) = env.get_direct_buffer_capacity(&output_buffer) else {
            return Ok(true);
        };

        let off = input_offset as usize;
        let len = byte_length as usize;
        let Some(end) = off.checked_add(len) else {
            return Ok(true);
        };
        if in_ptr.is_null() || out_ptr.is_null() || end > in_cap || len > out_cap {
            return Ok(true);
        }

        // SAFETY: Direct buffer addresses and bounds were validated above, and `dsp` is held
        // alive for the full duration of this call by an owned `Arc<AndroidDspHandle>`.
        let in_slice = unsafe { std::slice::from_raw_parts(in_ptr.add(off), len) };
        let out_slice = unsafe { std::slice::from_raw_parts_mut(out_ptr, len) };
        Ok(dsp.process_pcm_bytes(in_slice, out_slice, is_float))
    })
    .resolve::<jni::errors::LogErrorAndDefault>()
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_resonance_ytmusic_ResonanceDspAudioProcessor_nativeUpdateDspConfig<
    'caller,
>(
    mut env: jni::EnvUnowned<'caller>,
    _class: jni::objects::JClass<'caller>,
    handle: jni::sys::jlong,
    loudness_enabled: jni::sys::jboolean,
    silence_skip_enabled: jni::sys::jboolean,
    eq_gains_db: jni::objects::JFloatArray<'caller>,
    track_loudness_db: jni::sys::jfloat,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let Some(dsp) = get_dsp_handle(handle) else {
            return Ok(());
        };
        let mut gains = [0.0_f32; 10];
        if let Ok(arr_len) = eq_gains_db.len(env) {
            let count = arr_len.min(10);
            if count > 0 {
                let _ = eq_gains_db.get_region(env, 0, &mut gains[..count]);
            }
        }
        let track_db = if track_loudness_db.is_finite() {
            Some(track_loudness_db)
        } else {
            None
        };
        dsp.update_config(loudness_enabled, silence_skip_enabled, gains, track_db);
        Ok(())
    })
    .resolve::<jni::errors::LogErrorAndDefault>();
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_resonance_ytmusic_ResonanceDspAudioProcessor_nativeSetVolumeBoost(
    _env: jni::EnvUnowned<'_>,
    _class: jni::objects::JClass<'_>,
    handle: jni::sys::jlong,
    boost: jni::sys::jfloat,
) {
    let _ = std::panic::catch_unwind(|| {
        if let Some(dsp) = get_dsp_handle(handle) {
            dsp.set_volume_boost(boost);
        }
    });
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_resonance_ytmusic_ResonanceDspAudioProcessor_nativeDestroyDspHandle(
    _env: jni::EnvUnowned<'_>,
    _class: jni::objects::JClass<'_>,
    handle: jni::sys::jlong,
) {
    let _ = std::panic::catch_unwind(|| {
        let _ = destroy_dsp_handle(handle);
    });
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_resonance_ytmusic_ResonanceNativeBridge_nativeGetAutoBrowseChildren<
    'caller,
>(
    mut env: jni::EnvUnowned<'caller>,
    _class: jni::objects::JClass<'caller>,
    parent_id: jni::objects::JString<'caller>,
) -> jni::sys::jstring {
    env.with_env(|env| -> jni::errors::Result<jni::sys::jstring> {
        let parent = parent_id.try_to_string(env).unwrap_or_default();
        let json = serialize_android_auto_children_json(&parent);
        Ok(env
            .new_string(json)
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut()))
    })
    .resolve::<jni::errors::LogErrorAndDefault>()
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_resonance_ytmusic_ResonanceNativeBridge_nativeOnAutoPlayTrack<
    'caller,
>(
    mut env: jni::EnvUnowned<'caller>,
    _class: jni::objects::JClass<'caller>,
    video_id: jni::objects::JString<'caller>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let Ok(vid_str) = video_id.try_to_string(env) else {
            return Ok(());
        };
        let found = auto_browse_cache().lock().ok().and_then(|c| {
            c.downloads
                .iter()
                .chain(c.home.iter())
                .chain(c.library.iter())
                .chain(c.queue.iter())
                .find(|t| t.id == vid_str)
                .cloned()
        });
        if let Some(track) = found {
            crate::live_engine::dispatch(crate::live_engine::EngineCommand::PlayTrack(track));
        }
        Ok(())
    })
    .resolve::<jni::errors::LogErrorAndDefault>();
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_resonance_ytmusic_ResonanceNativeBridge_nativeOnLocalFolderPicked<
    'caller,
>(
    mut env: jni::EnvUnowned<'caller>,
    _class: jni::objects::JClass<'caller>,
    tree_uri: jni::objects::JString<'caller>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        if let Ok(uri_str) = tree_uri.try_to_string(env)
            && !uri_str.trim().is_empty()
        {
            crate::live_engine::dispatch(crate::live_engine::EngineCommand::AddLocalFolder(
                PathBuf::from(uri_str),
            ));
        }
        Ok(())
    })
    .resolve::<jni::errors::LogErrorAndDefault>();
}
