#!/bin/sh
# Builds out/Spjallapp.app. macOS gives the camera, microphone and screen only to an app that says
# why it wants them, and remembers the answer only while the app's signature stays the same.
# SPJALLAPP_SIGN picks the certificate; without one the app asks again after every build.
# SPJALLAPP_OUT is another folder than out, as distribute-mac.sh wants.
# `app-mac.sh spjallapp-spike` builds the first try instead, for camera-test.sh.
set -eu
cd "$(dirname "$0")/.."
package=${1:-spjallapp} out=${SPJALLAPP_OUT:-out}
case $package in
  spjallapp) app=$out/Spjallapp.app id=app.spjall ;;
  *) app=$out/$package.app id=local.$package ;;
esac
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
build=$(cat release/build-number)
# As LSMinimumSystemVersion below says.
export MACOSX_DEPLOYMENT_TARGET=14.0
# So that the name of whoever built it is not in it, as the place of every source file.
quiet="target.'cfg(all())'.rustflags=['--remap-path-prefix=$HOME=~']"
# Said out loud, or something older could be packed than what was built.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}"
cargo build --config "$quiet" --release -p "$package"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp crates/app/icon/icon.icns "$app/Contents/Resources/"
# What is for finding faults only makes it larger.
strip -S -x -o "$app/Contents/MacOS/Spjallapp" "$CARGO_TARGET_DIR/release/$package" 2>/dev/null
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>$id</string>
  <key>CFBundleName</key><string>Spjallapp</string>
  <key>CFBundleExecutable</key><string>Spjallapp</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$build</string>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleLocalizations</key><array><string>en</string></array>
  <key>LSApplicationCategoryType</key><string>public.app-category.social-networking</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSCameraUsageDescription</key><string>So that the others in the call see you.</string>
  <key>NSMicrophoneUsageDescription</key><string>So that the others in the call hear you.</string>
</dict></plist>
PLIST
sign=${SPJALLAPP_SIGN:-$(security find-identity -v -p codesigning | awk '/Apple Development/ {print $2; exit}')}
told=$(codesign --force --sign "${sign:--}" "$app" 2>&1) || { echo "$told" >&2; exit 1; }
echo "$PWD/$app"
