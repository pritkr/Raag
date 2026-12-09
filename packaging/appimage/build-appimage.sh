#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Packages a prebuilt Linux x86_64 `resonance` binary into a portable AppImage.
set -euo pipefail

VERSION="${1:-0.1.0-beta.1}"
BIN_PATH="${2:-target/release/resonance}"
OUT_DIR="${3:-target/dist}"
APPDIR="target/appimage/Raag.AppDir"

rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" "$APPDIR/usr/share/metainfo" "$OUT_DIR"

install -Dm755 "$BIN_PATH" "$APPDIR/usr/bin/raag"
install -Dm644 packaging/flatpak/dev.resonance.ytmusic.desktop "$APPDIR/usr/share/applications/dev.resonance.ytmusic.desktop"
install -Dm644 packaging/flatpak/dev.resonance.ytmusic.desktop "$APPDIR/dev.resonance.ytmusic.desktop"
install -Dm644 packaging/flatpak/dev.resonance.ytmusic.metainfo.xml "$APPDIR/usr/share/metainfo/dev.resonance.ytmusic.metainfo.xml"

cat > "$APPDIR/AppRun" <<'EOF'
#!/usr/bin/env bash
HERE="$(dirname "$(readlink -f "${0}")")"
exec "${HERE}/usr/bin/raag" "$@"
EOF
chmod +x "$APPDIR/AppRun"

if ! command -v appimagetool >/dev/null 2>&1; then
  echo "error: appimagetool not found on PATH" >&2
  exit 1
fi

ARCH=x86_64 appimagetool "$APPDIR" "$OUT_DIR/Raag-${VERSION}-x86_64.AppImage"
echo "Built $OUT_DIR/Raag-${VERSION}-x86_64.AppImage"
