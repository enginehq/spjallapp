#!/bin/sh
# Builds the Matrix server that the tests and scripts/try.sh use, for this machine:
# out/server/tuwunel. It takes a quarter of an hour, once. (On Linux there are ready-made ones:
# https://github.com/matrix-construct/tuwunel/releases)
set -eu
version=v2.1.1
cd "$(dirname "$0")/.."
source=out/server/source
[ -d $source ] || git clone -q --depth 1 --branch $version \
    https://github.com/matrix-construct/tuwunel $source
cd $source
# It pins an older Rust than it needs to be built with.
RUSTUP_TOOLCHAIN=stable cargo build --release --no-default-features \
    --features livekit,element_hacks,release_max_log_level
cp target/release/tuwunel ../tuwunel
echo "out/server/tuwunel"
