# AGENTS.md — `src/` (Pure Rust NSH UI, Runtime Bridge & Binaries)

Load `.agents/skills/nsh` and `.agents/skills/nsh-design-guides` when designing or editing UI/reactivity. Pin stays `=0.9.0` (check local Cargo crate sources if upstream docs differ).

- **Entry & Capabilities:** `nsh.json` (`"rust": "."`, `"root": "App"`, `"theme": "theme.json"`). Add any new external domain to `nsh.json` `capabilities.network.hosts`. `src/lib.rs` exports `#[native_module("resonance/native")]` and `#[component] pub fn App()` (mounts `nsh_audio` driver, live engine bridge, desktop `app_window()`, and global shortcuts).
- **Binaries:**
  - `src/main.rs` (`resonance`) — Headless Tokio engine CLI (`--self-check`, `--fixture`).
  - `src/bin/nsh_preview.rs` — Runs real `resonance::App` inside `nsh_engine::Engine` with wall-clock audio simulation, serving view tree + events on `127.0.0.1:3001`.
  - `src/bin/client_probe.rs` — InnerTube client matrix probe (`--offline-sim`, `--verify-canary`, `--output`).
  - `src/bin/sign_config.rs` — Ed25519 config artifact signer/verifier (`--keygen`, `--sign`, `--verify`).
- **State (`src/store/`) & Background Engine (`src/live_engine/`):**
  - `src/store/` — 11 independent `global::<Slice>()` signals (`PlaybackSlice`, `CatalogSlice`, `LibrarySlice`, `MutationSlice`, `SettingsSlice`, `UiSlice`, `RoomsSlice`, `LocalMediaSlice`, `UpdaterSlice`, `CastSlice`, `VideoSlice`) plus `app_actions`, `catalog_actions`, `playback_actions`, `video_actions`. Runs on the NSH engine thread and must stay non-blocking.
  - `src/live_engine/` (`mod.rs`, `boot.rs`, `commands.rs`, `handlers/video.rs`) — `AppEngine` on a dedicated Tokio runtime off-thread, owning `HybridMusicProvider`, `PlaybackController`, `LoopbackProxy`, `OfflineVault`, `LocalMediaStore`, `CastManager`, `UpdaterService`, `MutationWorker`, `IntegrationsService`, `OnDeviceYouTubeExtractor`, the platform `VideoBackend`, and room tasks over `EngineCommand` / `LiveUpdate` (`crossbeam_channel`).
- **Design System (`src/ui/`) & Screens (`src/screens/`):**
  - `src/ui/` — `tokens.rs`, `icons.rs`, `text_format.rs`, and atomic `controls/` (`primitives`, `media_rows`, `cards`, `video_cards`, `transport`, `sheets`, `navigation`, `ambient`, `context_menu`, `cast_sheet`, `sleep_timer_sheet`, `speed_sheet`, `vault_widgets`).
  - `src/screens/` — `shell`, `home`, `explore`, `search`, `library`, `album`, `artist`, `now_playing`, `lyrics`, `queue`, `listen_together`, `local_files`, `settings`, `settings_dsp_card`, `settings_updater_card`, `auth_sign_in_sheet`, and the Video workspace (`video_home`, `video_subscriptions`, `video_shorts`, `video_watch`, `video_channel`, `video_search`, `video_library`).
  - **Enforced invariants:** Zero raw color literals (`rgb(`, `rgba(`, `0xFF`) in `src/screens/` and `src/ui/controls/`; `MOBILE_MIN_TOUCH_TARGET = 48.0`; `.pb_safe_area()`; `motion::duration_ms`; zero blur in virtualized lists; every `input()` calls `set_text_input_focused` and uses `theme().input`; no `.scrollbar(false)`; US spelling `"Canceled"`; destructive actions use `confirm_destructive`.
- **Auto-Updater (`src/updater/`):** Channel/semver validation, Ed25519/SHA-256 verification, install-mode detection, and audio-aware stage-on-quit service (`channels`, `manifest`, `verify`, `platform_env`, `manager`, `service`).
- **`nsh/audio` Driver (`platform/nsh_audio.rs`):** Keep the `AudioEvent` `spawn` pump scoped to `App()` (outside `effect`) with a monotonic generation guard so `effect` re-runs don't drop events.
- **Web Preview Bridge (`src/App.tsx`, `src/previewState.ts`, `server.ts`):** Express + Vite dev server (`:3000`) proxying live Rust `nsh_preview` (`127.0.0.1:3001`). Run `cargo build --bin nsh_preview && bun run dev`. Never duplicate app screens/state in TSX; keep a11y/RTL hygiene checked by `tests/interface_remediation_gate.rs`.

## How It Works
- **UI <-> Engine loop:** `App()` mounts `mount_nsh_audio_driver()` and `mount_live_engine_bridge()` on the NSH thread. UI actions update local `global::<Slice>()` signals (or optimistic `MutationSlice`) and dispatch `EngineCommand`s to `AppEngine`'s 2-thread Tokio runtime (`src/live_engine/`); an 80 ms non-blocking pump drains `LiveUpdate`s over `crossbeam_channel` into the 10 isolated slices so 250 ms playback ticks never re-render unrelated screens.
- **Desktop audio bridge:** `NshAudioBackend` (Tokio) sends `NshAudioControl` over `NshAudioBus` (`crossbeam_channel` + `Waker`) to `mount_nsh_audio_driver()` (NSH thread), which owns `audio_player` and feeds generation-tagged `AudioTelemetry` back to `PlaybackController` / `EventBus`.
- **Web preview:** `server.ts` (`:3000`) spawns/proxies `nsh_preview` (`127.0.0.1:3001`), which runs the real `resonance::App` in `nsh_engine::Engine` and streams Taffy `MountBatch` view trees + interactive events to the thin `src/App.tsx` renderer.
