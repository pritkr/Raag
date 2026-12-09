# Raag Native iOS Host (`platform/ios/`)

Swift Package providing the native iOS runtime shims for Resonance (`dev.resonance.ytmusic`):

- **`RaagAudioSessionManager.swift`**: Configures `AVAudioSession` (`.playback` + AirPlay / Bluetooth A2DP), streams local loopback URLs via `AVPlayer`, handles phone-call interruptions and headphone unplug route changes, and wires `MPRemoteCommandCenter` + `MPNowPlayingInfoCenter`.
- **`RaagKeychainBridge.swift`**: Persists YouTube Music sessions in iOS Keychain Services (`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`).
- **`RaagAppAttestBridge.swift`**: Hardware-backed `DCAppAttestService` attestation hook for `IosAppAttestPoTokenProvider`.
- **`RaagCarPlaySceneDelegate.swift`**: Optional CarPlay `CPTemplateApplicationSceneDelegate` exposing Home, Downloads, Library, and Queue tabs.
- **`RaagIosHostBootstrap.swift`**: Registers all Swift C-convention callbacks with Rust's `raag_ios_register_host_callbacks` (`platform/ios.rs`).

## Wiring into Xcode / IPA

1. Compile the Rust library for `aarch64-apple-ios`:
   `cargo build --release --target aarch64-apple-ios --lib`
2. Add `platform/ios/` as a local Swift Package dependency (`RaagIosHost`) and link `libresonance.a`.
3. Call `RaagIosHostBootstrap.installBridge()` in `application(_:didFinishLaunchingWithOptions:)` before launching the NSH root view.
4. Enable Background Modes (`Audio, AirPlay, and Picture in Picture`), Keychain Sharing (optional), and App Attest capabilities in Xcode Signing & Capabilities.
