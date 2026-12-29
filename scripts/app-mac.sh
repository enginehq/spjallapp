#!/bin/sh
# Builds out/spjalla.app. macOS gives the camera, microphone and screen only to an app that says
# why it wants them, and remembers the answer only while the app's signature stays the same.
# SPJALLA_SIGN picks the certificate; without one the app asks again after every build.
# `app-mac.sh spjalla-spike` builds the first try instead, for camera-test.sh.
set -eu
cd "$(dirname "$0")/.."
package=${1:-spjalla}
# As LSMinimumSystemVersion below says.
export MACOSX_DEPLOYMENT_TARGET=14.0
# So that the name of whoever built it is not in it, as the place of every source file.
quiet="target.'cfg(all())'.rustflags=['--remap-path-prefix=$HOME=~']"
cargo build --config "$quiet" --release -p "$package"
app="out/$package.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp crates/app/icon/icon.icns "$app/Contents/Resources/"
# What is for finding faults only makes it larger.
strip -S -x -o "$app/Contents/MacOS/Spjalla" "target/release/$package" 2>/dev/null
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>local.$package</string>
  <key>CFBundleName</key><string>Spjalla</string>
  <key>CFBundleExecutable</key><string>Spjalla</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.0.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleLocalizations</key><array><string>en</string><string>is</string></array>
  <key>LSApplicationCategoryType</key><string>public.app-category.social-networking</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSCameraUsageDescription</key><string>So that the others in the call see you.</string>
  <key>NSMicrophoneUsageDescription</key><string>So that the others in the call hear you.</string>
</dict></plist>
PLIST
sign=${SPJALLA_SIGN:-$(security find-identity -v -p codesigning | awk '/Apple Development/ {print $2; exit}')}
told=$(codesign --force --sign "${sign:--}" "$app" 2>&1) || { echo "$told" >&2; exit 1; }
echo "$PWD/$app"
