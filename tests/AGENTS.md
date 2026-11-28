# AGENTS.md — `tests/` (QA & Gate Suites)

Run targeted suites matching changed subsystems (`cargo test --test <name>`); headless UI tests seed deterministic data via `resonance::store::enable_fixture_mode(true)` + `nsh_testing::Headless`.

- **Architecture & UI Remediation Gates:**
  - `architecture_gates_v2` — NSH `=0.7.0` pin, Gate 0 proofs, EJS/memo, `client_matrix.json`, `HybridMusicProvider`, `<3s` cold / `<1.5s` warm / `<100MB` RSS, 50% prefetch, format matrix.
  - `architecture_v3_verification` — Modular store/controls/playback/parser decomposition, PO-token chain, EJS L2 memo, circuit breaker, Proxy v2 dual-buffer/coalescing, DSP pipeline, Offline Vault isolation.
  - `interface_remediation_gate` — Static UI/a11y hygiene (`src/screens/`, `src/ui/controls/`, `src/App.tsx`), destructive confirmation dialogs, Escape dismissal, 320px Light/Dark reflow.
  - `phase4_hardening_and_qa` — WCAG AA contrast, `>= 48dp` targets, `0ms` reduced motion, zero raw colors, Android manifest/receiver gates, 500+ virtual list recycling, startup/proxy latency.
  - `phase5_polish_and_ergonomics` — Mini-player, source telemetry, volume/mute, lyrics micro-seek, queue summary, offline toggle, global shortcuts & toast.
  - `stage2_and_stage3_verification` — Monotonic proxy `409`, secret redaction, ambient palette WCAG AA, zero blur in virtual lists.
- **Core, Audio, Proxy & Offline Suites:**
  - `core_unit_and_snapshots` — Cache, solver, lyrics, SponsorBlock, domain snapshots.
  - `proxy_and_fault_injection` — `LoopbackProxy` 256 KB chunks, `<50ms` offline replay, `403` re-resolution, corrupt chunk/DB self-heal, resume persistence.
  - `headless_ui` — Mobile (`390x844` Light/Dark) & Desktop (`1200x800`) end-to-end journeys.
  - `nsh_native_audio` — Live `nsh/audio` command/event loop via `EngineConfig::audio`.
  - `offline_store_test` — SQLite migration, atomic `.part` download, `lofty` tagging, `403`/`429` handling, startup recovery.
  - `potoken_mutations_test` — PO-token policy/caching/SSRF + InnerTube write mutations (`SAPISIDHASH`, FIFO, `401`/`429`).
  - `desktop_auth_media_test` — Desktop keyring auth, `souvlaki` MPRIS/SMTC bridge, redaction.
  - `live_smoke` — Live InnerTube network smoke test (hits network; separate from offline suites).
- **Wave / Milestone Offline Feature Suites:**
  - Foundation, Browse & UI: `w0_foundation_test`, `h0_account_truth_test`, `st1_persistence_ejs_remote_config_test`, `w1a_ui_craft_test`, `w1b_live_ejs_test`, `st3_live_browse_test`, `w1c_hybrid_browse_test`.
  - Audio, PCM/DSP & Android JNI: `st2_unified_audio_test`, `w1d_unified_audio_test`, `w2a_pcm_dsp_test`, `st4_android_jni_contract_test`, `w1e_android_jni_contract_test`.
  - Entities, Vault, Auth/Local & Rooms: `h2_differentiation_test`, `w2b_entity_vault_test`, `h3_ecosystem_auth_local_test`, `w2c_auth_local_media_test`, `w2d_listen_together_rooms_test`.
  - PO-Token, Auto-Updater, Android Auto & LAN Casting: `lt1_potoken_config_test`, `w3a_potoken_test`, `lt2_updater_test`, `w3b_updater_test`, `lt3_auto_casting_test`, `w3c_auto_casting_test`.
- **Web Preview Bridge Tests:** `bunx tsx --test src/previewState.test.ts` (reducer, tree versioning, host error formatting).

## How It Works
- **Deterministic UI & audio harnesses:** UI suites call `resonance::store::enable_fixture_mode(true)` (skipping `AppEngine` boot and seeding `crates/core/src/fixture.rs`) and drive `nsh_testing::Headless` across Mobile (`390x844`), Compact (`320x640`), and Desktop (`1200x800`) viewports; `nsh_native_audio` injects a recording `nsh_core::audio::AudioBackend` via `EngineConfig::audio`.
- **Offline isolation:** Proxy, offline-vault, room, updater, and PO-token suites spin up in-process `hyper` loopback servers (and `resonance_room_relay::spawn_relay`), while Android JNI/Keystore suites swap in `MockAndroidBridgeInvoker` and static-check `AndroidManifest.xml` + Kotlin sources—keeping all suites offline except `live_smoke`.
