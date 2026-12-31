#!/bin/sh
# Builds Spjallapp for Android and says where it put it: out/spjallapp.apk, for phones with a 64-bit
# ARM processor, which almost all have, and for emulators on a Mac with one.
#   adb install -r out/spjallapp.apk
# Wants Android's SDK with its NDK, a JDK and `kotlinc` (brew install kotlin). No Gradle.
# Without a key of your own it is signed with one made here, which is good for trying it only:
#   SPJALLAPP_KEYSTORE       the file, as keytool makes it
#   SPJALLAPP_KEYSTORE_PASS  its password
# PROFILE=debug builds quicker, for trying things.
set -eu
cd "$(dirname "$0")/.."
profile=${PROFILE:-release}
target=aarch64-linux-android
sdk=${ANDROID_HOME:-$HOME/Library/Android/sdk}
[ -d "$sdk" ] || { echo "no Android SDK: set ANDROID_HOME" >&2; exit 1; }
newest() { ls -d "$@" | sort -V | tail -1; }
ndk=${ANDROID_NDK_HOME:-$(newest "$sdk"/ndk/*)}
tools=$(newest "$sdk"/build-tools/*)
android=$(newest "$sdk"/platforms/android-*)/android.jar
bin=$(newest "$ndk"/toolchains/llvm/prebuilt/*)/bin
kotlin=$(dirname "$(dirname "$(readlink -f "$(command -v kotlinc)")")")

# The oldest Android it runs on is AndroidManifest.xml's.
least=$(sed -n 's/.*minSdkVersion="\([0-9]*\)".*/\1/p' crates/android/AndroidManifest.xml)
export CC_aarch64_linux_android="$bin/$target$least-clang"
export CXX_aarch64_linux_android="$bin/$target$least-clang++"
export AR_aarch64_linux_android="$bin/llvm-ar"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC_aarch64_linux_android"
export ANDROID_NDK_HOME="$ndk"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target/phone}"
# So that the name of whoever built it is not in it, as the place of every source file. And some
# phones have pages of memory of 16 KB: they load nothing that is laid out for smaller ones.
pages="'-C', 'link-arg=-Wl,-z,max-page-size=16384', '-C', 'link-arg=-Wl,-z,common-page-size=16384'"
flags="target.'cfg(all())'.rustflags=['--remap-path-prefix=$HOME=~', $pages]"
export CFLAGS_aarch64_linux_android="-ffile-prefix-map=$HOME=~"
export CXXFLAGS_aarch64_linux_android="-ffile-prefix-map=$HOME=~"
# Only an app for trying things may be told how to start, and looked into.
debuggable=
if [ "$profile" = release ]; then set -- --release; else set --; debuggable=--debug-mode; fi
cargo build --config "$flags" -j "${JOBS:-5}" -p spjallapp-android --target "$target" "$@"

# Rune's own Kotlin, of the version we build with.
rune=$(cargo metadata --format-version 1 --locked --filter-platform "$target" |
  tr ',' '\n' | sed -n 's/^"manifest_path":"\(.*\)\/crates\/rune\/Cargo.toml"$/\1/p' | head -1)
[ -d "$rune/crates/rune/android" ] || { echo "Rune's Kotlin was not found" >&2; exit 1; }
# WebRTC's Java, of the version that LiveKit has downloaded.
webrtc=$(ls -t "$CARGO_TARGET_DIR"/*/build/scratch/*/out/livekit_webrtc/livekit/android-arm64-*/*/libwebrtc.jar \
  "$CARGO_TARGET_DIR"/"$target"/*/build/scratch/*/out/livekit_webrtc/livekit/android-arm64-*/*/libwebrtc.jar \
  2>/dev/null | head -1)
[ -f "$webrtc" ] || { echo "WebRTC's Java was not found" >&2; exit 1; }

work=$CARGO_TARGET_DIR/apk
rm -rf "$work"
mkdir -p "$work/gen" "$work/r" "$work/dex" "$work/lib/arm64-v8a"
"$tools/aapt2" compile --dir crates/android/res -o "$work/res.zip"
"$tools/aapt2" link -I "$android" --manifest crates/android/AndroidManifest.xml \
  --version-code "${SPJALLAPP_BUILD:-$(cat release/build-number)}" --replace-version \
  --version-name "$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)" \
  --java "$work/gen" --auto-add-overlay $debuggable -o "$work/app.apk" "$work/res.zip"
javac -nowarn -source 11 -target 11 -cp "$android" -d "$work/r" $(find "$work/gen" -name '*.java') \
  > "$work/javac.txt" 2>&1 || { cat "$work/javac.txt" >&2; exit 1; }
kotlinc -nowarn -jvm-target 11 -cp "$android:$webrtc:$work/r" -d "$work/app.jar" \
  "$rune"/crates/rune/android/src/main/java/dev/rune/*.kt crates/android/kotlin/*.kt
(cd "$work/r" && jar cf ../r.jar .)
# It has a lot to say about a Kotlin that is newer than itself, and makes the same of it.
"$tools/d8" --release --min-api "$least" --lib "$android" --output "$work/dex" \
  "$work/app.jar" "$work/r.jar" "$webrtc" "$kotlin/libexec/lib/kotlin-stdlib.jar" \
  > "$work/d8.txt" 2>&1 || { cat "$work/d8.txt" >&2; exit 1; }

"$bin/llvm-strip" --strip-unneeded -o "$work/lib/arm64-v8a/libspjallapp_android.so" \
  "$CARGO_TARGET_DIR/$target/$profile/libspjallapp_android.so"
library=$work/lib/arm64-v8a/libspjallapp_android.so
"$bin/llvm-readelf" -lW "$library" | awk '$1 == "LOAD" { all++; if ($NF != "0x4000") bad++ }
  END { exit !all || bad }' || { echo "the library is not laid out for pages of 16 KB" >&2; exit 1; }
if [ "$profile" = release ] && grep -qaF "$HOME/" "$library"; then
  echo "places on this computer are in the app" >&2
  exit 1
fi
(cd "$work" && zip -q -j app.apk dex/*.dex && zip -q -0 app.apk lib/arm64-v8a/*.so)
mkdir -p out
# Android reads the library right out of the app, in pages of 16 KB.
"$tools/zipalign" -f -P 16 4 "$work/app.apk" "$work/aligned.apk"
"$tools/zipalign" -c -P 16 4 "$work/aligned.apk"

key=${SPJALLAPP_KEYSTORE:-}
export SPJALLAPP_KEYSTORE_PASS="${SPJALLAPP_KEYSTORE_PASS:-android}"
if [ -z "$key" ]; then
  key=$CARGO_TARGET_DIR/for-trying.keystore
  [ -f "$key" ] || keytool -genkeypair -keystore "$key" -storepass android -alias spjallapp \
    -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Spjallapp for trying" >/dev/null 2>&1
fi
"$tools/apksigner" sign --ks "$key" --ks-pass env:SPJALLAPP_KEYSTORE_PASS \
  --out out/spjallapp.apk "$work/aligned.apk"
rm -f out/spjallapp.apk.idsig
echo out/spjallapp.apk
