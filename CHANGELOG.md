# Changelog

All notable changes to **Raag (Resonance)** will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.0] - 2026-12-15

### Added
- **On-Device YouTube Video Mode**: a video-first workspace (Home, Subscriptions, Shorts, Trending, Watch, Channel, Search, Video Library) on anonymous `rustypipe` extraction, with HLS media staging, storyboard scrub previews, chapters, comments, SponsorBlock categories, Return YouTube Dislike, hold-for-2× / PiP / fullscreen gestures, resume, and resumable offline downloads. Android renders through Media3; desktop playback is opt-in via `desktop-mpv`.
- **Android 32-bit ARM**: the signed release APK now bundles `armeabi-v7a` next to `arm64-v8a`, so API 26+ armv7 devices install the same APK.
- **160% Volume Boost with True-Peak Limiting**: volume above 100% is a smoothed pre-gain into a stereo-linked look-ahead true-peak limiter (5 ms delay, −0.5 dBFS ceiling, 150 ms release) in the final DSP stage, so 150–160% stays loud and clear instead of clipping; the slider, accent readout, and boost icon follow the backend's DSP capability.
- **Desktop Native PCM + DSP Engine (`desktop-pcm`)**: Pure-Rust multi-codec decoding (`symphonia`: AAC/M4A, FLAC, MP3, Vorbis/OGG, WAV, MKV) wired to live OS audio output via `cpal` (CoreAudio, WASAPI, PipeWire/ALSA) with lock-free SPSC ring buffer rendering, sample-accurate gapless transitions, equal-power crossfade, 10-band parametric EQ, ReplayGain, loudness normalization, and silence skipping.
- **Native iOS Host & FFI Bridge (`platform/ios/`)**: Swift/Obj-C host integrating `AVAudioSession` background audio, `MPRemoteCommandCenter` / `MPNowPlayingInfoCenter`, Keychain Services persistence, `DCAppAttestService` attestation hook, and optional CarPlay browsing.
- **Native macOS AirPlay 2 Routing**: Objective-C / `AVRoutePickerView` bridge wired into `AirPlayTransport` on macOS.
- **Desktop Command Palette (`Ctrl/Cmd+P` / `Ctrl/Cmd+Shift+P`)**: Keyboard-first searchable overlay for playback, navigation, queue, DSP, backup, and theme actions.
- **Playlist Export & Import (M3U / JSON)**: Export active queues as `#EXTM3U` or Raag JSON v1 and import playlists directly into the queue.
- **Lyrics Timing Offset & Quick Translation Toggle**: Live `−100 ms` / `+100 ms` / `Reset` timing sync adjustment and one-tap translation toggle directly on the Lyrics screen.
- **Listen Together Collaborative Queue Editing**: Host toggle for guest queue editing plus synchronized add, reorder, and remove operations across the room relay.
- **Cross-Device Local Backup & Restore**: Versioned JSON backup and restore of settings and pinned collections (excluding authentication secrets).
- **Distribution & Code Signing**: Universal macOS (`arm64` + `x86_64`) builds, optional Apple Developer signing/notarization and Windows Authenticode signing in CI, plus package manifests under `packaging/` (F-Droid, Obtainium, Flatpak, AppImage, AUR, Homebrew Cask, Winget, Scoop).

### Changed
- **Native Shell 0.9.0**: Upgraded `nsh-core`, `nsh-base`, `nsh-engine`, and `nsh-testing` to the `=0.9.0` pin, migrated virtualized lists to the 0.9 `list()` API, adapted the PO-token provider signals/timeout variants, and refreshed release installers for the 0.9 CLI (`NSH_VERSION=v0.9.0`, `~/.nsh/bin`).
- **Dependency Refresh**: Bumped `lofty` 0.25→0.26, `symphonia` 0.5→0.6 (migrated to the 0.6 `AudioDecoder`/`GenericAudioBufferRef` API), `cpal` 0.15→0.18, Media3 1.5.1→1.11.1, AndroidX Core 1.15→1.19.1, AGP 8.7.2→9.5.3 with the built-in Kotlin migration, Kotlin 2.0.21→2.5.0, and refreshed the lockfiles (Vite 8.4.2, `@vitejs/plugin-react` 6.3.1, `lucide-react` 1.89). `rquickjs` stays pinned to 0.9 for the shared QuickJS link contract.
- **Toolchain & Runtime Refresh**: Android `compileSdk` 35→37, `targetSdk` 35→36 (Play submission floor), NDK 28.2→30.0, Gradle pinned to 9.9.3 in CI via `gradle/actions/setup-gradle` (replacing the unpinned distro `gradle`), JDK 17→21, Flatpak runtime GNOME 47→51, relay images `rust:1.86`→`rust:1.100.1` and Debian 12→13 (trixie), and Bun pinned to 1.4.5.
- **CI Actions Refresh**: Bumped GitHub Actions to `checkout@v7`, `upload-artifact@v7`, `download-artifact@v8`, `setup-java@v6`, `github-script@v9`, and `action-gh-release@v3`; pinned `gradle/actions/setup-gradle@v6.4.1` with Gradle 9.9.3 and Android build-tools 37.0.0 for AGP 9.5.

### Fixed
- Aligned Android auto-updater target slug (`android-arm64`) between `.github/workflows/release.yml` and `crates/core/src/updater/manifest.rs` (with backwards-compatible `android-arm64-v8a` alias matching).
- Derived package versions dynamically from release tags / `Cargo.toml` across macOS `Info.plist`, iOS `Info.plist`, Windows Inno Setup, and Linux `DEBIAN/control`.
- Fixed Linux `.deb` ALSA dependency (`libasound2t64 | libasound2`) for Debian 12 / Ubuntu 22.04 compatibility.
- Separated the default remote-config Ed25519 verifying key from the release-updater Ed25519 verifying key.
- Hardened `.github/workflows/probe.yml` to verify fetched `yt-dlp-ejs` bundles inside `rquickjs` before publishing and attach player-JS / client failure diagnostics to protocol-drift issues.
- Queue edge cases: Next on the last track and Previous on the first no longer restart playback, selecting the current row no longer resets position, and end-of-track transitions are claimed once so a duplicate event cannot skip a track.
- Playback recovery, pause/resume races, and the sleep-timer fade now restore the exact pre-fade volume, including boosted levels above 100%.

## [0.1.0-beta.1] - 2026-12-09

### Added
- Pure Rust YouTube Music client (`dev.resonance.ytmusic`) built on Native Shell (`NSH 0.7.0`) for Desktop and Android API 26+.
- Centralized InnerTube client matrix (`WEB_REMIX`, `VISIONOS`, `ANDROID_VR`, `TV_SAMSUNG`) with QuickJS-NG (`rquickjs`) EJS `n`-param / signature solver and zero-setup BotGuard PO-token minting.
- In-process loopback HTTP streaming proxy (`127.0.0.1`), 3-tier atomic cache (chunk cache, SQLite WAL metadata SWR, artwork LRU), and durable Offline Vault with `lofty` metadata/lyrics tagging.
- Local Media Library scanner with Android SAF support, synced karaoke lyrics cascade (YTM -> LRCLIB -> Better Lyrics), SponsorBlock `music_offtopic` auto-skip, Listen Together rooms, LAN Casting (Chromecast / DLNA), and signed Ed25519 auto-updater.
- Android Media3 background service, Android Auto browsing, AndroidKeyStore credential storage, WebView sign-in, and `ResonanceDspAudioProcessor`.
