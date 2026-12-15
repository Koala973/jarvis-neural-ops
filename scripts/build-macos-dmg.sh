#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
usage() {
  echo "Usage: $0 [vMAJOR.MINOR.PATCH] [arm64|x86_64] [--skip-build]" >&2
  exit 2
}

skip_build=false
args=()
for arg in "$@"; do
  case "$arg" in
    --skip-build) skip_build=true ;;
    -*) usage ;;
    *) args+=("$arg") ;;
  esac
done
(( ${#args[@]} <= 2 )) || usage
VERSION=${args[0]:-v0.1.0}
ARCH=${args[1]:-$(uname -m)}
[[ "$VERSION" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || usage
[[ "$ARCH" == arm64 || "$ARCH" == x86_64 ]] || usage
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
export MACOSX_DEPLOYMENT_TARGET=13.0
BIN="$CARGO_TARGET_DIR/release"
if [[ "$ARCH" != "$(uname -m)" ]]; then
  triple="$ARCH-apple-darwin"
  [[ "$ARCH" != arm64 ]] || triple=aarch64-apple-darwin
  export CARGO_BUILD_TARGET="$triple"
  BIN="$CARGO_TARGET_DIR/$triple/release"
fi
if ! "$skip_build"; then
  (cd frontend && npm ci && npm run build)
  cargo build --release --workspace
fi

mkdir -p release
WORK=$(mktemp -d release/.jarvis.XXXXXXXX)
trap 'rm -rf "$WORK"' EXIT
ICONSET="$WORK/Jarvis.iconset"
STAGING="$WORK/staging"
APP="$STAGING/Jarvis.app"
RES="$APP/Contents/Resources"
mkdir -p "$ICONSET" "$RES/frontend" "$APP/Contents/MacOS"
for size in 16 32 128 256 512; do
  for scale in 1 2; do
    suffix=''
    if [[ "$scale" == 2 ]]; then suffix=@2x; fi
    pixels=$((size * scale))
    sips -z "$pixels" "$pixels" img/logo.png --out "$ICONSET/icon_${size}x${size}${suffix}.png" >/dev/null
  done
done
iconutil -c icns "$ICONSET" -o "$RES/Jarvis.icns"
plist="$APP/Contents/Info.plist"
cp macos/Info.plist "$plist"
for key in CFBundleVersion CFBundleShortVersionString; do
  plutil -replace "$key" -string "${VERSION#v}" "$plist"
done
plutil -lint "$plist"
for exe in Jarvis jarvis-daemon jarvis-ui jarvis-gateway; do
  lipo "$BIN/$exe" -verify_arch "$ARCH"
  cp "$BIN/$exe" "$APP/Contents/MacOS/$exe"
  chmod +x "$APP/Contents/MacOS/$exe"
done
[[ -f frontend/dist/index.html ]] || { echo 'Missing frontend/dist/index.html' >&2; exit 1; }
ditto frontend/dist "$RES/frontend/dist"
ditto rules "$RES/rules"
codesign --force --deep --sign - "$APP"
codesign --verify --deep --strict "$APP"
ln -s /Applications "$STAGING/Applications"
DMG="release/Jarvis-NeuralOps-${VERSION}-macos-${ARCH}.dmg"
hdiutil create -volname "JARVIS Neural Ops" -srcfolder "$STAGING" -ov -format UDZO "$DMG"
hdiutil verify "$DMG"
rm -rf release/Jarvis.app
mv "$APP" release/Jarvis.app
ls -lh "$DMG"
shasum -a 256 "$DMG"
