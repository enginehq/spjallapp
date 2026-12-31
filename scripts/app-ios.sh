#!/bin/sh
# Builds Spjallapp for the iPhone and says where it put it.
# `app-ios.sh` makes out/ios-sim/Spjallapp.app for the simulator:
#   xcrun simctl install DEVICE out/ios-sim/Spjallapp.app
# `app-ios.sh device` makes out/ios/Spjallapp.app for a real phone, which takes only signed apps:
#   SPJALLAPP_SIGN     the certificate, as `security find-identity -v -p codesigning` names it
#   SPJALLAPP_PROFILE  the .mobileprovision from Apple's developer site
#   SPJALLAPP_NOTICE_PROFILE  the one for app.spjall.notice, the part that writes the words into
#                      notices. Both have to be in the App Group group.app.spjall. Without it notices
#                      only say that there is a message.
#   xcrun devicectl device install app --device DEVICE out/ios/Spjallapp.app
# SPJALLAPP_ID is for a profile that is of another app id than ours.
# PROFILE=debug builds quicker, for trying things.
set -eu
cd "$(dirname "$0")/.."
id=${SPJALLAPP_ID:-app.spjall}
group=group.app.spjall
profile=${PROFILE:-release}
case ${1:-sim} in
  sim) target=aarch64-apple-ios-sim out=out/ios-sim platform=iphonesimulator system=iPhoneSimulator ;;
  device) target=aarch64-apple-ios out=out/ios platform=iphoneos system=iPhoneOS ;;
  *) echo "app-ios.sh [sim|device]" >&2; exit 2 ;;
esac
if [ "$target" = aarch64-apple-ios ] && [ -z "${SPJALLAPP_SIGN:-}" -o -z "${SPJALLAPP_PROFILE:-}" ]; then
  echo "a real phone needs SPJALLAPP_SIGN and SPJALLAPP_PROFILE" >&2
  exit 2
fi
if [ "$target" = aarch64-apple-ios ]; then
  said=$(mktemp)
  rights=$(mktemp)
  notice_rights=$(mktemp)
  trap 'rm -f "$said" "$rights" "$notice_rights"' EXIT
  security cms -D -i "$SPJALLAPP_PROFILE" -o "$said"
  of() { plutil -extract "$1" raw -o - "$said"; }
  # Which of Apple's two servers can wake the app. Only a build for trying things uses the other one.
  wakes=$(of Entitlements.aps-environment 2>/dev/null) || wakes=
  unset SPJALLAPP_TRYING
  if [ "$wakes" = development ]; then export SPJALLAPP_TRYING=1; fi
fi
# As MinimumOSVersion below says. The camera is turned upright with something new in it.
export IPHONEOS_DEPLOYMENT_TARGET=17.0
# Apart from the builds for this Mac, which would otherwise be thrown away each time.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target/phone}"
# So that the name of whoever built it is not in it, as the place of every source file.
quiet="target.'cfg(all())'.rustflags=['--remap-path-prefix=$HOME=~']"
under=$(echo "$target" | tr - _)
export "CFLAGS_$under=-ffile-prefix-map=$HOME=~" "CXXFLAGS_$under=-ffile-prefix-map=$HOME=~"
if [ "$profile" = release ]; then set -- --release; else set --; fi
unset SPJALLAPP_RIGHTS SPJALLAPP_NOTICE_RIGHTS
if [ "$platform" = iphonesimulator ]; then
  # Without an id of its own an app has no Keychain. A phone takes it from the signature, a
  # simulator from the program itself.
  mkdir -p "$CARGO_TARGET_DIR"
  there=$(cd "$CARGO_TARGET_DIR" && pwd)
  export SPJALLAPP_RIGHTS="$there/simulator.plist" SPJALLAPP_NOTICE_RIGHTS="$there/notice.plist"
  cat > "$SPJALLAPP_RIGHTS" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>application-identifier</key><string>SIMULATOR0.$id</string>
  <key>aps-environment</key><string>development</string>
  <key>com.apple.security.application-groups</key><array><string>$group</string></array>
</dict></plist>
EOF
  # It reads what the app has in the Keychain.
  cat > "$SPJALLAPP_NOTICE_RIGHTS" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>application-identifier</key><string>SIMULATOR0.$id.notice</string>
  <key>keychain-access-groups</key><array><string>SIMULATOR0.$id</string></array>
  <key>com.apple.security.application-groups</key><array><string>$group</string></array>
</dict></plist>
EOF
fi
# Together, or what both of them need would be built twice.
cargo build --config "$quiet" -j "${JOBS:-5}" -p spjallapp -p spjallapp-notice --bins \
  --target "$target" "$@"

app=$out/Spjallapp.app
rm -rf "$app"
mkdir -p "$app/en.lproj"
cp "$CARGO_TARGET_DIR/$target/$profile/spjallapp" "$app/Spjallapp"
notice=
if [ "$platform" = iphonesimulator ] || [ -n "${SPJALLAPP_NOTICE_PROFILE:-}" ]; then
  notice=$app/PlugIns/Notice.appex
  mkdir -p "$notice"
  cp "$CARGO_TARGET_DIR/$target/$profile/spjallapp-notice" "$notice/Notice"
else
  echo "without SPJALLAPP_NOTICE_PROFILE notices will not say what a message says" >&2
fi
# What a phone needs to say where it crashed stays in target.
for program in "$app/Spjallapp" ${notice:+"$notice/Notice"}; do
  told=$(strip -S -x "$program" 2>&1) || { echo "$told" >&2; exit 1; }
  if [ "$profile" = release ] && grep -qaF "$HOME/" "$program"; then
    echo "places on this computer are in the app" >&2
    exit 1
  fi
done

# An iPhone's icon fills its square, without room around it or anything to see through: phone.png is
# icon.svg from 100 to 924, with the corners filled. Apple's tool makes every size of it, and the
# list of them, which is where the App Store looks.
icons=$CARGO_TARGET_DIR/icons
rm -rf "$icons"
mkdir -p "$icons/All.xcassets/AppIcon.appiconset"
cp crates/app/icon/phone.png "$icons/All.xcassets/AppIcon.appiconset/"
cat > "$icons/All.xcassets/AppIcon.appiconset/Contents.json" <<'JSON'
{ "images": [{ "filename": "phone.png", "idiom": "universal", "platform": "ios", "size": "1024x1024" }],
  "info": { "author": "xcode", "version": 1 } }
JSON
# With whole paths: a part of the tool stays behind, and looks where whoever used it first was.
full=$(cd "$icons" && pwd)
xcrun actool "$full/All.xcassets" --compile "$PWD/$app" --platform "$platform" --app-icon AppIcon \
  --minimum-deployment-target "$IPHONEOS_DEPLOYMENT_TARGET" --target-device iphone \
  --target-device ipad --output-partial-info-plist "$full/icons.plist" > "$icons/told.txt" ||
  { cat "$icons/told.txt" >&2; exit 1; }

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# Apple takes every number once.
build=${BUILD:-$(date -u +%Y%m%d.%H%M)}
# With what it was made: the App Store wants to know.
sdk=$(xcrun --sdk "$platform" --show-sdk-version)
sdk_build=$(xcrun --sdk "$platform" --show-sdk-build-version)
xcode=$(xcodebuild -version | awk 'NR == 1 { split($2, n, "."); printf "%02d%d%d", n[1], n[2], n[3] }')
xcode_build=$(xcodebuild -version | awk 'NR == 2 { print $3 }')
# ITSAppUsesNonExemptEncryption is false as Apple wants no papers for what we have: published
# encryption only, in an app that is not in the App Store in France. In France it wants a declaration.
cat > "$app/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>$id</string>
  <key>CFBundleName</key><string>Spjallapp</string>
  <key>CFBundleDisplayName</key><string>Spjallapp</string>
  <key>CFBundleExecutable</key><string>Spjallapp</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$build</string>
  <key>CFBundleSupportedPlatforms</key><array><string>$system</string></array>
  <key>DTPlatformName</key><string>$platform</string>
  <key>DTSDKName</key><string>$platform$sdk</string>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleLocalizations</key><array><string>en</string></array>
  <key>DTPlatformVersion</key><string>$sdk</string>
  <key>DTPlatformBuild</key><string>$sdk_build</string>
  <key>DTSDKBuild</key><string>$sdk_build</string>
  <key>DTXcode</key><string>$xcode</string>
  <key>DTXcodeBuild</key><string>$xcode_build</string>
  <key>DTCompiler</key><string>com.apple.compilers.llvm.clang.1_0</string>
  <key>BuildMachineOSBuild</key><string>$(sw_vers -buildVersion)</string>
  <key>ITSAppUsesNonExemptEncryption</key><false/>
  <key>LSRequiresIPhoneOS</key><true/>
  <key>MinimumOSVersion</key><string>$IPHONEOS_DEPLOYMENT_TARGET</string>
  <key>UIDeviceFamily</key><array><integer>1</integer><integer>2</integer></array>
  <key>UIRequiredDeviceCapabilities</key><array><string>arm64</string><string>metal</string></array>
  <!-- Without it a phone that could draw 120 pictures a second draws 60. -->
  <key>CADisableMinimumFrameDurationOnPhone</key><true/>
  <key>UIApplicationSupportsIndirectInputEvents</key><true/>
  <key>UILaunchScreen</key><dict/>
  <key>UIApplicationSceneManifest</key><dict>
    <key>UIApplicationSupportsMultipleScenes</key><false/>
    <key>UISceneConfigurations</key><dict>
      <key>UIWindowSceneSessionRoleApplication</key><array><dict>
        <key>UISceneConfigurationName</key><string>Default Configuration</string>
        <key>UISceneDelegateClassName</key><string>RuneIosSceneDelegate</string>
      </dict></array>
    </dict>
  </dict>
  <key>UISupportedInterfaceOrientations</key><array>
    <string>UIInterfaceOrientationPortrait</string>
    <string>UIInterfaceOrientationLandscapeLeft</string>
    <string>UIInterfaceOrientationLandscapeRight</string>
  </array>
  <key>UISupportedInterfaceOrientations~ipad</key><array>
    <string>UIInterfaceOrientationPortrait</string>
    <string>UIInterfaceOrientationPortraitUpsideDown</string>
    <string>UIInterfaceOrientationLandscapeLeft</string>
    <string>UIInterfaceOrientationLandscapeRight</string>
  </array>
  <!-- A call goes on when somebody looks at another app, and wakes this one. -->
  <key>UIBackgroundModes</key><array><string>audio</string><string>voip</string></array>
  <key>NSPhotoLibraryAddUsageDescription</key><string>To save photos and videos that you were sent.</string>
  <key>NSCameraUsageDescription</key><string>So that the others in a call see you, and to send photos and videos.</string>
  <key>NSMicrophoneUsageDescription</key><string>So that the others in a call hear you, and for the sound of videos that you send.</string>
  <key>NSFaceIDUsageDescription</key><string>So that only you can open your chats.</string>
</dict></plist>
PLIST
cat > "$app/en.lproj/InfoPlist.strings" <<'STRINGS'
"NSPhotoLibraryAddUsageDescription" = "To save photos and videos that you were sent.";
"NSCameraUsageDescription" = "So that the others in a call see you, and to send photos and videos.";
"NSMicrophoneUsageDescription" = "So that the others in a call hear you, and for the sound of videos that you send.";
"NSFaceIDUsageDescription" = "So that only you can open your chats.";
STRINGS
# Apple asks why an app looks at the times of files and at how long the phone has run. Nobody is
# followed.
cat > "$app/PrivacyInfo.xcprivacy" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>NSPrivacyTracking</key><false/>
  <key>NSPrivacyTrackingDomains</key><array/>
  <key>NSPrivacyCollectedDataTypes</key><array/>
  <key>NSPrivacyAccessedAPITypes</key><array>
    <dict>
      <key>NSPrivacyAccessedAPIType</key><string>NSPrivacyAccessedAPICategoryFileTimestamp</string>
      <key>NSPrivacyAccessedAPITypeReasons</key><array><string>C617.1</string></array>
    </dict>
    <dict>
      <key>NSPrivacyAccessedAPIType</key><string>NSPrivacyAccessedAPICategorySystemBootTime</string>
      <key>NSPrivacyAccessedAPITypeReasons</key><array><string>35F9.1</string></array>
    </dict>
  </array>
</dict></plist>
PLIST
if [ -n "$notice" ]; then
  cp "$app/PrivacyInfo.xcprivacy" "$notice/"
  cp "$app/Info.plist" "$notice/Info.plist"
  # The same as the app, but for what it is.
  for key in LSRequiresIPhoneOS CADisableMinimumFrameDurationOnPhone \
    UIApplicationSupportsIndirectInputEvents UILaunchScreen UIApplicationSceneManifest \
    UISupportedInterfaceOrientations UISupportedInterfaceOrientations~ipad UIBackgroundModes \
    NSCameraUsageDescription NSMicrophoneUsageDescription NSFaceIDUsageDescription; do
    plutil -remove "$key" "$notice/Info.plist"
  done
  plutil -replace CFBundleIdentifier -string "$id.notice" "$notice/Info.plist"
  plutil -replace CFBundleExecutable -string Notice "$notice/Info.plist"
  plutil -replace CFBundleName -string Notice "$notice/Info.plist"
  plutil -replace CFBundlePackageType -string 'XPC!' "$notice/Info.plist"
  plutil -insert NSExtension -json '{
    "NSExtensionPointIdentifier": "com.apple.usernotifications.service",
    "NSExtensionPrincipalClass": "SpjallappNotice"
  }' "$notice/Info.plist"
  plutil -lint "$notice/Info.plist" >/dev/null
fi
/usr/libexec/PlistBuddy -c "Merge $icons/icons.plist" "$app/Info.plist" >/dev/null
plutil -lint "$app/Info.plist" "$app/PrivacyInfo.xcprivacy" "$app"/*.lproj/* >/dev/null

if [ "$platform" = iphoneos ]; then
  cp "$SPJALLAPP_PROFILE" "$app/embedded.mobileprovision"
  whose=$(of ApplicationIdentifierPrefix.0).$id
  team=$(of TeamIdentifier.0)
  # Whether somebody may look into it while it runs: only in one for trying things.
  look=$(of Entitlements.get-task-allow)
  # A profile may be for many apps, with a star, but an app has one name.
  allowed=$(of Entitlements.application-identifier)
  case $whose in
    $allowed) ;;
    *) echo "the profile is for $allowed and not for $whose: set SPJALLAPP_ID" >&2; exit 1 ;;
  esac
  cat > "$rights" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>application-identifier</key><string>$whose</string>
  <key>com.apple.developer.team-identifier</key><string>$team</string>
  <key>keychain-access-groups</key><array><string>$whose</string></array>
  <key>get-task-allow</key><$look/>
</dict></plist>
EOF
  # For TestFlight, which only a profile for the App Store allows.
  if [ "$(of Entitlements.beta-reports-active 2>/dev/null)" = true ]; then
    plutil -insert beta-reports-active -bool true "$rights"
  fi
  if [ -n "$wakes" ]; then
    plutil -insert aps-environment -string "$wakes" "$rights"
  else
    echo "the profile is without Push Notifications: calls will not ring while the app is closed" >&2
  fi
  in_group() { of Entitlements.com\\.apple\\.security\\.application-groups.0 2>/dev/null; }
  if [ -n "$notice" ]; then
    # What the two share is of no use to one alone.
    [ "$(in_group)" = "$group" ] || { echo "the app's profile is not in $group" >&2; exit 1; }
    plutil -insert 'com\.apple\.security\.application-groups' -json "[\"$group\"]" "$rights"
    cp "$SPJALLAPP_NOTICE_PROFILE" "$notice/embedded.mobileprovision"
    security cms -D -i "$SPJALLAPP_NOTICE_PROFILE" -o "$said"
    [ "$(in_group)" = "$group" ] || { echo "the notices' profile is not in $group" >&2; exit 1; }
    allowed=$(of Entitlements.application-identifier)
    case $whose.notice in
      $allowed) ;;
      *) echo "the profile is for $allowed and not for $whose.notice" >&2; exit 1 ;;
    esac
    # It reads what the app has in the Keychain, and is woken by nobody.
    cp "$rights" "$notice_rights"
    plutil -replace application-identifier -string "$whose.notice" "$notice_rights"
    if [ -n "$wakes" ]; then plutil -remove aps-environment "$notice_rights"; fi
  fi
  plutil -lint "$rights" >/dev/null
fi
# What is inside first.
sign() {
  if [ "$platform" = iphoneos ]; then
    set -- --sign "$SPJALLAPP_SIGN" --entitlements "$2" "$1"
  else
    set -- --sign - --timestamp=none "$1"
  fi
  told=$(codesign --force "$@" 2>&1) || { echo "$told" >&2; exit 1; }
}
if [ -n "$notice" ]; then sign "$notice" "${notice_rights:-}"; fi
sign "$app" "${rights:-}"
codesign --verify --strict --deep "$app"
echo "$app"
