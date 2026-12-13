#!/bin/bash
# Notarizes a Developer ID signed vietype.app with Apple, staples the ticket
# to it and checks it with Gatekeeper. Needs network and the one-time setup
# below; it prints that setup when something is missing. It never asks for
# a password: notarytool reads the credentials that
# `xcrun notarytool store-credentials vietype` put in the login keychain.
#
#   packaging/notarize.sh [path/to/vietype.app]
#
# Then: packaging/make-release.sh
set -euo pipefail
cd "$(dirname "$0")/.."
APP=${1:-dist/vietype.app}
PROFILE=vietype

setup_identity() {
    cat <<'EOF'
One-time setup, part 1: a Developer ID certificate.
  1. Join the Apple Developer Program with your Apple Account
     (developer.apple.com/programs, paid yearly). Only the account holder
     can create a Developer ID certificate.
  2. Open Xcode > Settings > Accounts. Add your Apple Account, pick the
     team, click "Manage Certificates...", click "+" and choose
     "Developer ID Application".
  3. Check that this lists "Developer ID Application: <name> (<TEAMID>)":
       security find-identity -v -p codesigning
  4. Build and sign again: packaging/build-app.sh
EOF
}

setup_profile() {
    cat <<'EOF'
One-time setup, part 2: notarization credentials in the keychain.
  1. At account.apple.com > Sign-In and Security > App-Specific Passwords,
     create a password named "vietype notarization".
  2. Run this in Terminal (it asks for that password and keeps it in your
     login keychain; nothing goes into a file or into this script):
       xcrun notarytool store-credentials vietype --apple-id <your Apple Account email> --team-id <TEAMID>
     <TEAMID> is the 10 characters in brackets in the certificate name.
  3. Run packaging/notarize.sh again.
If you stored the credentials already and this check is wrong, run with
VIETYPE_SKIP_PROFILE_CHECK=1.
EOF
}

[ -d "$APP" ] || { echo "No $APP. Run packaging/build-app.sh first."; exit 1; }

CS=$(codesign -dvv "$APP" 2>&1 || true)
AUTH=$(printf '%s\n' "$CS" | awk -F= '/^Authority=/{print $2; exit}')
if [[ "$AUTH" != "Developer ID Application:"* ]]; then
    echo "$APP is not signed with a Developer ID (signature: ${AUTH:-ad-hoc}). Apple notarizes only Developer ID apps."
    echo
    setup_identity
    if ! security find-generic-password -s com.apple.gke.notary.tool \
        -a "com.apple.gke.notary.tool.saved-creds.$PROFILE" >/dev/null 2>&1; then
        echo
        setup_profile
    fi
    exit 2
fi
[[ "$CS" == *"flags="*"runtime"* ]] || { echo "$APP has no hardened runtime. Sign it with packaging/sign.sh."; exit 2; }

if [ -z "${VIETYPE_SKIP_PROFILE_CHECK:-}" ] && ! security find-generic-password -s com.apple.gke.notary.tool \
    -a "com.apple.gke.notary.tool.saved-creds.$PROFILE" >/dev/null 2>&1; then
    echo "No notarization credentials named \"$PROFILE\" in the keychain."
    echo
    setup_profile
    exit 2
fi

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
ZIP=$TMP/vietype-notarize.zip
ditto -c -k --keepParent "$APP" "$ZIP"

echo "== sending to Apple (this can take a few minutes)"
set +e
xcrun notarytool submit "$ZIP" --keychain-profile "$PROFILE" --wait 2>&1 | tee "$TMP/submit.txt"
RC=${PIPESTATUS[0]}
set -e
ID=$(sed -n 's/^ *id: \([0-9a-f-]*\)$/\1/p' "$TMP/submit.txt" | head -1)
if [ "$RC" != 0 ] || ! grep -q 'status: Accepted' "$TMP/submit.txt"; then
    echo
    echo "Notarization did not succeed."
    if [ -n "$ID" ]; then
        echo "Apple's log of what is wrong:"
        echo "  xcrun notarytool log $ID --keychain-profile $PROFILE"
    fi
    if grep -qiE 'keychain|profile|credential|401|unauthor' "$TMP/submit.txt"; then
        echo
        setup_profile
    fi
    exit 1
fi

echo "== stapling the ticket to the app"
xcrun stapler staple "$APP"
xcrun stapler validate "$APP"

echo "== Gatekeeper"
spctl -a -vv -t exec "$APP"
echo "== notarized: $APP. Next: packaging/make-release.sh"
