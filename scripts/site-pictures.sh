#!/bin/zsh
# Takes the pictures of the app that are on the site, light and dark.
set -euo pipefail
cd "${0:A:h}/.."
cargo build -q -p spjallapp-ui --bin look --features tooling
work=$(mktemp -d); trap 'rm -rf "${work:?}"' EXIT
mkdir -p site/public/img
for scene in chat call; do for theme in light dark; do
  name=$scene-$theme
  ( target/debug/look --snap "$work/$name.png" --theme $theme --size 1120x800 --scene "site-$scene" 2>/dev/null
    cwebp -quiet -q 86 -sharp_yuv "$work/$name.png" -o "site/public/img/$name.webp" ) &
done; done
wait
ls -l site/public/img
