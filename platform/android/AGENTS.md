# AGENTS.md — `platform/android/` (Android Host & Build)

Targets Android API 26+ (`compileSdk = 37`, `targetSdk = 36`, `arm64-v8a` + `armeabi-v7a`), pairing Pure Rust `libresonance.so` (`platform/android.rs` JNI bridge) with Kotlin shims where NSH `=0.9.0` lacks Android platform APIs.

- **Toolchain & Layout:** `.cargo/config.toml` configures NDK 30.0 `aarch64-linux-android26-clang` / `armv7a-linux-androideabi26-clang`, `llvm-ar`, and bindgen sysroot. Use system `gradle` 9.9.3 (CI pin; 9.6.0+ works) with no `gradlew`. `build.gradle.kts` uses AGP `9.5.3` with built-in Kotlin (`KGP 2.5.0`), reads `jniLibs` from `../../target/android-jniLibs`, and pins Media3 `1.11.1` plus AndroidX Core `1.19.1` for `compileSdk = 37`.
- **Kotlin Shims (`src/main/kotlin/dev/resonance/ytmusic/`):**
  - `MainActivity.kt` — Edge-to-edge insets, predictive back, `KeystoreBridge` probe, `PlaybackForegroundService` binding, immersive fullscreen, and Picture-in-Picture (`onUserLeaveHint`).
  - `ResonanceNativeBridge.kt` — `@Keep` R8-safe bidirectional JNI facade; command/state opcodes (including `video*`) must stay 1:1 with `platform/android.rs`.
  - `PlaybackForegroundService.kt` — Media3 ExoPlayer + `MediaLibraryService`/`MediaSessionService`, `AudioFocus`, `ACTION_AUDIO_BECOMING_NOISY`, DSP audio sink wiring, and muxed video/subtitle track loading (`loadVideoStream`).
  - `ResonanceDspAudioProcessor.kt` — Zero-copy Media3 `BaseAudioProcessor` forwarding direct PCM `ByteBuffer`s into Rust `DspPipeline`.
  - `AndroidAutoBrowseTree.kt` — Car-safe 2-level Media3 browse tree (`tab_home`, `tab_downloads`, `tab_library`, `tab_queue`; explicit `isBrowsable`/`isPlayable`; declared via `res/xml/automotive_app_desc.xml`).
  - `KeystoreBridge.kt` — `AndroidKeyStore` + `AES/GCM/NoPadding` 256-bit secret storage.
  - `WebViewSignInActivity.kt` — Ephemeral Google Sign-In WebView (`; wv` / `Version/X.Y` UA stripping, cookie capture to Rust, immediate wipe/destroy).
  - `BotGuardAttestationBridge.kt` — Hidden ephemeral WebView for zero-setup PO-token attestation (strictly `*.youtube.com`/`*.google.com`/`*.gstatic.com`, no disk persistence/logging).
  - `SafFolderPicker.kt` — Storage Access Framework (`ACTION_OPEN_DOCUMENT_TREE`) persistable read-only folder picker for local music.

## How It Works
- **Volume:** Music volume reaches Media3 as `0..=1.6` and the DSP renders the boost above 100%; video volume and cast volume stay `0..=1.0`. Keep music and video volume separate on the shared ExoPlayer, and zero the boost while video owns the player.
- **JNI & Audio loop:** Rust `AndroidMediaBridge` implements `AudioBackend` by invoking Kotlin `ResonanceNativeBridge` (`@Keep`) via `AndroidBridgeInvoker` (`MockAndroidBridgeInvoker` in desktop tests). Outbound `LoadAndPlay` passes only a `127.0.0.1` `LoopbackProxy` URL + `generation` to `PlaybackForegroundService` (Media3 ExoPlayer), which pipes decoded PCM direct `ByteBuffer`s through `ResonanceDspAudioProcessor` into Rust `DspPipeline` and sends progress/state/media-key opcodes back into Rust channels (`AudioTelemetry` / `MediaCommand`).
- **Auth, BotGuard, Auto & SAF:** `WebViewSignInActivity` strips `; wv` UA, hands `SAPISID`/`SID` cookies to Rust via `nativeOnAuthCookiesCaptured`, then wipes/destroys the WebView; `AndroidKeystoreAuthStore` encrypts sessions via `KeystoreBridge` (`0o600` fallback). `BotGuardAttestationBridge` runs ephemeral host-allowlisted attestation, `SafFolderPicker` grants persistable read-only URIs, and store updates sync Home/Downloads/Library/Queue into `AndroidAutoBrowseTree`.

- **Security & Contract Gates (`tests/phase4_hardening_and_qa.rs`, `tests/st4_android_jni_contract_test.rs`, `tests/w1e_android_jni_contract_test.rs`, `tests/lt3_auto_casting_test.rs`):** Keep `usesCleartextTraffic="false"` in `AndroidManifest.xml`, cleartext restricted to `127.0.0.1` in `res/xml/network_security_config.xml`, `RECEIVER_NOT_EXPORTED`, `FOREGROUND_SERVICE_MEDIA_PLAYBACK`, `.nomedia` in downloads dir, and 1:1 JNI opcodes.
- **Build, Shrink & Install:**
  ```sh
  cargo build --target aarch64-linux-android --release --lib && \
  cargo build --target armv7-linux-androideabi --release --lib && \
  mkdir -p target/android-jniLibs/arm64-v8a target/android-jniLibs/armeabi-v7a && \
  cp target/aarch64-linux-android/release/libresonance.so target/android-jniLibs/arm64-v8a/libresonance.so && \
  cp target/armv7-linux-androideabi/release/libresonance.so target/android-jniLibs/armeabi-v7a/libresonance.so && \
  gradle -p platform/android assembleDebug
  ```
  (Or `nsh package --target android --abi arm64-v8a --abi armeabi-v7a`, optionally `python3 scripts/shrink-android-apk.py` for DEFLATE `.so` compression + `zipalign`/`apksigner`.) Install via `adb install -r platform/android/build/outputs/apk/debug/resonance-android-debug.apk`.
