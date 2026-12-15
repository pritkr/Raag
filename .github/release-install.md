## Install

Download the asset for your platform from this release.

### macOS (universal: Apple silicon + Intel)
1. Open `Raag-macos-universal.dmg` (or unzip `Raag-macos-universal.zip`).
2. Drag **Raag** to **Applications**.
3. The build is ad-hoc signed, not notarized. First launch: right-click **Raag** → **Open**, or run `xattr -dr com.apple.quarantine /Applications/Raag.app`.

```sh
gh release download --repo pritkr/Raag -p 'Raag-macos-universal.zip' -D /tmp/raag
ditto -x -k /tmp/raag/Raag-macos-universal.zip /Applications
xattr -dr com.apple.quarantine /Applications/Raag.app
```

### Windows (x86_64)
Run `Raag-windows-setup.exe`. The installer is unsigned, so SmartScreen may ask for **More info → Run anyway**.

```powershell
gh release download --repo pritkr/Raag -p 'Raag-windows-setup.exe' -D $env:TEMP\raag
Start-Process "$env:TEMP\raag\Raag-windows-setup.exe" -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART'
```

### Linux (amd64)
Debian/Ubuntu (needs GTK 4 and WebKitGTK 6.0):

```sh
gh release download --repo pritkr/Raag -p 'Raag-linux-amd64.deb' -D /tmp/raag
sudo apt install /tmp/raag/Raag-linux-amd64.deb
```

Any distro via the portable tarball:

```sh
gh release download --repo pritkr/Raag -p 'Raag-*-linux-x86_64.tar.gz' -D /tmp/raag
tar -xzf /tmp/raag/Raag-*-linux-x86_64.tar.gz -C /tmp/raag
/tmp/raag/Raag/Raag
```

### Android (arm64-v8a + armeabi-v7a, API 26+)
One universal `Raag.apk`: 64-bit ARM devices use `arm64-v8a`, 32-bit ARM devices use `armeabi-v7a`. Sideload it (allow installs from your file manager) or:

```sh
gh release download --repo pritkr/Raag -p 'Raag.apk' -D /tmp/raag
adb install -r /tmp/raag/Raag.apk
```

### iOS
`raag-ios.zip` is an unsigned `.app` bundle for sideloading with Xcode, AltStore, or a similar tool.

---

## Agent install

Paste this into your coding agent (OpenCode, Claude Code, Codex, Cursor, …):

> Install the latest Raag release from https://github.com/pritkr/Raag/releases/latest on this machine. Detect the OS and CPU architecture, then download the matching asset with `gh release download --repo pritkr/Raag -p '<asset>' -D <tmpdir>`. Install it: macOS → extract to `/Applications` and clear the quarantine attribute; Windows → run the installer with `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART`; Linux → `sudo apt install ./Raag-linux-amd64.deb` (or unpack the tarball and keep its runtime directory together); Android → `adb install -r Raag.apk`. Do not modify the app bundle. Verify the app launches, then report the installed path and version.

Repository guidance for agents lives in [AGENTS.md](https://github.com/pritkr/Raag/blob/main/AGENTS.md): NSH pin, RT-audio rules, the split volume model and true-peak limiter, auth/security invariants, and build/test commands.
