#!/bin/sh
# Builds what server/host needs for calls by link: the page, and the program for Linux on both kinds
# of processors. Neither has any C in it, so any computer with Rust and Node can make them.
#   rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
set -eu
cd "$(dirname "$0")/.."
out=server/host/guests
(cd web && npm ci && npm test && npm run build)
rm -rf "$out/page"
cp -R web/dist "$out/page"
for kind in x86_64:amd64 aarch64:arm64; do
  target=${kind%:*}-unknown-linux-musl
  # Rust's own linker: a Mac has none for Linux.
  RUSTFLAGS="-C linker=rust-lld -C link-self-contained=yes -C target-feature=+crt-static -C strip=debuginfo" \
    cargo build --release --locked -p spjalla-guests --target "$target"
  cp "${CARGO_TARGET_DIR:-target}/$target/release/spjalla-guests" "$out/spjalla-guests-${kind#*:}"
done
# Whoever runs the program in the container must be able to read them.
chmod -R a+rX "$out"
ls -l "$out"
