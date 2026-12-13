#!/bin/bash
# Makes a disk image for friends who prefer drag-to-Applications,
# dist/vietype-mac-v<version>.dmg, and its line in dist/SHA256SUMS. It holds
# the same notarized dist/vietype.app as the release zip (copied with ditto,
# so its signature and stapled ticket stay as they are), an Applications
# link and huong-dan-mac.txt. The image itself is signed with the Developer
# ID, notarized, stapled and checked with Gatekeeper.
#
#   packaging/make-dmg.sh
#   VIETYPE_SIGN_IDENTITY="Developer ID Application: Name (TEAMID)"   pick one
#
# Order: build-app.sh, notarize.sh, make-release.sh, then this. It never
# rebuilds the app, so the binary's SHA-256 matches the zip's. Needs network
# and the notarytool keychain profile "vietype" (see packaging/notarize.sh).
set -euo pipefail
cd "$(dirname "$0")/.."
[ $# = 0 ] || { echo "usage: packaging/make-dmg.sh"; exit 2; }

VERSION=$(awk -F'"' '/^version = / && !s {print $2; s=1}' Cargo.toml)
DIST=dist
APP=$DIST/vietype.app
PROFILE=vietype
NAME=vietype-mac-v$VERSION.dmg
DMG=$DIST/$NAME
[ -d "$APP" ] || { echo "No $APP. Run packaging/build-app.sh first."; exit 1; }

no_dmg() { echo "FAIL $1"; echo "No disk image."; exit 1; }

PV=$(plutil -extract CFBundleShortVersionString raw "$APP/Contents/Info.plist")
[ "$PV" = "$VERSION" ] || no_dmg "the app is version $PV, Cargo.toml says $VERSION: build again"
codesign --verify --deep --strict "$APP" || no_dmg "the app's signature does not verify"
AUTH=$(codesign -dvv "$APP" 2>&1 | awk -F= '/^Authority=/ && !s {print $2; s=1}')
[[ "$AUTH" == "Developer ID Application:"* ]] || no_dmg "the app is not signed with a Developer ID (signature: ${AUTH:-ad-hoc}); see packaging/notarize.sh"
xcrun stapler validate -q "$APP" >/dev/null 2>&1 || no_dmg "no notarization ticket stapled to the app; run packaging/notarize.sh"
GK=$(spctl -a -vv -t exec "$APP" 2>&1 || true)
echo "$GK" | grep -q ': accepted' || no_dmg "Gatekeeper does not accept the app: $GK"
echo "$GK" | grep -q 'source=Notarized Developer ID' || no_dmg "Gatekeeper does not see the app as notarized: $GK"

# The image is signed with the identity that signed the app.
ID=${VIETYPE_SIGN_IDENTITY:-$AUTH}
security find-identity -v -p codesigning 2>/dev/null | grep -qF "\"$ID\"" \
    || no_dmg "no identity \"$ID\" in the keychain"
# Ask notarytool itself: the profile may live where `security` does not look.
if [ -z "${VIETYPE_SKIP_PROFILE_CHECK:-}" ] \
    && ! xcrun notarytool history --keychain-profile "$PROFILE" >/dev/null 2>&1; then
    no_dmg "no notarization credentials named \"$PROFILE\" in the keychain; packaging/notarize.sh prints the setup"
fi

TMP=$(mktemp -d)
MNT=""
cleanup() {
    [ -n "$MNT" ] && hdiutil detach -quiet "$MNT" 2>/dev/null || true
    rm -rf "$TMP"
}
trap cleanup EXIT
STAGE=$TMP/stage
mkdir "$STAGE"
ditto "$APP" "$STAGE/vietype.app"
ln -s /Applications "$STAGE/Applications"
[ -f docs/huong-dan-mac.txt ] && cp docs/huong-dan-mac.txt "$STAGE/huong-dan-mac.txt"

echo "== building $DMG"
rm -f "$DMG"
hdiutil create -volname "vietype $VERSION" -srcfolder "$STAGE" -ov -format UDZO \
    -imagekey zlib-level=9 "$DMG"

echo "== signing the image with \"$ID\""
codesign --force --timestamp --sign "$ID" "$DMG"
codesign --verify --verbose=1 "$DMG"

echo "== sending to Apple (this can take a few minutes)"
set +e
xcrun notarytool submit "$DMG" --keychain-profile "$PROFILE" --wait 2>&1 | tee "$TMP/submit.txt"
RC=${PIPESTATUS[0]}
set -e
SUB=$(sed -n 's/^ *id: \([0-9a-f-]*\)$/\1/p' "$TMP/submit.txt" | head -1)
if [ "$RC" != 0 ] || ! grep -q 'status: Accepted' "$TMP/submit.txt"; then
    echo
    echo "Notarization did not succeed."
    if [ -n "$SUB" ]; then
        echo "Apple's log of what is wrong:"
        echo "  xcrun notarytool log $SUB --keychain-profile $PROFILE"
    fi
    rm -f "$DMG"
    exit 1
fi

echo "== stapling the ticket to the image"
xcrun stapler staple "$DMG"
xcrun stapler validate "$DMG"

echo "== Gatekeeper (image)"
GKD=$(spctl -a -vv -t open --context context:primary-signature "$DMG" 2>&1 || true)
echo "$GKD"
echo "$GKD" | grep -q ': accepted' || no_dmg "Gatekeeper does not accept the image"
echo "$GKD" | grep -q 'source=Notarized Developer ID' || no_dmg "Gatekeeper does not see the image as notarized"

echo "== checking the mounted image"
MNT=$TMP/mnt
mkdir "$MNT"
hdiutil attach -nobrowse -readonly -quiet -mountpoint "$MNT" "$DMG"
[ -d "$MNT/vietype.app" ] || no_dmg "no vietype.app in the image"
[ -L "$MNT/Applications" ] && [ "$(readlink "$MNT/Applications")" = /Applications ] || no_dmg "no Applications link in the image"
codesign --verify --deep --strict "$MNT/vietype.app" || no_dmg "the app in the image does not verify"
GKM=$(spctl -a -vv -t exec "$MNT/vietype.app" 2>&1 || true)
echo "$GKM" | grep -q 'source=Notarized Developer ID' || no_dmg "Gatekeeper does not accept the app in the image: $GKM"
cmp -s "$MNT/vietype.app/Contents/MacOS/vietype" "$APP/Contents/MacOS/vietype" || no_dmg "the app in the image differs from $APP"
hdiutil detach -quiet "$MNT"
MNT=""

# One line per release file; a disk image made again replaces its line.
SUMS=$DIST/SHA256SUMS
LINE=$(cd "$DIST" && shasum -a 256 "$NAME")
touch "$SUMS"
grep -vF "  $NAME" "$SUMS" > "$SUMS.new" || true
printf '%s\n' "$LINE" >> "$SUMS.new"
mv "$SUMS.new" "$SUMS"
(cd "$DIST" && grep -F "  $NAME" SHA256SUMS | shasum -a 256 -c -)

echo "== wrote $DMG, $(stat -f %z "$DMG") bytes, notarization $SUB"
echo "   $LINE"
exit 0
