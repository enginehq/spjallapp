#!/bin/zsh
# Builds the app for other people's Windows, Android and Linux, on this Mac. What it makes lands in
# out/release, next to the source it was made of, and scripts/publish-others.sh puts it on the site.
#
#   scripts/distribute-others.sh windows|android|linux-x86_64|linux-aarch64 ...
#
# Such an app looks for new versions by itself. Raise release/build-number for every release. What
# each needs is at the top of its own script, scripts/app-*.sh; Linux is built with podman.
# Windows apps are signed with scripts/sign-windows.sh, which says what that needs.
# Android only takes a new version that was signed with the same key as the old one, so SPJALLAPP_KEYSTORE
# has to name a file that is kept, and never lost.
set -euo pipefail
cd "${0:A:h}/.."
(( $# )) || { echo "Say which: windows, android, linux-x86_64 or linux-aarch64." >&2; exit 2; }
revision=$(git rev-parse HEAD)
[[ -z "$(git status --porcelain)" ]] || { revision+=-changed; echo "Built from uncommitted source: this can't be published." >&2; }
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1); build=$(<release/build-number)
out=out/release; name="Spjallapp-$version-$build"
mkdir -p "$out"
# Everybody types in the server that they were told of.
unset SPJALLAPP_SERVER
export SPJALLAPP_BUILD=$build

linux() { # machine
  local rust="$(rustc -V | cut -d' ' -f2)"
  podman build -q -t spjallapp-linux --build-arg RUST="$rust" -f scripts/linux.Containerfile scripts >/dev/null
  # What it downloads and builds is kept for the next time.
  podman run --rm -v "$PWD:/src:ro" -v "$PWD/$out:/out" -v spjallapp-linux:/work \
    -v spjallapp-linux-registry:/root/.cargo/registry -v spjallapp-linux-git:/root/.cargo/git \
    -e MACHINE="$1" -e SPJALLAPP_BUILD -e SPJALLAPP_OUT=/out -e CARGO_TARGET_DIR=/work -e JOBS \
    spjallapp-linux sh -c "sh scripts/app-linux.sh && python3 -I scripts/licences.py '/out/$name-linux-$1.licences.txt' linux-$1"
  mv "$out/spjallapp-linux-$1" "$out/$name-linux-$1"
  mv "$out/spjallapp-linux-$1.tar.gz" "$out/$name-linux-$1.tar.gz"
}

for system in "$@"; do
  case "$system" in
    windows)
      scripts/app-windows.sh
      scripts/sign-windows.sh out/spjallapp.exe
      mv out/spjallapp.exe "$out/$name-windows.exe"; app="$name-windows.exe"
      python3 -I scripts/licences.py "$out/$name-windows.licences.txt" windows ;;
    android)
      : "${SPJALLAPP_KEYSTORE:?Name the file with the key that signs it}"
      scripts/app-android.sh
      mv out/spjallapp.apk "$out/$name-android.apk"; app="$name-android.apk"
      CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-target/phone} \
        python3 -I scripts/licences.py "$out/$name-android.licences.txt" android ;;
    linux-x86_64|linux-aarch64) linux "${system#linux-}"; app="$name-$system" ;;
    *) echo "There is no app for $system." >&2; exit 2 ;;
  esac
  if grep -aqE "$HOME/|\.ts\.net" "$out/$app"; then
    echo "Something of this Mac's or its network's is in the app." >&2; exit 1
  fi
  print -l "$revision" "$(shasum -a 256 "$out/$app" | cut -d' ' -f1)" > "$out/$name-$system.revision"
  echo "Package: $out/$app"
done
# The licence of matrix-rust-rtc, and our own, give whoever gets the app a right to its source.
git archive --format=tar.gz --prefix="$name/" -o "$out/$name-source.tar.gz" HEAD
