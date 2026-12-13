#!/bin/bash
# Checks that a build may become a release, like ../scripts/release-check.ps1.
# Prints "ok" or "FAIL" per check and refuses when any check fails. With a
# Developer ID signed, notarized app it also makes the release zip; without,
# it makes the --unsigned-test zip and says that this is no release.
#
#   packaging/release-check.sh            tests, build, checks, zip
#   packaging/release-check.sh --no-build check dist/vietype.app as it is
#                                         (after packaging/notarize.sh)
#
# The checks, in order:
#   1. git has no uncommitted change.
#   2. cargo test passes; cargo clippy --all-targets has no warning.
#   3. build-app.sh builds and signs dist/vietype.app (unless --no-build).
#   4. The binary holds arm64 and x86_64, each for macOS 13.0, and links
#      only system libraries.
#   5. Info.plist: bundle id, versions = Cargo.toml, LSUIElement,
#      LSMinimumSystemVersion 13.0, executable, icon, copyright.
#   6. codesign --verify --deep --strict, and the signing state.
#   7. The binary runs (a dry run of "tieengs ") as arm64, and as x86_64
#      when Rosetta is installed.
#   8. The zip: made, its SHA256SUMS line verifies, and the app inside is
#      the same binary.
set -uo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD
export RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-stable}
BUILD=1
[ "${1:-}" = "--no-build" ] && BUILD=0
VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
APP=dist/vietype.app
BIN=$APP/Contents/MacOS/vietype
PLIST=$APP/Contents/Info.plist
OUT=dist/release-check
mkdir -p "$OUT"
FAILED=0
ok() { echo "ok   $1"; }
bad() { echo "FAIL $1"; FAILED=$((FAILED + 1)); }

echo "== vietype $VERSION release check"

# 1
DIRTY=$(git status --porcelain --untracked-files=normal | grep -v '^?? dist/' || true)
if [ -z "$DIRTY" ]; then ok "git: no uncommitted change"; else
    bad "git: $(echo "$DIRTY" | wc -l | tr -d ' ') uncommitted change(s)"; echo "$DIRTY" | head -10 | sed 's/^/     /'; fi

# 2
if cargo test --locked > "$OUT/test.txt" 2>&1; then
    ok "cargo test: $(grep -E '^test result: ok' "$OUT/test.txt" | tail -1)"
else bad "cargo test failed (see $OUT/test.txt)"; fi
if cargo clippy --locked --all-targets -- -D warnings > "$OUT/clippy.txt" 2>&1; then ok "cargo clippy --all-targets: no warning"
else bad "cargo clippy has warnings (see $OUT/clippy.txt)"; fi

# 3
if [ $BUILD = 1 ]; then
    if packaging/build-app.sh > "$OUT/build.txt" 2>&1; then ok "build-app.sh: built and signed $APP"
    else bad "build-app.sh failed (see $OUT/build.txt)"; tail -8 "$OUT/build.txt"; echo "$FAILED check(s) failed. No release."; exit 1; fi
fi
[ -x "$BIN" ] || { bad "no $BIN"; echo "$FAILED check(s) failed. No release."; exit 1; }
ok "binary $(stat -f %z "$BIN") bytes, bundle $(du -sk "$APP" | cut -f1) KB, SHA-256 $(shasum -a 256 "$BIN" | cut -d' ' -f1)"

# 4
ARCHS=$(lipo -archs "$BIN")
if [[ " $ARCHS " == *" arm64 "* && " $ARCHS " == *" x86_64 "* ]]; then ok "lipo -archs: $ARCHS"; else bad "lipo -archs: $ARCHS (want arm64 and x86_64)"; fi
for a in arm64 x86_64; do
    MINOS=$(otool -arch $a -l "$BIN" 2>/dev/null | awk '/LC_BUILD_VERSION/{f=1} f&&/minos/{print $2; exit}')
    if [ "$MINOS" = "13.0" ]; then ok "$a: minos $MINOS"; else bad "$a: minos ${MINOS:-?} (want 13.0)"; fi
done
LIBS=$(otool -arch all -L "$BIN" | grep -v ':$' | awk '{print $1}' | sort -u)
OTHER=$(echo "$LIBS" | grep -vE '^(/System/Library/|/usr/lib/)' || true)
if [ -z "$OTHER" ]; then ok "links only system libraries ($(echo "$LIBS" | grep -c .) of them)"; else bad "links non-system libraries: $OTHER"; fi

# 5
pl() { plutil -extract "$1" raw "$PLIST" 2>/dev/null; }
check_pl() { local v; v=$(pl "$1"); if [ "$v" = "$2" ]; then ok "Info.plist $1 = $v"; else bad "Info.plist $1 = ${v:-missing} (want $2)"; fi; }
check_pl CFBundleIdentifier com.tuanopoly.vietype
check_pl CFBundleShortVersionString "$VERSION"
check_pl CFBundleVersion "$VERSION"
check_pl CFBundleExecutable vietype
check_pl CFBundlePackageType APPL
check_pl LSUIElement true
check_pl LSMinimumSystemVersion 13.0
check_pl CFBundleIconFile AppIcon
if [ -s "$APP/Contents/Resources/AppIcon.icns" ]; then ok "AppIcon.icns, $(stat -f %z "$APP/Contents/Resources/AppIcon.icns") bytes"; else bad "no AppIcon.icns"; fi
CR=$(pl NSHumanReadableCopyright)
if [ -n "$CR" ]; then ok "Info.plist NSHumanReadableCopyright = $CR"; else bad "no NSHumanReadableCopyright"; fi

# 6
if codesign --verify --deep --strict "$APP" 2>"$OUT/codesign.txt"; then ok "codesign --verify --deep --strict"
else bad "codesign --verify --deep --strict: $(cat "$OUT/codesign.txt")"; fi
AUTH=$(codesign -dvv "$APP" 2>&1 | sed -n 's/^Authority=//p' | head -1)
RELEASE=0
if [[ "$AUTH" == "Developer ID Application:"* ]]; then
    RUNTIME=$(codesign -dv "$APP" 2>&1 | grep -c 'flags=.*runtime')
    STAPLED=no; xcrun stapler validate -q "$APP" >/dev/null 2>&1 && STAPLED=yes
    GK=$(spctl -a -vv -t exec "$APP" 2>&1 | tr '\n' ' ')
    echo "     signing: $AUTH, hardened runtime: $([ "$RUNTIME" -gt 0 ] && echo yes || echo no), notarized and stapled: $STAPLED"
    echo "     gatekeeper: $GK"
    if [ "$STAPLED" = yes ] && [[ "$GK" == *"source=Notarized Developer ID"* ]]; then RELEASE=1; ok "Developer ID, notarized"
    else bad "Developer ID signed but not notarized: run packaging/notarize.sh, then this with --no-build"; fi
else
    echo "     signing: ad-hoc. Not a release: no Developer ID identity on this Mac (see packaging/notarize.sh)."
fi

# 7
HOST_ARCH=$(uname -m)
if [ "$("$BIN" --dry-run 'tieengs ' 2>/dev/null)" = "tiếng " ]; then ok "runs as $HOST_ARCH: dry run gives \"tiếng \""; else bad "the $HOST_ARCH binary does not run a dry run"; fi
if [ "$HOST_ARCH" = "arm64" ]; then
    if arch -x86_64 /usr/bin/true 2>/dev/null; then
        if [ "$(arch -x86_64 "$BIN" --dry-run 'tieengs ' 2>/dev/null)" = "tiếng " ]; then ok "runs as x86_64 (Rosetta): dry run gives \"tiếng \""; else bad "the x86_64 binary does not run a dry run"; fi
    else
        echo "     x86_64 not run: Rosetta is not installed (softwareupdate --install-rosetta)"
    fi
fi

# 8
if [ $FAILED != 0 ]; then echo "$FAILED check(s) failed. No release."; exit 1; fi
if [ $RELEASE = 1 ]; then ZARG=""; ZIP=dist/vietype-mac-v$VERSION.zip
else ZARG="--unsigned-test"; ZIP=dist/vietype-mac-v$VERSION-unsigned-test.zip; fi
if packaging/make-release.sh $ZARG > "$OUT/zip.txt" 2>&1; then ok "make-release.sh $ZARG: $ZIP, $(stat -f %z "$ZIP") bytes"
else bad "make-release.sh failed: $(grep FAIL "$OUT/zip.txt" | head -1)"; echo "$FAILED check(s) failed. No release."; exit 1; fi
if (cd dist && grep -F "  $(basename "$ZIP")" SHA256SUMS | shasum -a 256 -c - >/dev/null 2>&1); then ok "SHA256SUMS: $(cd dist && grep -F "  $(basename "$ZIP")" SHA256SUMS)"
else bad "SHA256SUMS line for $ZIP does not verify"; fi
X=$(mktemp -d)
ditto -x -k "$ZIP" "$X"
if [ -x "$X/vietype.app/Contents/MacOS/vietype" ] && cmp -s "$X/vietype.app/Contents/MacOS/vietype" "$BIN" \
    && codesign --verify --deep --strict "$X/vietype.app" 2>/dev/null \
    && (cd "$X" && grep -F "  vietype.app/Contents/MacOS/vietype" "$ROOT/dist/SHA256SUMS" | shasum -a 256 -c - >/dev/null 2>&1); then ok "zip holds vietype.app with the same binary, signature and SHA256SUMS verify"
else bad "the zip's vietype.app differs or does not verify"; fi
rm -rf "$X"

if [ $FAILED != 0 ]; then echo "$FAILED check(s) failed. No release."; exit 1; fi
if [ $RELEASE = 1 ]; then echo "all checks passed: $ZIP is the release"
else echo "all checks passed for an ad-hoc build. $ZIP is a test zip, not a release."; fi
exit 0
