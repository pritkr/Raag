# AGENTS.md — Resonance (`Raag`)

Pure Rust YouTube Music client (`GPL-3.0-or-later`, Rust `2024`, package `resonance`, app ID `dev.resonance.ytmusic`) on **NSH `=0.9.0`** (`nsh.json`: `"root": "App"`, `"rust": "."`, `"theme": "theme.json"`). Targets Desktop and Android API 26+ (`compileSdk = 37`, `targetSdk = 36`, `arm64-v8a` + `armeabi-v7a`).

## Workspace & Nested Docs
- `crates/` ([crates/AGENTS.md](crates/AGENTS.md)) — Workspace crates: `contract` (frozen traits/domain/state), `core` (InnerTube/hybrid providers, EJS solver, PO-token chain, 3-tier cache, Proxy v2, PCM/DSP engine, offline vault, local media, Listen Together rooms, LAN casting, updater, integrations), and `room-relay` (zero-DB Listen Together relay binary).
- `src/` ([src/AGENTS.md](src/AGENTS.md)) — Pure Rust NSH UI (`lib.rs`, `store/`, `live_engine/`, `ui/`, `screens/`, `updater/`), Rust binaries (`main.rs`, `bin/client_probe.rs`, `bin/nsh_preview.rs`, `bin/sign_config.rs`), and thin web preview bridge (`src/App.tsx`, `src/previewState.ts`, `server.ts`).
- `platform/` ([platform/android/AGENTS.md](platform/android/AGENTS.md)) — `mod.rs` (platform factories/clipboard), `nsh_audio.rs` (`nsh/audio` driver), `pcm_backend.rs` (lock-free RT PCM + `cpal` output), `desktop.rs` (OS keyring + `souvlaki` MPRIS/SMTC), `desktop_potoken.rs` (desktop WebView BotGuard), `android.rs` (JNI bridge), `ios.rs` + `platform/ios/` (Swift/Obj-C host: AVAudioSession, Now Playing, Keychain, App Attest, CarPlay), and `platform/android/` (Media3/Android Auto/Keystore/WebView/BotGuard/DSP/SAF Kotlin host).
- `tests/` ([tests/AGENTS.md](tests/AGENTS.md)) — Offline integration, headless NSH UI, audio/DSP, proxy fault, JNI contract, remediation, and architecture gate suites (plus `src/previewState.test.ts`).
- Config & CI: `config/client_matrix.json`, `assets/ejs/solver_manifest.json`, `scripts/shrink-android-apk.py`, `.github/workflows/{ci,probe,release}.yml`.
- `.nsh/`, `target/`, `_refs/` — Generated/ignored. **Never** edit `.nsh/rust/`. `_refs/` is study-only.

## Hard Invariants (Enforced by `tests/`)
- **NSH pin:** Keep `nsh-core`, `nsh-base`, `nsh-engine`, `nsh-testing` pinned to `=0.9.0`.
- **UI & Theme:** Compose `src/screens/` from `src/ui/` + `theme.json` (`nsh_base::theme()`). Zero raw color literals (`rgb(`, `rgba(`, `0xFF`) in `src/screens/` or `src/ui/controls/`; `>= 48dp` touch targets; `.pb_safe_area()`; no blur in virtual lists; honor `motion::duration_ms`; call `set_text_input_focused` and use `theme().input` on every `input()`; never hide scrollbars (`.scrollbar(false)`); use US spelling `"Canceled"`. Never implement app screens/state in `src/App.tsx`.
- **Threading & RT Audio:** Never block the NSH engine thread (`src/store/`, `platform/nsh_audio.rs`); run Tokio/network/SQLite in `src/live_engine/` over `crossbeam_channel`. Keep `RtAudioRenderCallback::render` (`platform/pcm_backend.rs`) allocation-, lock-, syscall-, and log-free.
- **Security & Auth:** Never send browser cookies or Web PO tokens to `ANDROID_VR` or `IOS` (`AuthMode::AnonymousOnly`). Keep Android `usesCleartextTraffic="false"` (`127.0.0.1` only in `network_security_config.xml`) and `RECEIVER_NOT_EXPORTED`. Redact secrets/cookies/OAuth/PO tokens/signed URLs in logs.
- **Video:** Desktop video playback is opt-in via `desktop-mpv` (system `libmpv`); never add it to `default` or `desktop-native`, because release workflows build without libmpv. Android video goes through Media3 only, and video extraction stays anonymous (`AuthMode::AnonymousOnly`).
- **Volume & DSP:** User volume `0..=1.6` splits at 100% via `contract::state::split_volume`: player gain ≤ 1.0, the remainder is DSP pre-gain. Only backends that run `DspPipeline` (desktop `desktop-pcm`, Android Media3) may exceed 100%; `nsh/audio`, iOS, cast and video stay ≤ 100%. The stereo look-ahead true-peak limiter stays last in the pipeline, always on, and RT-safe (no alloc/lock/log). Slider max comes from `store::max_volume()`, never hardcoded.
- **Licensing & JS:** `GPL-3.0-or-later`. Use `bun` / `bunx` (never `npm`/`npx`/`yarn`/`pnpm`) for JS tooling.

## Core Commands & Skills
- Check / Fmt: `cargo fmt --all -- --check` | `cargo check --workspace --all-targets` | `nsh check`
- Test: `cargo test --workspace` | `nsh test` | `bun run lint` | `bun test src/previewState.test.ts`
- Smoke / Tools: `cargo run --bin resonance -- --self-check` | `--fixture` | `cargo run --bin client_probe` | `cargo run --bin sign_config -- --help` | `cargo run -p resonance-room-relay`
- Build / Preview: `nsh build` | `nsh run` | `cargo build --bin nsh_preview && bun run dev`
- Cargo features: default `provider-ytmapi`, `provider-rustypipe`, `lan-casting`, `desktop-native` (`desktop-keyring` + `desktop-mpris` + `desktop-pcm` for native `cpal`/`symphonia` playback).
- Official NSH skills (`.agents/skills/`): `nsh`, `nsh-design-guides`.
