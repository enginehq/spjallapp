#!/bin/sh
# Takes five pictures with the camera, each with other settings, into out/camera-test. They stay on
# this Mac. It takes some 15 seconds; sit as you would in a call.
set -eu
cd "$(dirname "$0")/.."
app=$(scripts/app-mac.sh spjallapp-spike | tail -1)
to="$PWD/out/camera-test"
rm -rf "$to"
mkdir -p "$to"
echo "Look at the screen..."
# Through `open`, so that macOS counts it as Spjallapp, which may use the camera.
open -n -W "$app" --stdout "$to/figures.txt" --stderr "$to/errors.txt" --args --camera-test "$to"
cat "$to/figures.txt" "$to/errors.txt"
for picture in "$to"/*.bmp; do
  [ -e "$picture" ] || { echo "No pictures were taken." >&2; exit 1; }
  sips -s format png "$picture" --out "${picture%.bmp}.png" >/dev/null
  rm "$picture"
done
open "$to"
