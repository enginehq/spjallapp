#!/bin/sh
# Builds out/spjallapp.exe for Windows on x86_64, from a Mac or Linux. It needs `cargo install
# cargo-xwin` and clang; cargo-xwin fetches Microsoft's libraries by itself the first time, about
# 1.5 GB, whose licence you accept by that. On Windows `cargo build --release -p spjallapp` does it.
set -eu
cd "$(dirname "$0")/.."
target=x86_64-pc-windows-msvc
folder=${CARGO_TARGET_DIR:-$PWD/target}
rustup target add "$target" 2>/dev/null || rustc --print target-libdir --target "$target" >/dev/null

# C libraries are packed with llvm-lib, which Apple's clang does not have. Rust's own linker is the
# same program under another name.
if ! command -v llvm-lib >/dev/null; then
  host=$(rustc -vV | sed -n 's/^host: //p')
  lld="$(rustc --print sysroot)/lib/rustlib/$host/bin/rust-lld"
  mkdir -p "$folder/tools"
  printf '#!/bin/sh\nexec "%s" -flavor link /lib "$@"\n' "$lld" > "$folder/tools/llvm-lib"
  chmod +x "$folder/tools/llvm-lib"
  PATH="$folder/tools:$PATH"
fi

# So that the name of whoever built it is not in it, as the place of every source file.
quiet="target.'cfg(all())'.rustflags=['--remap-path-prefix=$HOME=~']"
# The same for the C libraries. cargo-xwin gives CL_FLAGS only to what is built for Windows.
export CL_FLAGS="/clang:-ffile-prefix-map=$HOME=~"
cargo xwin build --config "$quiet" --release --target "$target" -p spjallapp
mkdir -p out
cp "$folder/$target/release/spjallapp.exe" out/spjallapp.exe
echo "$PWD/out/spjallapp.exe"
