# Packaging & Distribution Channels (`packaging/`)

Ready-to-submit manifests for every official Raag (`dev.resonance.ytmusic`) distribution channel:

- **Android:**
  - `fdroid/dev.resonance.ytmusic.yml` — F-Droid / IzzyOnDroid reproducible build recipe.
  - `obtainium/raag-obtainium.json` — Obtainium direct GitHub Release APK config.
- **Linux:**
  - `flatpak/dev.resonance.ytmusic.yml` (+ `.desktop` and `.metainfo.xml`) — Flathub Flatpak manifest.
  - `appimage/build-appimage.sh` — Portable x86_64 AppImage bundler.
  - `aur/PKGBUILD` — Arch User Repository package recipe.
- **macOS:**
  - `homebrew/raag.rb` — Homebrew Cask pointing at the signed universal (`arm64` + `x86_64`) `.dmg`.
- **Windows:**
  - `winget/Resonance.Raag*.yaml` — Microsoft Winget multi-file manifest (`inno` setup installer).
  - `scoop/raag.json` — Scoop portable `.zip` manifest with `autoupdate`.

After tagging a release (`vX.Y.Z`), replace placeholder `REPLACE_WITH_RELEASE_SHA256` / `:no_check` entries with the checksums published in `latest.json`.
