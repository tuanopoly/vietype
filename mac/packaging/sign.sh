#!/bin/bash
# Signs vietype.app. With a "Developer ID Application" identity in the
# keychain: hardened runtime and a secure timestamp (needs network), ready
# for packaging/notarize.sh. Without one: ad-hoc, with a warning. An ad-hoc
# app runs on this Mac but not on a friend's Mac without a right-click >
# Open, and each new build asks for Accessibility again.
#
#   packaging/sign.sh [path/to/vietype.app]
#   VIETYPE_SIGN_IDENTITY="Developer ID Application: Name (TEAMID)"   pick one
#
# vietype needs no entitlements: the event tap, Accessibility, the login
# item and the curl child for the update check all work under the hardened
# runtime as they are.
set -euo pipefail
cd "$(dirname "$0")/.."
APP=${1:-dist/vietype.app}
[ -d "$APP" ] || { echo "No $APP. Run packaging/build-app.sh first."; exit 1; }

ID=${VIETYPE_SIGN_IDENTITY:-}
if [ -z "$ID" ]; then
    ID=$(security find-identity -v -p codesigning 2>/dev/null \
        | sed -n 's/^ *[0-9]*) [0-9A-F]* "\(Developer ID Application: .*\)"$/\1/p' | head -1)
fi

if [ -n "$ID" ]; then
    echo "== signing with \"$ID\" (hardened runtime, timestamp)"
    codesign --force --options runtime --timestamp --sign "$ID" "$APP"
    STATE="Developer ID ($ID)"
else
    echo
    echo "warning: no \"Developer ID Application\" identity in the keychain."
    echo "warning: signing ad-hoc. This build is for this Mac only: it cannot be"
    echo "warning: notarized, Gatekeeper on another Mac will block it, and macOS"
    echo "warning: asks for Accessibility again after every build."
    echo "warning: packaging/notarize.sh prints the one-time steps."
    echo
    codesign --force --sign - "$APP"
    STATE="ad-hoc"
fi

codesign --verify --deep --strict --verbose=1 "$APP"
echo "== signed: $STATE"
codesign -dv "$APP" 2>&1 | grep -E '^(Identifier|Format|CodeDirectory|Signature|Authority|TeamIdentifier|Timestamp|Runtime)' | sed 's/^/   /'
