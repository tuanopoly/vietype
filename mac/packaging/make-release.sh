#!/bin/bash
# Makes the release zip that friends download, dist/vietype-mac-v<version>.zip
# (the name the update check looks for), with `ditto -c -k --keepParent`, and
# its line in dist/SHA256SUMS. It refuses unless dist/vietype.app is signed
# with a Developer ID, notarized and stapled, and accepted by Gatekeeper.
#
#   packaging/make-release.sh                  the release zip
#   packaging/make-release.sh --unsigned-test  a test zip of any build,
#       dist/vietype-mac-v<version>-unsigned-test.zip: never a release, and
#       its name does not count as a Mac build for the update check
#
# Order: build-app.sh, notarize.sh, then this. Upload the zip to the GitHub
# release v<version> and put both SHA-256 lines in its notes.
set -euo pipefail
cd "$(dirname "$0")/.."
TEST=0
case "${1:-}" in
    "") ;;
    --unsigned-test) TEST=1 ;;
    *) echo "usage: packaging/make-release.sh [--unsigned-test]"; exit 2 ;;
esac

VERSION=$(awk -F'"' '/^version = / && !s {print $2; s=1}' Cargo.toml)
DIST=dist
APP=$DIST/vietype.app
[ -d "$APP" ] || { echo "No $APP. Run packaging/build-app.sh first."; exit 1; }

no_release() { echo "FAIL $1"; echo "No release. (A zip for testing only: packaging/make-release.sh --unsigned-test)"; exit 1; }

PV=$(plutil -extract CFBundleShortVersionString raw "$APP/Contents/Info.plist")
[ "$PV" = "$VERSION" ] || no_release "the app is version $PV, Cargo.toml says $VERSION: build again"
codesign --verify --deep --strict "$APP" || no_release "the signature does not verify"

if [ $TEST = 0 ]; then
    AUTH=$(codesign -dvv "$APP" 2>&1 | awk -F= '/^Authority=/ && !s {print $2; s=1}')
    [[ "$AUTH" == "Developer ID Application:"* ]] || no_release "not signed with a Developer ID (signature: ${AUTH:-ad-hoc}); see packaging/notarize.sh"
    xcrun stapler validate -q "$APP" >/dev/null 2>&1 || no_release "no notarization ticket stapled; run packaging/notarize.sh"
    GK=$(spctl -a -vv -t exec "$APP" 2>&1 || true)
    echo "$GK" | grep -q ': accepted' || no_release "Gatekeeper does not accept the app: $GK"
    echo "$GK" | grep -q 'source=Notarized Developer ID' || no_release "Gatekeeper does not see it as notarized: $GK"
    NAME=vietype-mac-v$VERSION.zip
    [ -e "$DIST/$NAME" ] && no_release "$DIST/$NAME exists already"
else
    echo "warning: --unsigned-test: this zip is not a release."
    NAME=vietype-mac-v$VERSION-unsigned-test.zip
    rm -f "$DIST/$NAME"
fi

STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
ditto "$APP" "$STAGE/vietype.app"
[ -f docs/huong-dan-mac.txt ] && cp docs/huong-dan-mac.txt "$STAGE/huong-dan-mac.txt"
ditto -c -k "$STAGE" "$DIST/$NAME"

# One line per zip, the newest last; a zip made again replaces its line.
SUMS=$DIST/SHA256SUMS
LINE=$(cd "$DIST" && shasum -a 256 "$NAME")
BINLINE="$(shasum -a 256 "$APP/Contents/MacOS/vietype" | cut -d' ' -f1)  vietype.app/Contents/MacOS/vietype"
touch "$SUMS"
grep -vF "  $NAME" "$SUMS" | grep -vF "  vietype.app/Contents/MacOS/vietype" | grep -vF "  ${NAME%.zip}/" > "$SUMS.new" || true
printf '%s\n%s\n' "$LINE" "$BINLINE" >> "$SUMS.new"
mv "$SUMS.new" "$SUMS"
(cd "$DIST" && grep -F "  $NAME" SHA256SUMS | shasum -a 256 -c -)

if [ -d "$APP.dSYM" ]; then
    rm -f "$DIST/${NAME%.zip}.dSYM.zip"
    ditto -c -k --keepParent "$APP.dSYM" "$DIST/${NAME%.zip}.dSYM.zip"
fi

echo "== wrote $DIST/$NAME, $(stat -f %z "$DIST/$NAME") bytes"
echo "   $LINE"
echo "   $BINLINE"
[ -e "$DIST/${NAME%.zip}.dSYM.zip" ] && echo "   symbols for crash reports, keep it with the release: $DIST/${NAME%.zip}.dSYM.zip"
exit 0
