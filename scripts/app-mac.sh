#!/bin/sh
# Builds out/Spjalla.app. macOS gives the camera, microphone and screen only to an app that says
# why it wants them, and remembers the answer only while the app's signature stays the same.
# SPJALLA_SIGN picks the certificate; without one the app asks again after every build.
set -eu
cd "$(dirname "$0")/.."
cargo build --release -p spjalla-spike
app=out/Spjalla.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp target/release/spjalla-spike "$app/Contents/MacOS/Spjalla"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>local.spjalla.spike</string>
  <key>CFBundleName</key><string>Spjalla</string>
  <key>CFBundleExecutable</key><string>Spjalla</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.0.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSCameraUsageDescription</key><string>So that the others in the call see you.</string>
  <key>NSMicrophoneUsageDescription</key><string>So that the others in the call hear you.</string>
</dict></plist>
PLIST
sign=${SPJALLA_SIGN:-$(security find-identity -v -p codesigning | awk '/Apple Development/ {print $2; exit}')}
told=$(codesign --force --sign "${sign:--}" "$app" 2>&1) || { echo "$told" >&2; exit 1; }
echo "$PWD/$app"
