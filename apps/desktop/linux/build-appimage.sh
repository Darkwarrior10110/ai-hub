#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(CDPATH= cd -- "$SCRIPT_DIR/../../.." && pwd)"
DESKTOP_DIR="$REPO_ROOT/apps/desktop"
TAURI_DIR="$DESKTOP_DIR/src-tauri"
MANIFEST_PATH="$TAURI_DIR/Cargo.toml"

HOST_ARCH="$(uname -m)"
case "$HOST_ARCH" in
  x86_64|amd64)
    APPIMAGE_ARCH="x86_64"
    ;;
  aarch64|arm64)
    APPIMAGE_ARCH="aarch64"
    ;;
  *)
    echo "[AI-HUB BUILD] Unsupported Linux architecture: $HOST_ARCH" >&2
    exit 1
    ;;
esac

echo "[1/5] Building AI-Hub frontend bundle..."
npm --prefix "$DESKTOP_DIR" run build

echo "[2/5] Compiling AI-Hub Linux release binaries (app, ai-hub-installer, ai-hub-appimage)..."
CARGO_JOBS="${CARGO_BUILD_JOBS:-1}"
cargo build --release --manifest-path "$MANIFEST_PATH" \
  -j "$CARGO_JOBS" \
  --bin app \
  --bin ai-hub-installer \
  --bin ai-hub-appimage

RELEASE_DIR="$TAURI_DIR/target/release"
for bin in app ai-hub-installer ai-hub-appimage; do
  if [ ! -x "$RELEASE_DIR/$bin" ]; then
    echo "[AI-HUB BUILD] Missing compiled release binary: $RELEASE_DIR/$bin" >&2
    exit 1
  fi
done

echo "[3/5] Assembling AppDir..."
BUNDLE_DIR="$RELEASE_DIR/bundle/appimage"
APPDIR="$BUNDLE_DIR/AI-Hub.AppDir"
rm -rf "$APPDIR"
mkdir -p \
  "$APPDIR/usr/bin" \
  "$APPDIR/usr/share/applications" \
  "$APPDIR/usr/share/icons/hicolor/128x128/apps"

install -m 0755 "$RELEASE_DIR/app" "$APPDIR/usr/bin/ai-hub"
install -m 0755 "$RELEASE_DIR/ai-hub-installer" "$APPDIR/usr/bin/ai-hub-installer"
install -m 0755 "$RELEASE_DIR/ai-hub-appimage" "$APPDIR/usr/bin/ai-hub-appimage"
install -m 0755 "$SCRIPT_DIR/AppRun" "$APPDIR/AppRun"

install -m 0644 "$SCRIPT_DIR/ai-hub.desktop" "$APPDIR/ai-hub.desktop"
install -m 0644 "$SCRIPT_DIR/ai-hub.desktop" "$APPDIR/usr/share/applications/ai-hub.desktop"

ICON_SRC="$TAURI_DIR/icons/128x128.png"
if [ ! -f "$ICON_SRC" ]; then
  ICON_SRC="$TAURI_DIR/icons/icon.png"
fi
install -m 0644 "$ICON_SRC" "$APPDIR/ai-hub.png"
install -m 0644 "$ICON_SRC" "$APPDIR/.DirIcon"
install -m 0644 "$ICON_SRC" "$APPDIR/usr/share/icons/hicolor/128x128/apps/ai-hub.png"

if command -v desktop-file-validate >/dev/null 2>&1; then
  desktop-file-validate "$APPDIR/ai-hub.desktop"
fi

echo "[4/5] Locating or caching appimagetool ($APPIMAGE_ARCH)..."
TOOLS_CACHE="${XDG_CACHE_HOME:-$HOME/.cache}/ai-hub/tools"
APPIMAGETOOL_BIN="${AI_HUB_APPIMAGETOOL:-$TOOLS_CACHE/appimagetool-${APPIMAGE_ARCH}.AppImage}"

if [ ! -x "$APPIMAGETOOL_BIN" ]; then
  mkdir -p "$(dirname "$APPIMAGETOOL_BIN")"
  TOOL_URL="https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-${APPIMAGE_ARCH}.AppImage"
  TMP_TOOL="${APPIMAGETOOL_BIN}.part.$$"
  echo "Downloading appimagetool from $TOOL_URL ..."
  curl -fL --proto "=https" --retry 3 -o "$TMP_TOOL" "$TOOL_URL"
  chmod 0755 "$TMP_TOOL"
  mv -f "$TMP_TOOL" "$APPIMAGETOOL_BIN"
fi

echo "[5/5] Packaging AI-Hub.AppImage..."
OUT_BUNDLE_APPIMAGE="$BUNDLE_DIR/AI-Hub.AppImage"
TMP_APPIMAGE="${OUT_BUNDLE_APPIMAGE}.tmp.$$"
rm -f "$TMP_APPIMAGE" "$OUT_BUNDLE_APPIMAGE"

ARCH="$APPIMAGE_ARCH" APPIMAGE_EXTRACT_AND_RUN=1 "$APPIMAGETOOL_BIN" --no-appstream "$APPDIR" "$TMP_APPIMAGE"
chmod 0755 "$TMP_APPIMAGE"
mv -f "$TMP_APPIMAGE" "$OUT_BUNDLE_APPIMAGE"

DIST_DIR="$REPO_ROOT/dist/linux"
mkdir -p "$DIST_DIR"
OUT_DIST_APPIMAGE="$DIST_DIR/AI-Hub.AppImage"
TMP_DIST="${OUT_DIST_APPIMAGE}.tmp.$$"
cp "$OUT_BUNDLE_APPIMAGE" "$TMP_DIST"
chmod 0755 "$TMP_DIST"
mv -f "$TMP_DIST" "$OUT_DIST_APPIMAGE"

# Verify Type-2 AppImage ELF header & magic bytes ('\x7fELF' + 'AI\x02' at offset 8)
python3 - "$OUT_DIST_APPIMAGE" <<'PY'
import sys
p = sys.argv[1]
with open(p, "rb") as f:
    hdr = f.read(64)
assert hdr[:4] == b"\x7fELF", f"Missing ELF magic in {p}"
assert hdr[4] == 2 and hdr[5] == 1, f"Not 64-bit little-endian ELF in {p}"
assert hdr[8:11] == b"AI\x02", f"Missing Type-2 AppImage magic AI\\x02 in {p}: {hdr[8:11]!r}"
print(f"Verified Type-2 AppImage header for {p}")
PY

OFFSET_CHECK="$(APPIMAGE_EXTRACT_AND_RUN=1 "$OUT_DIST_APPIMAGE" --appimage-offset || true)"
if [ -z "$OFFSET_CHECK" ]; then
  echo "[AI-HUB BUILD] Warning: --appimage-offset returned empty output" >&2
  exit 1
fi

echo
echo "Built AI-Hub AppImage successfully:"
echo "  Bundle path: $OUT_BUNDLE_APPIMAGE"
echo "  Dist path:   $OUT_DIST_APPIMAGE"
echo "  SquashFS offset: $OFFSET_CHECK"
