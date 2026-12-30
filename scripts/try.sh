#!/bin/sh
# Spjallapp twice on this Mac, as Anna and as Bjorn, with servers that only this Mac can reach.
# Everything they write is gone afterwards. Close both windows' apps or press Ctrl-C to end it.
set -eu
cd "$(dirname "$0")/.."
[ -x out/server/tuwunel ] || scripts/get-server.sh
app=$(scripts/app-mac.sh)
app=$(echo "$app" | tail -1)
cargo build --release -p spjallapp-servers
# The page for calls by link, for whoever has Node.
[ -d web/dist ] || ! command -v npm >/dev/null || (cd web && npm ci && npm run build) >/dev/null
home=$(mktemp -d)
mkfifo "$home/stop"
target/release/spjallapp-servers <"$home/stop" >"$home/servers.txt" &
exec 3>"$home/stop"
trap 'exec 3>&-; wait; rm -rf "$home"' EXIT
trap 'exit 1' INT TERM
until grep -qs '^call links: ' "$home/servers.txt"; do
  kill -0 $! 2>/dev/null || exit 1
  sleep 0.2
done
server=$(head -1 "$home/servers.txt")
links=$(sed -n 's/^call links: //p' "$home/servers.txt")
for name in anna bjorn; do
  open -n -W "$app" --args --home "$home" --server "$server" --links "$links" --try-as $name &
  both="${both:-} $!"
done
wait $both
