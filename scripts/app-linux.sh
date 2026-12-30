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
# `app-linux.sh FILE` only packs FILE, a program for x86_64 that was built elsewhere.
set -eu
cd "$(dirname "$0")/.."
id=app.spjall
pack=$(mktemp -d)
trap 'rm -rf "$pack"' EXIT
mkdir -p "$pack/bin" "$pack/share/applications" "$pack/share/icons/hicolor/256x256/apps"
if [ $# -gt 0 ]; then
  machine=x86_64
  cp "$1" "$pack/bin/spjallapp"
else
  [ "$(uname -s)" = Linux ] || { echo "this builds on Linux only" >&2; exit 1; }
  machine=$(uname -m)
  # So that the name of whoever built it is not in it, as the place of every source file.
  quiet="target.'cfg(all())'.rustflags=['--remap-path-prefix=$HOME=~']"
  cargo build --config "$quiet" --release -p spjallapp
  # What is for finding faults is six times as large as the app.
  strip -o "$pack/bin/spjallapp" "${CARGO_TARGET_DIR:-target}/release/spjallapp"
fi
chmod 755 "$pack/bin/spjallapp"
cp crates/app/icon/icon.png "$pack/share/icons/hicolor/256x256/apps/$id.png"
# Its name is what the window says it belongs to: that is how the desktop finds the icon.
cat > "$pack/share/applications/$id.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Spjallapp
Comment=Private chats and calls
Comment[is]=Samtöl og símtöl í einrúmi
Exec=spjallapp
Icon=$id
Terminal=false
StartupWMClass=$id
Categories=Network;InstantMessaging;
DESKTOP
mkdir -p out
tar --no-xattrs --owner=root:0 --group=root:0 -czf "out/spjallapp-linux-$machine.tar.gz" -C "$pack" bin share
echo "$PWD/out/spjallapp-linux-$machine.tar.gz"
