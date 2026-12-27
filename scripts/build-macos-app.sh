#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_NAME="Sietch"
BUNDLE_DIR="$ROOT/target/release/bundle/macos"
APP_DIR="$BUNDLE_DIR/$APP_NAME.app"
BIN="$ROOT/target/release/sietch-desktop"
BRIDGE="$ROOT/target/release/sietch-bridge"
DAEMON="$ROOT/target/release/sietchd"
ICON="$ROOT/apps/desktop/src-tauri/icons/icon.icns"

INSTALL=0
for arg in "$@"; do
  case "$arg" in
    --install) INSTALL=1 ;;
    *) echo "Usage: $0 [--install]" >&2; exit 1 ;;
  esac
done

echo "[1/3] Building frontend..."
cd "$ROOT/apps/desktop/web"
if [ ! -d node_modules ]; then
  npm install
fi
npm run build

echo "[2/3] Building Rust release binaries..."
cd "$ROOT"
cargo build --release -p sietch-desktop -p sietch-bridge -p sietch-daemon

echo "[3/3] Assembling $APP_NAME.app..."
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"
cp "$BIN" "$APP_DIR/Contents/MacOS/sietch-desktop"
chmod +x "$APP_DIR/Contents/MacOS/sietch-desktop"
cp "$BRIDGE" "$APP_DIR/Contents/MacOS/sietch-bridge"
cp "$DAEMON" "$APP_DIR/Contents/MacOS/sietchd"
chmod +x "$APP_DIR/Contents/MacOS/sietch-bridge"
chmod +x "$APP_DIR/Contents/MacOS/sietchd"
cp "$ICON" "$APP_DIR/Contents/Resources/icon.icns"

VERSION="$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$ROOT/Cargo.toml" | head -n 1)"
VERSION="${VERSION:-0.1.0}"

cat > "$APP_DIR/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>ko</string>
  <key>CFBundleDisplayName</key>
  <string>Sietch</string>
  <key>CFBundleExecutable</key>
  <string>sietch-desktop</string>
  <key>CFBundleIconFile</key>
  <string>icon.icns</string>
  <key>CFBundleIdentifier</key>
  <string>com.local.sietch</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Sietch</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key>
  <string>12.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
PLIST

if command -v plutil >/dev/null 2>&1; then
  plutil -lint "$APP_DIR/Contents/Info.plist"
fi
if command -v codesign >/dev/null 2>&1; then
  codesign --force --deep --sign - "$APP_DIR"
  codesign --verify --deep --strict "$APP_DIR"
fi

echo "Built: $APP_DIR"
if [ "$INSTALL" -eq 1 ]; then
  dest="/Applications/$APP_NAME.app"
  stage="$dest.staging"
  # Reserve the staging path exclusively. Never overwrite another install.
  mkdir "$stage"
  trap 'rm -rf "$stage"' EXIT
  ditto "$APP_DIR" "$stage"
  test -x "$stage/Contents/MacOS/sietch-desktop"
  test -x "$stage/Contents/MacOS/sietch-bridge"
  test -x "$stage/Contents/MacOS/sietchd"
  diff -qr "$APP_DIR" "$stage"
  if command -v codesign >/dev/null 2>&1; then
    codesign --verify --deep --strict "$stage"
  fi
  if [ -e "$dest" ] || [ -L "$dest" ]; then
    test -d "$dest" && test ! -L "$dest" || exit 1
    if [ -x "$dest/Contents/MacOS/sietchd" ]; then
      "$dest/Contents/MacOS/sietchd" stop || true
    fi
    # Darwin swaps both names atomically. Failure leaves the old app in place,
    # success leaves it at the staging path for the EXIT trap.
    xcrun swift - "$stage" "$dest" <<'SWIFT'
import Darwin
if renamex_np(CommandLine.arguments[1], CommandLine.arguments[2], UInt32(RENAME_SWAP)) != 0 {
    perror("Cannot swap Sietch.app")
    exit(1)
}
SWIFT
  else
    mv "$stage" "$dest"
  fi
  echo "Installed: $dest"
fi
