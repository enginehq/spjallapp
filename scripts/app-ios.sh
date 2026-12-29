#!/bin/sh
# Builds Spjalla for the iPhone and says where it put it.
# `app-ios.sh` makes out/ios-sim/Spjalla.app for the simulator:
#   xcrun simctl install DEVICE out/ios-sim/Spjalla.app
# `app-ios.sh device` makes out/ios/Spjalla.app for a real phone, which takes only signed apps:
#   SPJALLA_SIGN     the certificate, as `security find-identity -v -p codesigning` names it
#   SPJALLA_PROFILE  the .mobileprovision from Apple's developer site
#   xcrun devicectl device install app --device DEVICE out/ios/Spjalla.app
# SPJALLA_ID is for a profile that is of another app id than ours.
# PROFILE=debug builds quicker, for trying things.
set -eu
cd "$(dirname "$0")/.."
id=${SPJALLA_ID:-is.spjalla.Spjalla}
profile=${PROFILE:-release}
case ${1:-sim} in
  sim) target=aarch64-apple-ios-sim out=out/ios-sim platform=iphonesimulator system=iPhoneSimulator ;;
  device) target=aarch64-apple-ios out=out/ios platform=iphoneos system=iPhoneOS ;;
  *) echo "app-ios.sh [sim|device]" >&2; exit 2 ;;
esac
if [ "$target" = aarch64-apple-ios ] && [ -z "${SPJALLA_SIGN:-}" -o -z "${SPJALLA_PROFILE:-}" ]; then
  echo "a real phone needs SPJALLA_SIGN and SPJALLA_PROFILE" >&2
  exit 2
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
if [ "$platform" = iphonesimulator ]; then
  # Without an id of its own an app has no Keychain. A phone takes it from the signature, a
  # simulator from the program itself.
  mkdir -p "$CARGO_TARGET_DIR"
  rights=$(cd "$CARGO_TARGET_DIR" && pwd)/simulator.plist
  cat > "$rights" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>application-identifier</key><string>SIMULATOR0.$id</string>
</dict></plist>
EOF
  set -- "$@" -- -C "link-arg=-Wl,-sectcreate,__TEXT,__entitlements,$rights"
fi
cargo rustc --config "$quiet" -j "${JOBS:-5}" -p spjalla --bin spjalla --target "$target" "$@"

app=$out/Spjalla.app
rm -rf "$app"
mkdir -p "$app/en.lproj" "$app/is.lproj"
cp "$CARGO_TARGET_DIR/$target/$profile/spjalla" "$app/Spjalla"
# What a phone needs to say where it crashed stays in target.
told=$(strip -S -x "$app/Spjalla" 2>&1) || { echo "$told" >&2; exit 1; }
if [ "$profile" = release ] && grep -qaF "$HOME/" "$app/Spjalla"; then
  echo "places on this computer are in the app" >&2
  exit 1
fi

# An iPhone's icon fills its square, without room around it or anything to see through: phone.png is
# icon.svg from 100 to 924, with the corners filled. Only the App Store needs more than these.
for size in 120 180 152 167; do
  case $size in
    120) name='AppIcon60x60@2x' ;;
    180) name='AppIcon60x60@3x' ;;
    152) name='AppIcon76x76@2x~ipad' ;;
    167) name='AppIcon83.5x83.5@2x~ipad' ;;
  esac
  sips -z $size $size crates/app/icon/phone.png --out "$app/$name.png" >/dev/null
done

sdk=$(xcrun --sdk "$platform" --show-sdk-version)
cat > "$app/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>$id</string>
  <key>CFBundleName</key><string>Spjalla</string>
  <key>CFBundleDisplayName</key><string>Spjalla</string>
  <key>CFBundleExecutable</key><string>Spjalla</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleShortVersionString</key><string>0.0.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>CFBundleSupportedPlatforms</key><array><string>$system</string></array>
  <key>DTPlatformName</key><string>$platform</string>
  <key>DTSDKName</key><string>$platform$sdk</string>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleLocalizations</key><array><string>en</string><string>is</string></array>
  <key>CFBundleIcons</key><dict><key>CFBundlePrimaryIcon</key><dict>
    <key>CFBundleIconFiles</key><array><string>AppIcon60x60</string></array>
  </dict></dict>
  <key>CFBundleIcons~ipad</key><dict><key>CFBundlePrimaryIcon</key><dict>
    <key>CFBundleIconFiles</key><array>
      <string>AppIcon60x60</string><string>AppIcon76x76</string><string>AppIcon83.5x83.5</string>
    </array>
  </dict></dict>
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
  <!-- A call goes on when somebody looks at another app. -->
  <key>UIBackgroundModes</key><array><string>audio</string></array>
  <key>NSCameraUsageDescription</key><string>So that the others in the call see you.</string>
  <key>NSMicrophoneUsageDescription</key><string>So that the others in the call hear you.</string>
</dict></plist>
PLIST
cat > "$app/is.lproj/InfoPlist.strings" <<'STRINGS'
"NSCameraUsageDescription" = "Svo að hin í símtalinu sjái þig.";
"NSMicrophoneUsageDescription" = "Svo að hin í símtalinu heyri í þér.";
STRINGS
cat > "$app/en.lproj/InfoPlist.strings" <<'STRINGS'
"NSCameraUsageDescription" = "So that the others in the call see you.";
"NSMicrophoneUsageDescription" = "So that the others in the call hear you.";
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
plutil -lint "$app/Info.plist" "$app/PrivacyInfo.xcprivacy" "$app"/*.lproj/* >/dev/null

if [ "$platform" = iphoneos ]; then
  cp "$SPJALLA_PROFILE" "$app/embedded.mobileprovision"
  said=$(mktemp)
  rights=$(mktemp)
  trap 'rm -f "$said" "$rights"' EXIT
  security cms -D -i "$SPJALLA_PROFILE" -o "$said"
  of() { plutil -extract "$1" raw -o - "$said"; }
  whose=$(of ApplicationIdentifierPrefix.0).$id
  team=$(of TeamIdentifier.0)
  # Whether somebody may look into it while it runs: only in one for trying things.
  look=$(of Entitlements.get-task-allow)
  # A profile may be for many apps, with a star, but an app has one name.
  allowed=$(of Entitlements.application-identifier)
  case $whose in
    $allowed) ;;
    *) echo "the profile is for $allowed and not for $whose: set SPJALLA_ID" >&2; exit 1 ;;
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
  plutil -lint "$rights" >/dev/null
  set -- --sign "$SPJALLA_SIGN" --entitlements "$rights"
else
  set -- --sign - --timestamp=none
fi
told=$(codesign --force "$@" "$app" 2>&1) || { echo "$told" >&2; exit 1; }
codesign --verify --strict "$app"
echo "$app"
