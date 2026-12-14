#!/usr/bin/env bash
# Builds "WeBeep Sync.app" (and a .dmg) from the Rust sources.
#
#   packaging/macos/build-app.sh                 # host architecture
#   packaging/macos/build-app.sh --universal     # arm64 + x86_64 (needs both rustup targets)
#   packaging/macos/build-app.sh --no-dmg
#
# Signing: ad-hoc by default, so the app runs on this Mac. For distribution set
#   MACOS_IDENTITY="Developer ID Application: ..."  (hardened runtime is enabled)
# and notarize the resulting .dmg with `xcrun notarytool submit --wait`.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
OUT="$ROOT/target/macos"
APP="$OUT/WeBeep Sync.app"
UNIVERSAL=0
DMG=1
for arg in "$@"; do
  case "$arg" in
    --universal) UNIVERSAL=1 ;;
    --no-dmg) DMG=0 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"
cd "$ROOT"

if [[ $UNIVERSAL == 1 ]]; then
  cargo build --release -p webeep-sync --target aarch64-apple-darwin
  cargo build --release -p webeep-sync --target x86_64-apple-darwin
  BIN="$OUT/webeep-sync-universal"
  mkdir -p "$OUT"
  lipo -create -output "$BIN" \
    target/aarch64-apple-darwin/release/webeep-sync \
    target/x86_64-apple-darwin/release/webeep-sync
  ARCH="universal"
else
  cargo build --release -p webeep-sync
  BIN="target/release/webeep-sync"
  ARCH="$(uname -m)"
fi

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/webeep-sync"
cp "$ROOT/packaging/icons/icon.icns" "$APP/Contents/Resources/icon.icns"
sed "s/@VERSION@/$VERSION/g" "$ROOT/packaging/macos/Info.plist" > "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"

IDENTITY="${MACOS_IDENTITY:--}"
if [[ "$IDENTITY" == "-" ]]; then
  codesign --force --sign - "$APP"
else
  codesign --force --options runtime --timestamp --sign "$IDENTITY" "$APP"
fi
codesign --verify --strict --verbose=2 "$APP"
echo "built $APP ($VERSION, $ARCH)"

if [[ $DMG == 1 ]]; then
  DMG_PATH="$OUT/WeBeep Sync macOS-$ARCH.dmg"
  STAGE="$OUT/dmg-stage"
  rm -rf "$STAGE" "$DMG_PATH"
  mkdir -p "$STAGE"
  cp -R "$APP" "$STAGE/"
  ln -s /Applications "$STAGE/Applications"
  hdiutil create -volname "WeBeep Sync" -srcfolder "$STAGE" -ov -format UDZO "$DMG_PATH" >/dev/null
  rm -rf "$STAGE"
  echo "built $DMG_PATH"
fi
