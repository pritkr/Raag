# Dependency Upgrade Cadence & Gate Matrix

Resonance (`Raag`) pins critical UI, YouTube protocol, and embedded JS runtime crates so upstream API churn never silently degrades playback or UI compliance. Follow this cadence and gate checklist for every upgrade.

## Cadence Summary

| Dependency | Current Pin | Cadence | Primary Risk Surface | Mandatory Gate Commands |
| --- | --- | --- | --- | --- |
| `nsh-core`, `nsh-base`, `nsh-engine`, `nsh-testing` | `=0.9.0` | **Quarterly** (or security patch) | Widget APIs, focus/accessibility, `theme.json` tokens, Android/iOS host ABI | `nsh check`, `cargo test --test interface_remediation_gate`, `cargo test --test architecture_gates_v2`, `nsh test` |
| `ytmapi-rs` | `0.3.4` | **Monthly** (or on `protocol-drift` issue) | InnerTube `browse`/`search`/`library` parser breakage | `cargo test --workspace`, `cargo run --bin client_probe -- --verify-canary`, `cargo test --test live_smoke -- --ignored` |
| `rustypipe` | `0.11.4` | **Monthly** (or on `protocol-drift` issue) | Fallback catalog/playback parsing & BotGuard helpers | `cargo test --workspace`, `cargo run --bin client_probe -- --verify-canary` |
| `rquickjs` | `0.9.0` | **Bi-monthly** (or on `yt-dlp-ejs` ES syntax bump) | `yt-dlp-ejs` AST parser (`meriyah`) compatibility, 64 MB/160 MB heap caps, 10s watchdog | `cargo test --test st1_persistence_ejs_remote_config_test`, `cargo run --bin client_probe -- --test-ejs-bundle <bundle>` |
| `symphonia` & `cpal` | `0.6` / `0.18` | **Quarterly** | Desktop Opus/AAC/FLAC decoding & lock-free RT PCM callback | `cargo test --features desktop-pcm --workspace`, `cargo test --test audio_dsp_parity_test` |
| `lofty` | `0.26` | **Quarterly** | Local-library tags/artwork, offline tagger, audio properties | `cargo test --workspace`, `cargo test --test offline_store_test` |
| AGP, Kotlin & Gradle (`platform/android`) | `9.5.3` / `2.5.0` / `9.9.3` | **Quarterly** | Android host build, built-in Kotlin, Media3 packaging | `gradle -p platform/android assembleDebug assembleRelease` |
| Flatpak runtime, Bun & relay images | GNOME `51` / `1.4.5` / Debian `13` | **Quarterly** | Desktop bundle ABI, preview bridge, relay container base | `bun run lint && bun test src/previewState.test.ts`, `docker build -f deploy/room-relay/Dockerfile .` |

## Upgrade Procedure

1. **Isolate one dependency family per PR** (never mix an `nsh` bump with a `ytmapi-rs` or `rquickjs` bump).
2. **Preserve hard invariants**:
   - Keep `nsh-*` explicitly pinned with `=` across `Cargo.toml` and workspace manifests until verified.
   - Confirm `cargo fmt --all -- --check`, `cargo check --workspace --all-targets`, and `cargo test --workspace` pass with zero warnings (`Cargo.toml` denies `unwrap_used`, `expect_used`, `panic`, `dead_code`, and `let_underscore_must_use`).
   - Run `cargo test --test architecture_gates_v2 --test interface_remediation_gate --test jni_contract_test`.
3. **Live protocol canary**:
   - For `ytmapi-rs`, `rustypipe`, or `rquickjs` bumps, run `cargo run --bin client_probe -- --verify-canary` and verify Free + Premium playback on at least one Desktop OS and one physical `arm64-v8a` Android device.
4. **Update `CHANGELOG.md`** under `[Unreleased]` with any user-visible changes or minimum OS/runtime adjustments.
