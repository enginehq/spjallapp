#!/bin/sh
# The bare call of `crates/spike` between two windows on this Mac: a server only this Mac can
# reach, and one new key.
# With both microphones on they hear each other, so use headphones. Ctrl-C ends it all.
set -eu
cd "$(dirname "$0")/.."
app=$(scripts/app-mac.sh spjallapp-spike | tail -1)
cargo build --release -p spjallapp-relay
target/release/spjallapp-relay server/this-machine.toml &
server=$!
# The first kill lets the call finish, the second does not wait for it.
trap 'kill $server 2>/dev/null; sleep 1; kill $server 2>/dev/null' EXIT
trap 'exit 1' INT TERM
sleep 1
key=$(openssl rand -hex 16)
open -n "$app" --args --name Anna --key "$key"
open -n -W "$app" --args --name Bjorn --key "$key"
