#!/bin/sh
# Builds the app for the iPhone and sends it to TestFlight. The app has to be there already: only a
# person can make it, at https://appstoreconnect.apple.com/apps.
#   SPJALLAPP_SIGN     the certificate for the App Store ("Apple Distribution: ...")
#   SPJALLAPP_PROFILE  a profile for the App Store, of our app and that certificate
#   SPJALLAPP_NOTICE_PROFILE   the same of app.spjall.notice, see app-ios.sh
#   ASC_KEY_PATH, ASC_KEY_ID, ASC_ISSUER_ID   the key for App Store Connect
# `testflight.sh check` only asks Apple whether the app would be taken.
set -eu
cd "$(dirname "$0")/.."
: "${SPJALLAPP_SIGN:?}" "${SPJALLAPP_PROFILE:?}" "${SPJALLAPP_NOTICE_PROFILE:?}" "${ASC_KEY_PATH:?}" "${ASC_KEY_ID:?}" "${ASC_ISSUER_ID:?}"
# What is set for trying things has no place in what others get.
unset SPJALLAPP_SERVER SPJALLAPP_ID PROFILE
app=$(scripts/app-ios.sh device | tail -1)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/Payload"
cp -R "$app" "$work/Payload/"
ipa=out/ios/Spjallapp.ipa
rm -f "$ipa"
(cd "$work" && zip -qry app.ipa Payload)
mv "$work/app.ipa" "$ipa"
case ${1:-send} in
  check) what=--validate-app ;;
  send) what=--upload-app ;;
  *) echo "testflight.sh [check]" >&2; exit 2 ;;
esac
API_PRIVATE_KEYS_DIR=$(dirname "$ASC_KEY_PATH") xcrun altool "$what" -f "$ipa" -t ios \
  --apiKey "$ASC_KEY_ID" --apiIssuer "$ASC_ISSUER_ID"
