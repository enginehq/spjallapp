#!/bin/zsh
# Builds the Mac app for other people's Macs: Developer ID, notarized, stapled, with Sparkle in it,
# which brings new versions. The package lands in out/release, next to the source it was made of.
#
#   ASC_KEY_PATH=… ASC_KEY_ID=… ASC_ISSUER_ID=… scripts/distribute-mac.sh
#
# Those are an App Store Connect key. SIGNING_ENV can name a file that sets them. The certificate is
# the one in this Mac's keychain. Raise release/build-number for every release. SIGN_ONLY=1 stops
# before Apple is asked, for trying things.
set -euo pipefail
cd "${0:A:h}/.."
[[ -n "${SIGNING_ENV:-}" ]] && source "$SIGNING_ENV"
if [[ -z "${SIGN_ONLY:-}" ]]; then
  : "${ASC_KEY_PATH:?Set SIGNING_ENV}" "${ASC_KEY_ID:?Set SIGNING_ENV}" "${ASC_ISSUER_ID:?Set SIGNING_ENV}"
  notary=(--key "${ASC_KEY_PATH/#\~/$HOME}" --key-id "$ASC_KEY_ID" --issuer "$ASC_ISSUER_ID")
fi
identity="Developer ID Application: Engine ehf. (MY7DY8QYX5)"

# Goes into the app, and publishing asks for it.
revision=$(git rev-parse HEAD)
[[ -z "$(git status --porcelain)" ]] || { revision+=-changed; echo "Built from uncommitted source: this can't be published." >&2; }

sparkle=$(scripts/sparkle.sh)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1); build=$(<release/build-number)
out=out/release; app="$out/Spjallapp.app"; name="Spjallapp-$version-$build"
# macOS remembers every copy of an app it sees, and may open an old one.
trap '/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -u "$PWD/$app" >/dev/null 2>&1 || true' EXIT
mkdir -p "$out"
# Everybody types in the server that they were told of.
unset SPJALLAPP_SERVER
SPJALLAPP_OUT="$out" SPJALLAPP_SIGN=- scripts/app-mac.sh >/dev/null

if grep -aqE "$HOME|\.ts\.net" "$app/Contents/MacOS/Spjallapp"; then
  echo "Something of this Mac's or its network's is in the app." >&2; exit 1
fi
python3 -I scripts/licences.py "$app/Contents/Resources/licences.txt" mac "$sparkle/LICENSE"
add() { /usr/libexec/PlistBuddy -c "Add :$1 $2 $3" "$app/Contents/Info.plist" }
# Installed apps only take new versions from this address, signed with this key. Never change either.
add SUFeedURL string https://spjall.app/mac/appcast.xml
add SUPublicEDKey string "$(<release/update-key.pub)"
add SUEnableAutomaticChecks bool true
add SUScheduledCheckInterval integer 86400
add SUVerifyUpdateBeforeExtraction bool true
add SpjallappSourceRevision string "$revision"

framework="$app/Contents/Frameworks/Sparkle.framework"
mkdir -p "$app/Contents/Frameworks"
ditto "$sparkle/Sparkle.xcframework/macos-arm64_x86_64/Sparkle.framework" "$framework"
# What only apps in a sandbox need, which this one is not in, and what only compilers do.
for part in XPCServices Headers PrivateHeaders Modules; do
  rm -rf "${framework:?}/Versions/B/${part:?}" "${framework:?}/${part:?}"
done
# From the inside out.
for part in "$framework/Versions/B/Autoupdate" "$framework/Versions/B/Updater.app" "$framework"; do
  codesign --force --sign "$identity" --options runtime --timestamp "$part"
done
codesign --force --sign "$identity" --options runtime --timestamp --entitlements scripts/spjallapp.entitlements "$app"
codesign --verify --deep --strict "$app"
[[ -z "${SIGN_ONLY:-}" ]] || { echo "Signed, not notarized: $app"; exit 0; }

ditto -c -k --sequesterRsrc --keepParent "$app" "$out/notary.zip"
xcrun notarytool submit "$out/notary.zip" "${notary[@]}" --wait --timeout 30m --output-format json > "$out/notary.json" || true
if [[ "$(plutil -extract status raw "$out/notary.json" 2>/dev/null)" != Accepted ]]; then
  cat "$out/notary.json" >&2
  xcrun notarytool log "$(plutil -extract id raw "$out/notary.json")" "${notary[@]}" >&2 || true
  exit 1
fi
rm out/release/notary.zip
xcrun stapler staple -q "$app"
spctl --assess --type execute "$app"

ditto -c -k --sequesterRsrc --keepParent "$app" "$out/$name-macOS.zip"
# The licence of matrix-rust-rtc, and our own, give whoever gets the app a right to its source.
git archive --format=tar.gz --prefix="$name/" -o "$out/$name-source.tar.gz" HEAD
echo "Package: $out/$name-macOS.zip"
