#!/bin/bash
# Builds dist/vietype.app: one universal binary (arm64 + x86_64), the
# Info.plist with the version from Cargo.toml, the app icon, then signs it
# with packaging/sign.sh (Developer ID if this Mac has one, ad-hoc if not).
# Needs no network: vietype has no crates to download.
#
#   packaging/build-app.sh             build and sign
#   packaging/build-app.sh --no-sign   build only (macOS will not run it)
#
# Also writes dist/vietype.app.dSYM, the symbols that turn the offsets in a
# crash report into function names (see packaging/README.md). It is not
# part of the zip.
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD
SIGN=1
[ "${1:-}" = "--no-sign" ] && SIGN=0

export RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-stable}
# SMAppService needs macOS 13; the binary says so too (LC_BUILD_VERSION minos).
export MACOSX_DEPLOYMENT_TARGET=13.0
# Keep symbols and line tables for the dSYM; the binary is stripped below.
export CARGO_PROFILE_RELEASE_STRIP=none
export CARGO_PROFILE_RELEASE_DEBUG=line-tables-only

VERSION=$(awk -F'"' '/^version = / && !s {print $2; s=1}' Cargo.toml)
DIST=$ROOT/dist
APP=$DIST/vietype.app
WORK=$DIST/build
TARGETS="aarch64-apple-darwin x86_64-apple-darwin"

for t in $TARGETS; do
    if ! rustup target list --installed | grep -qx "$t"; then
        echo "The Rust target $t is missing. Run once (needs network):"
        echo "  rustup target add $t --toolchain $RUSTUP_TOOLCHAIN"
        exit 1
    fi
done

echo "== vietype $VERSION: building $TARGETS"
for t in $TARGETS; do
    cargo build --release --locked --features external-lang-data --target "$t" --quiet
done

rm -rf "$APP" "$APP.dSYM" "$WORK"
mkdir -p "$WORK" "$APP/Contents/MacOS" "$APP/Contents/Resources"

BIN=$WORK/vietype
lipo -create -output "$BIN" \
    target/aarch64-apple-darwin/release/vietype \
    target/x86_64-apple-darwin/release/vietype
dsymutil "$BIN" -o "$APP.dSYM" 2>/dev/null || echo "warning: dsymutil failed; no dSYM"
strip "$BIN"
cp "$BIN" "$APP/Contents/MacOS/vietype"

LANG_DATA=""
for cand in "$ROOT/../assets/lang-data.bin.gz" "$ROOT/../vietype/assets/lang-data.bin.gz"; do
    if [ -f "$cand" ]; then
        LANG_DATA="$cand"
        break
    fi
done
[ -n "$LANG_DATA" ] || { echo "missing lang-data.bin.gz" >&2; exit 1; }
cp "$LANG_DATA" "$APP/Contents/Resources/lang-data.bin.gz"

cp packaging/Info.plist "$APP/Contents/Info.plist"
plutil -replace CFBundleShortVersionString -string "$VERSION" "$APP/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$VERSION" "$APP/Contents/Info.plist"
plutil -lint -s "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"

# The icon: every size of an .iconset from the 1024 px master.
SET=$WORK/AppIcon.iconset
mkdir -p "$SET"
for s in 16 32 128 256 512; do
    sips -z $s $s assets/AppIcon.png --out "$SET/icon_${s}x${s}.png" >/dev/null
    d=$((s * 2))
    sips -z $d $d assets/AppIcon.png --out "$SET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns -o "$APP/Contents/Resources/AppIcon.icns" "$SET"

rm -rf "$WORK"
echo "== built $APP"
echo "   archs: $(lipo -archs "$APP/Contents/MacOS/vietype")"
echo "   binary: $(stat -f %z "$APP/Contents/MacOS/vietype") bytes, bundle: $(du -sk "$APP" | cut -f1) KB"

if [ $SIGN = 1 ]; then
    packaging/sign.sh "$APP"
fi
