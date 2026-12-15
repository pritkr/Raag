# Embedded EJS solver bundle

`yt.solver.raag.js` vendors the upstream [yt-dlp/ejs](https://github.com/yt-dlp/ejs)
0.9.0 solver so signature / `n`-challenge solving works on a cold install with
no network round-trip to the remote-config updater.

It is a concatenation of the two upstream artifacts (both Unlicense):

1. `yt.solver.lib.min.js` — meriyah parser + astring generator (defines `lib`).
2. `yt.solver.core.min.js` — the `jsc(input)` challenge solver.

Between them sits a small shim that provides the `require()` and
`structuredClone()` helpers the core bundle expects in a Node/Deno runtime, and
a tail that exposes the ES-module default export as a plain callable `jsc`.

- Upstream: <https://github.com/yt-dlp/ejs/releases/tag/0.9.0>
- License: Unlicense (public domain)
- Integrity: see `sha256_hex` in `solver_manifest.json`
- Runtime contract: entrypoint `jsc`, executed inside `rquickjs` (QuickJS-NG)
  with the 10 s watchdog; see `crates/core/src/solver/`.

`RemoteConfigSyncService::sync_solver_manifest` may hot-swap a newer verified
bundle into `<data_dir>/ejs/`; the embedded copy is the offline fallback.
