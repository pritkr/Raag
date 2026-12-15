# Raag `v0.1.0` Release, Live Smoke & Device QA Checklist

Use this playbook to provision CI signing secrets, validate real YouTube Music traffic and physical devices, and cut a signed release.

---

## 1. GitHub Actions Secrets Provisioning

Generate **two independent** Ed25519 keypairs with the workspace tool (never commit private keys and never reuse the remote-config key for binary release signing):

```sh
# Keypair 1: Remote client_matrix.json + solver_manifest.json (probe.yml)
cargo run --bin sign_config -- --keygen

# Keypair 2: Release updater latest.json (release.yml)
cargo run --bin sign_config -- --keygen
```

Configure the following repository secrets in **GitHub -> Settings -> Secrets and variables -> Actions**:

| Secret | Used By | Purpose |
| :--- | :--- | :--- |
| `RESONANCE_CONFIG_ED25519_PRIVKEY_HEX` | `probe.yml` | Signs `client_matrix.json` & `solver_manifest.json` published to `gh-pages` (`/config/v1/`). Pin the matching `PUBKEY_HEX` via `RAAG_CONFIG_ED25519_PUBKEY_HEX` or `DEFAULT_CONFIG_ED25519_PUBKEY_HEX` (`crates/core/src/innertube/remote_config.rs`). |
| `RESONANCE_UPDATER_ED25519_PRIVKEY_HEX` | `release.yml` | Signs `latest.json` -> `latest.json.sig` (independent from config key). Pin the matching `PUBKEY_HEX` via `RAAG_UPDATER_ED25519_PUBKEY_HEX` / `EMBEDDED_UPDATER_PUBKEY_HEX` (`crates/core/src/updater/manifest.rs`) and `nsh.json` `updater.publicKey`. |
| `NSH_UPDATER_PRIVATE_KEY` | `release.yml` | Optional native `nsh update-manifest` signing key matching `nsh.json` `updater.publicKey`. |
| `ANDROID_KEYSTORE_BASE64` | `release.yml` | Base64-encoded release `.jks`/`.keystore` (`base64 -w 0 release.keystore`). |
| `ANDROID_KEY_ALIAS` | `release.yml` | Key alias inside the Android release keystore. |
| `NSH_KEYSTORE_PASSWORD` | `release.yml` | Keystore password used by `nsh package` / `apksigner`. |
| `APPLE_CERTIFICATE_BASE64` / `APPLE_CERTIFICATE_PASSWORD` / `APPLE_SIGNING_IDENTITY` | `release.yml` | Optional Developer ID Application `.p12` certificate for macOS universal signing (Gatekeeper). |
| `APPLE_NOTARY_KEY_ID` / `APPLE_NOTARY_ISSUER_ID` / `APPLE_NOTARY_KEY_BASE64` | `release.yml` | Optional App Store Connect API `.p8` key for `xcrun notarytool` + `stapler`. |
| `WINDOWS_CERT_BASE64` / `WINDOWS_CERT_PASSWORD` / `WINDOWS_TIMESTAMP_URL` | `release.yml` | Optional Authenticode `.pfx` certificate for `signtool` (SmartScreen). |

Also:
- Enable **GitHub Pages** serving from the `gh-pages` branch so `https://pritkr.github.io/Raag/config/v1/client_matrix.json` and `.sig` are publicly reachable over HTTPS.
- Deploy the default public **Listen Together** relay from `deploy/room-relay/` (`fly launch --config deploy/room-relay/fly.toml --dockerfile deploy/room-relay/Dockerfile --copy-config`) and verify `GET /health` returns `200 OK`.

---

## 2. Live YouTube Music Traffic Verification

Run locally against live YouTube Music before tagging:

```sh
# 1. Full offline test & lint gate
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run --bin resonance -- --self-check

# 2. Live InnerTube client matrix canary + rquickjs EJS smoke
cargo run --release --bin client_probe -- --verify-canary --output /tmp/client_matrix.probed.json

# 3. Live network smoke suite (hits real InnerTube endpoints)
cargo test --test live_smoke -- --nocapture
```

Manual live checks with both a **Free** and **YouTube Music Premium** account:
- [ ] Sign-in via TV OAuth device code (`oauth2.googleapis.com`) and WebView/cookie capture.
- [ ] Play a free track via `WEB_REMIX` + EJS solver (verify audio starts `< 3s` cold, `< 1.5s` warm).
- [ ] Confirm Premium auto-detection switches format selection (`774` Opus / `141` AAC) without requiring GVS PO token.
- [ ] Like/unlike a track and add/remove a playlist track; confirm changes persist on `music.youtube.com`.
- [ ] Let a track play past 50% and confirm next-track pre-resolution + ATR watchtime sync.
- [ ] Toggle Airplane/Offline mode mid-session and confirm cached/downloaded tracks play with zero network errors.

---

## 3. Physical Device Matrix

### Android (`arm64-v8a`, API 26–35)
Build, shrink, and install:

```sh
cargo build --target aarch64-linux-android --release --lib
cargo build --target armv7-linux-androideabi --release --lib
mkdir -p target/android-jniLibs/arm64-v8a target/android-jniLibs/armeabi-v7a
cp target/aarch64-linux-android/release/libresonance.so target/android-jniLibs/arm64-v8a/libresonance.so
cp target/armv7-linux-androideabi/release/libresonance.so target/android-jniLibs/armeabi-v7a/libresonance.so
gradle -p platform/android assembleDebug
adb install -r platform/android/build/outputs/apk/debug/resonance-android-debug.apk
```

- [ ] Background playback continues with screen locked; notification controls & Bluetooth AVRCP play/pause/skip work.
- [ ] Unplugging headphones / disconnecting Bluetooth pauses playback (`ACTION_AUDIO_BECOMING_NOISY`).
- [ ] Zero-setup BotGuard PO-token mint succeeds on free/anonymous playback via `BotGuardAttestationBridge`.
- [ ] WebView sign-in captures cookies cleanly (`; wv` stripped) and persists in `AndroidKeyStore`.
- [ ] SAF folder picker imports local FLAC/MP3/M4A files and plays them via `/local/<id>`.
- [ ] Android Auto Desktop Head Unit (DHU) browses Home, Downloads, Library, and Queue and starts playback.
- [ ] EQ / ReplayGain / Silence Skip adjustments audibly apply through `ResonanceDspAudioProcessor`.

### Desktop (macOS, Linux, Windows)
- [ ] Credentials persist in OS Keychain / SecretService / Credential Manager (`desktop-native` enabled by default).
- [ ] System media keys (MPRIS / SMTC / macOS Now Playing) control playback and display live metadata.
- [ ] Listen Together creates/joins a room against your deployed `resonance-room-relay` and stays synced across 2 clients.
- [ ] LAN Casting discovers and casts to a Chromecast or DLNA receiver via `LanCastRelay`.

---

## 4. Cut Signed Beta Release (`v0.1.0-beta.1`)

```sh
git tag -a v0.1.0-beta.1 -m "Raag v0.1.0-beta.1"
git push origin v0.1.0-beta.1
```

After `.github/workflows/release.yml` completes:
1. Verify release assets exist for Android (`.apk`), macOS (`.dmg`/`.zip`), Windows (`setup.exe`), Linux (`.deb`/`.tar.gz`), and `latest.json` + `latest.json.sig`.
2. Switch an installed client to the **Beta** update channel in **Settings -> Updates**, trigger **Check for Updates**, and confirm Ed25519 + SHA-256 verification and staged install succeed.
