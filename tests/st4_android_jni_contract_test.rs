use std::fs;
use std::path::Path;
use std::sync::Arc;

use resonance::platform::android::{
    ANDROID_KEYSTORE_KEY, AndroidBotGuardPoTokenProvider, AndroidKeystoreAuthStore,
    AndroidMediaBridge, BridgeCall, MockAndroidBridgeInvoker, handle_inbound_auth_cookies,
    handle_inbound_media_command, handle_inbound_playback_progress, handle_inbound_playback_state,
};
use resonance_contract::{
    AudioBackend, AudioTelemetry, AuthError, AuthSession, AuthStore, CredentialBackendKind,
    MAX_VOLUME, MediaCommand, NowPlayingMetadata, PoTokenError, PoTokenHealthStatus,
    PoTokenProvider, PoTokenRequest, PoTokenScope,
};
use resonance_core::innertube::FileAuthStore;
use tempfile::tempdir;

fn sample_meta() -> NowPlayingMetadata {
    NowPlayingMetadata {
        track_id: "st4-track-1".to_owned(),
        title: "Raag Yaman".to_owned(),
        artist: "Resonance Ensemble".to_owned(),
        album: Some("Evening Sessions".to_owned()),
        artwork_url: Some("https://lh3.googleusercontent.com/art".to_owned()),
        duration_ms: 245_000,
    }
}

/// `AndroidMediaBridge` keeps process-wide JNI state (active generation, reported
/// position/duration, and the global command/telemetry/auth senders), so tests
/// that construct or drive a bridge must not interleave with each other.
static BRIDGE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn bridge_test_guard() -> std::sync::MutexGuard<'static, ()> {
    BRIDGE_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

// The guard is a std mutex on purpose: each #[tokio::test] gets its own
// runtime, so a tokio::sync::Mutex could not serialize across them. It is
// never contended inside a runtime, only between test threads.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn android_media_bridge_invokes_outbound_load_play_pause_seek_and_rejects_non_loopback() {
    let _guard = bridge_test_guard();
    let invoker = Arc::new(MockAndroidBridgeInvoker::new());
    let bridge = AndroidMediaBridge::with_invoker(invoker.clone());
    let meta = sample_meta();

    // Non-loopback URLs must be rejected before crossing JNI.
    let err = bridge
        .load_and_play("https://evil.example.com/stream.webm", meta.clone())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("non-loopback"));
    assert!(invoker.calls().is_empty());

    // Loopback URL dispatches with generation = 1, followed by play/pause/seek/stop/volume/metadata.
    bridge
        .load_and_play("http://127.0.0.1:43210/stream/st4-track-1", meta.clone())
        .await
        .unwrap();
    bridge.play().await.unwrap();
    bridge.pause().await.unwrap();
    bridge.seek_ms(42_500).await.unwrap();
    bridge.set_volume(0.85).await.unwrap();
    // The boost half of the range crosses JNI intact; anything higher is clamped.
    bridge.set_volume(1.5).await.unwrap();
    bridge.set_volume(9.0).await.unwrap();
    bridge.update_now_playing(meta.clone(), true, 43_000).await;
    bridge.stop().await.unwrap();

    let calls = invoker.calls();
    assert_eq!(
        calls,
        vec![
            BridgeCall::LoadAndPlay {
                url: "http://127.0.0.1:43210/stream/st4-track-1".to_owned(),
                title: "Raag Yaman".to_owned(),
                artist: "Resonance Ensemble".to_owned(),
                duration_ms: 245_000,
                generation: 1,
            },
            BridgeCall::Play,
            BridgeCall::Pause,
            BridgeCall::SeekMs(42_500),
            BridgeCall::SetVolume(0.85),
            BridgeCall::SetVolume(1.5),
            BridgeCall::SetVolume(MAX_VOLUME),
            BridgeCall::UpdateMetadata {
                title: "Raag Yaman".to_owned(),
                playing: true,
                position_ms: 43_000,
            },
            BridgeCall::Stop,
        ]
    );
}

#[test]
fn android_keystore_auth_store_encrypts_loads_falls_back_and_prevents_resurrection() {
    let dir = tempdir().unwrap();
    let invoker = Arc::new(MockAndroidBridgeInvoker::new());
    let store = AndroidKeystoreAuthStore::new(invoker.clone(), FileAuthStore::new(dir.path()));

    // Missing required SAPISID / __Secure-3PAPISID cookie must be rejected.
    let bad_session = AuthSession {
        cookie_header: "PREF=tz=UTC".to_owned(),
        auth_user: 0,
        page_id: None,
        visitor_data: None,
        account_name: Some("Tester".to_owned()),
        is_premium: false,
    };
    assert!(matches!(
        store.save_session(&bad_session),
        Err(AuthError::MissingCookie(_))
    ));

    // Healthy Keystore path saves to Keystore and reports OsKeyring.
    let session = AuthSession {
        cookie_header: "SAPISID=abc123; __Secure-3PAPISID=xyz789".to_owned(),
        auth_user: 0,
        page_id: None,
        visitor_data: None,
        account_name: Some("Tester".to_owned()),
        is_premium: false,
    };
    store.save_session(&session).unwrap();
    assert_eq!(store.backend_kind(), CredentialBackendKind::OsKeyring);
    assert!(
        invoker
            .keystore_snapshot()
            .contains_key(ANDROID_KEYSTORE_KEY)
    );
    assert_eq!(store.load_session().unwrap(), Some(session.clone()));

    // Simulated Keymaster failure falls back deterministically to 0o600 FileAuthStore.
    invoker.set_keystore_write_failure(true);
    invoker.set_keystore_read_failure(true);
    store.save_session(&session).unwrap();
    assert_eq!(
        store.backend_kind(),
        CredentialBackendKind::EncryptedFallbackFile
    );
    assert_eq!(store.load_session().unwrap(), Some(session.clone()));

    // Dual-wipe on clear_session() must clear BOTH Keystore and fallback file so
    // old credentials cannot resurrect when Keystore recovers.
    invoker.set_keystore_write_failure(false);
    invoker.set_keystore_read_failure(false);
    store.clear_session().unwrap();
    assert!(
        !invoker
            .keystore_snapshot()
            .contains_key(ANDROID_KEYSTORE_KEY)
    );
    assert_eq!(store.load_session().unwrap(), None);
}

// The guard is a std mutex on purpose: each #[tokio::test] gets its own
// runtime, so a tokio::sync::Mutex could not serialize across them. It is
// never contended inside a runtime, only between test threads.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn android_inbound_jni_commands_and_telemetry_flow_into_playback_controller() {
    let _guard = bridge_test_guard();
    let invoker = Arc::new(MockAndroidBridgeInvoker::new());
    let bridge = AndroidMediaBridge::with_invoker(invoker);
    let mut cmd_rx = bridge.take_command_receiver().unwrap();
    let mut tel_rx = bridge.take_telemetry_receiver().unwrap();
    let mut auth_rx = bridge.take_auth_cookie_receiver().unwrap();

    // Exercise all 10 media command opcodes (Play..Stop).
    let expected = [
        (1, 0, MediaCommand::Play),
        (2, 0, MediaCommand::Pause),
        (3, 0, MediaCommand::TogglePlayPause),
        (4, 0, MediaCommand::Next),
        (5, 0, MediaCommand::Previous),
        (6, 12_345, MediaCommand::SeekMs(12_345)),
        (7, 0, MediaCommand::BecomingNoisy),
        (8, 0, MediaCommand::AudioFocusLostTransient),
        (9, 0, MediaCommand::AudioFocusGained),
        (10, 0, MediaCommand::Stop),
    ];
    for (opcode, arg, expected_cmd) in expected {
        assert_eq!(
            handle_inbound_media_command(opcode, arg),
            Some(expected_cmd)
        );
        assert_eq!(cmd_rx.recv().await.unwrap(), expected_cmd);
    }
    assert_eq!(handle_inbound_media_command(99, 0), None);

    // Advance active generation via load_and_play.
    bridge
        .load_and_play("http://127.0.0.1:45555/stream/track-a", sample_meta())
        .await
        .unwrap();
    let current_gen = bridge.current_generation();
    assert!(current_gen >= 1);

    // Stale generation progress/ended events must be filtered out.
    assert!(!handle_inbound_playback_progress(
        current_gen - 1,
        999,
        1000
    ));
    assert!(!handle_inbound_playback_state(current_gen - 1, 4, None));

    // Current generation progress & ended events flow through.
    assert!(handle_inbound_playback_progress(
        current_gen,
        55_000,
        245_000
    ));
    assert_eq!(bridge.position_ms().await, 55_000);
    assert!(handle_inbound_playback_state(current_gen, 4, None));

    assert_eq!(
        tel_rx.recv().await.unwrap(),
        AudioTelemetry::Progress {
            generation: current_gen,
            position_ms: 55_000,
            duration_ms: Some(245_000),
        }
    );
    assert_eq!(
        tel_rx.recv().await.unwrap(),
        AudioTelemetry::Ended {
            generation: current_gen,
        }
    );

    // Cookie capture validates SAPISID / __Secure-3PAPISID presence and routes on its own channel.
    assert!(!handle_inbound_auth_cookies("PREF=1"));
    assert!(handle_inbound_auth_cookies("SAPISID=secret123"));
    assert_eq!(auth_rx.recv().await.unwrap(), "SAPISID=secret123");
}

#[test]
fn android_repo_hygiene_and_security_contract_gates() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));

    // 1. Zero duplicate .kt files at platform/android/*.kt
    for legacy in [
        "platform/android/MainActivity.kt",
        "platform/android/PlaybackForegroundService.kt",
        "platform/android/KeystoreBridge.kt",
    ] {
        assert!(
            !root.join(legacy).exists(),
            "duplicate legacy Kotlin file must be deleted: {legacy}"
        );
    }

    let kt_dir = root.join("platform/android/src/main/kotlin/dev/resonance/ytmusic");
    for file in [
        "ResonanceNativeBridge.kt",
        "MainActivity.kt",
        "PlaybackForegroundService.kt",
        "KeystoreBridge.kt",
    ] {
        assert!(kt_dir.join(file).exists(), "missing Kotlin file: {file}");
    }

    // 2. ProGuard keep rules cover JNI bridges, Keystore, BotGuard & DSP processor
    let proguard = fs::read_to_string(root.join("platform/android/proguard-rules.pro")).unwrap();
    assert!(proguard.contains("-keep class dev.resonance.ytmusic.ResonanceNativeBridge { *; }"));
    assert!(proguard.contains("-keep class dev.resonance.ytmusic.KeystoreBridge { *; }"));
    assert!(
        proguard.contains("-keep class dev.resonance.ytmusic.BotGuardAttestationBridge { *; }")
    );
    assert!(
        proguard.contains("-keep class dev.resonance.ytmusic.ResonanceDspAudioProcessor { *; }")
    );
    assert!(proguard.contains("-keepattributes JavascriptInterface"));

    // 3. PlaybackForegroundService.kt security invariants
    let svc = fs::read_to_string(kt_dir.join("PlaybackForegroundService.kt")).unwrap();
    assert!(svc.contains("RECEIVER_NOT_EXPORTED"));
    assert!(svc.contains("uri.scheme == \"https\" && uri.host == \"music.youtube.com\""));
    assert!(svc.contains("\"127.0.0.1\""));
    assert!(svc.contains("ForwardingPlayer"));

    // 4. AndroidManifest.xml keeps usesCleartextTraffic="false"
    let manifest = fs::read_to_string(root.join("platform/android/AndroidManifest.xml")).unwrap();
    assert!(manifest.contains("android:usesCleartextTraffic=\"false\""));
    assert!(!manifest.contains("usesCleartextTraffic=\"true\""));
}

#[tokio::test]
async fn android_botguard_potoken_provider_mints_via_jni_and_rejects_bad_bindings() {
    let invoker = Arc::new(MockAndroidBridgeInvoker::new());
    invoker.set_botguard_po_token(Some("MnQ_mock_android_po_token_valid_123456".to_owned()));
    let provider = AndroidBotGuardPoTokenProvider::with_invoker(invoker.clone());

    let req = PoTokenRequest::new(
        "WEB_REMIX",
        PoTokenScope::Gvs,
        "dQw4w9WgXcQ",
        Some("CgtnS1N5XzRfTQ%3D%3D".to_owned()),
        false,
    );
    let token = provider.mint_token(&req).await.unwrap();
    assert_eq!(token.value, "MnQ_mock_android_po_token_valid_123456");
    assert_eq!(token.scope, PoTokenScope::Gvs);
    assert_eq!(provider.diagnostics().status, PoTokenHealthStatus::Healthy);
    assert_eq!(
        invoker.calls(),
        vec![BridgeCall::MintBotGuardPoToken {
            identifier: "CgtnS1N5XzRfTQ%3D%3D".to_owned(),
        }]
    );

    // Unsafe shell metacharacters in binding are rejected before crossing JNI.
    let bad_req = PoTokenRequest::new(
        "WEB_REMIX",
        PoTokenScope::Player,
        "bad;rm -rf /",
        None,
        false,
    );
    assert!(provider.mint_token(&bad_req).await.is_err());
    assert_eq!(invoker.calls().len(), 1);

    // Simulated WebView timeout / failure degrades cleanly without panicking.
    invoker.set_botguard_failure(true);
    let err = provider.mint_token(&req).await.unwrap_err();
    assert!(matches!(err, PoTokenError::Unavailable(_)));
    assert_eq!(
        provider.diagnostics().status,
        PoTokenHealthStatus::DegradedColdStart
    );
}
