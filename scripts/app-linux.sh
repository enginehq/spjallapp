#!/bin/sh
# Builds out/spjallapp-linux-<machine>.tar.gz on a Linux machine. To install it for yourself:
#   mkdir -p ~/.local && tar -xzf out/spjallapp-linux-*.tar.gz -C ~/.local
#
# It needs clang 21 or newer (apt.llvm.org has it for older systems), pkg-config and the headers of
# GLib; on Debian and Ubuntu:
#   apt install clang pkg-config libglib2.0-dev libva-dev
# With libva-dev there, Intel's and AMD's graphics cards encode H.264. With NVIDIA's CUDA toolkit
# in /usr/local/cuda or $CUDA_HOME, theirs encode H.264 and H.265. Without either, the processor
# does the work.
#
# MACHINE=x86_64 on an ARM machine builds for the other kind; scripts/linux.Containerfile has all that
# is needed for it. The program alone, which is what an installed app gets as a new version, is left
# beside the package.
set -eu
cd "$(dirname "$0")/.."
id=app.spjall
pack=$(mktemp -d)
trap 'rm -rf "$pack"' EXIT
mkdir -p "$pack/bin" "$pack/share/applications" "$pack/share/icons/hicolor/256x256/apps"
[ "$(uname -s)" = Linux ] || { echo "this builds on Linux only" >&2; exit 1; }
here=$(uname -m)
machine=${MACHINE:-$here}
target=$machine-unknown-linux-gnu
made=${CARGO_TARGET_DIR:-target}/$target/release/spjallapp
# So that the name of whoever built it is not in it, as the place of every source file.
flags="'--remap-path-prefix=$HOME=~'"
strip=strip
if [ "$machine" != "$here" ]; then
  other=$machine-linux-gnu
  name=$(echo "$target" | tr - _)
  export "CC_$name=clang" "CXX_$name=clang++" "AR_$name=llvm-ar"
  export "CFLAGS_$name=--target=$other" "CXXFLAGS_$name=--target=$other"
  export "BINDGEN_EXTRA_CLANG_ARGS_$name=--target=$other"
  export PKG_CONFIG_ALLOW_CROSS=1 "PKG_CONFIG_LIBDIR_$name=/usr/lib/$other/pkgconfig:/usr/share/pkgconfig"
  export "CARGO_TARGET_$(echo "$name" | tr a-z A-Z)_LINKER=clang"
  flags="$flags, '-Clink-arg=--target=$other', '-Clink-arg=-fuse-ld=lld'"
  strip=llvm-strip
fi
cargo build --config "target.$target.rustflags=[$flags]" --release --locked --target "$target" ${JOBS:+-j "$JOBS"} -p spjallapp
# What is for finding faults is six times as large as the app.
"$strip" -o "$pack/bin/spjallapp" "$made"
if grep -qaF "$HOME/" "$pack/bin/spjallapp"; then
  echo "places on this computer are in the app" >&2
  exit 1
fi
chmod 755 "$pack/bin/spjallapp"
cp crates/app/icon/icon.png "$pack/share/icons/hicolor/256x256/apps/$id.png"
# Its name is what the window says it belongs to: that is how the desktop finds the icon.
cat > "$pack/share/applications/$id.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Spjallapp
Comment=Encrypted chats and calls
Exec=spjallapp
Icon=$id
Terminal=false
StartupWMClass=$id
Categories=Network;InstantMessaging;
DESKTOP
out=${SPJALLAPP_OUT:-$PWD/out}
mkdir -p "$out"
cp "$pack/bin/spjallapp" "$out/spjallapp-linux-$machine"
tar --owner=root:0 --group=root:0 -czf "$out/spjallapp-linux-$machine.tar.gz" -C "$pack" bin share
echo "$out/spjallapp-linux-$machine.tar.gz"
