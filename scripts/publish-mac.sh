#!/bin/zsh
# Puts the build from scripts/distribute-mac.sh where people and installed apps find it.
#
#   scripts/publish-mac.sh "What changed" [--dry-run]
#
# Uploads to the spjallapp-updates bucket with your `cf` login; the site serves it under
# https://spjall.app/mac. The archives go first and the feed last, so the feed never names a file
# that isn't there. A build is never replaced: to go back, release the earlier source with a higher
# build number. If this stops halfway, run it again.
set -euo pipefail
cd "${0:A:h}/.."
notes="${1:?Say what changed}"; dry=${2:-}
[[ -z "$dry" || "$dry" == --dry-run ]] || { echo "Usage: $0 \"What changed\" [--dry-run]" >&2; exit 2; }

site=https://spjall.app bucket=spjallapp-updates
# Engine Apps.
export CLOUDFLARE_ACCOUNT_ID=6b488a643993a16bf76344bb1e94d0b4
secret=${SPARKLE_KEY:-$HOME/.keys/spjallapp-sparkle-ed25519.key}
[[ -f "$secret" ]] || { echo "Missing the key that signs updates. Set SPARKLE_KEY to its file." >&2; exit 1; }
key=$(<release/update-key.pub)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1); build=$(<release/build-number)
name="Spjallapp-$version-$build"; archive="$name-macOS.zip"; source="$name-source.tar.gz"
[[ "$version" =~ '^[0-9]+\.[0-9]+\.[0-9]+$' && "$build" =~ '^[0-9]+$' ]] || { echo "The version in Cargo.toml must look like 1.2.3, and release/build-number like 45." >&2; exit 1; }
[[ -f "out/release/$archive" && -f "out/release/$source" ]] || { echo "Missing out/release/$archive or the source beside it. Run scripts/distribute-mac.sh first." >&2; exit 1; }
sign="$(scripts/sparkle.sh)/bin/sign_update"
path=("$PWD/site/node_modules/.bin" $path)
command -v cf >/dev/null || { echo "Missing cf. Run bun install in site." >&2; exit 1; }

zmodload zsh/system
lock="$HOME/Library/Caches/app.spjall.publishing"
: >> "$lock"
zsystem flock -t 0 -f held "$lock" || { echo "Another publication is running." >&2; exit 1; }

# A copy, so that what is checked, signed and uploaded are the same bytes.
work=$(mktemp -d); trap 'rm -rf "${work:?}"' EXIT
cp "out/release/$archive" "out/release/$source" "$work"
digest() { shasum -a 256 "$1" | cut -d' ' -f1 }
ditto -x -k "$work/$archive" "$work"
app="$work/Spjallapp.app"
value() { /usr/libexec/PlistBuddy -c "Print :$1" "$app/Contents/Info.plist" }
[[ "$(value CFBundleShortVersionString) $(value CFBundleVersion) $(value CFBundleIdentifier)" == "$version $build app.spjall" ]] || {
  echo "The package isn't Spjallapp $version ($build)." >&2; exit 1; }
# Installed apps only take updates from the address and key they carry. A release with others could
# never be updated.
[[ "$(value SUFeedURL) $(value SUPublicEDKey)" == "$site/mac/appcast.xml $key" ]] || { echo "The package has another update address or key." >&2; exit 1; }
xcrun stapler validate -q "$app" && spctl --assess --type execute "$app" || { echo "The package isn't notarized." >&2; exit 1; }
revision=$(value SpjallappSourceRevision)
[[ "$(gunzip -c "$work/$source" | git get-tar-commit-id)" == "$revision" ]] || { echo "The package was built from “$revision”, and the source beside it isn't that." >&2; exit 1; }
git fetch -q origin main
git diff --quiet "$revision" origin/main -- crates vendor Cargo.toml Cargo.lock release scripts/{app-mac.sh,distribute-mac.sh,sparkle.sh,licences.py,spjallapp.entitlements} || {
  echo "The package was built from “$revision”, which isn't what main on GitHub holds." >&2; exit 1; }

get() { # path, file: prints 200 or 404, fails otherwise
  local code; code=$(curl -sSL --retry 3 -o "$2" -w '%{http_code}' "$site$1?$RANDOM") || return 1
  [[ "$code" == 200 || "$code" == 404 ]] || { echo "$site$1 answered $code." >&2; return 1; }
  print -r -- $code
}
feed_build() { python3 -I -c 'import sys, xml.etree.ElementTree as t; print(t.parse(sys.argv[1]).findtext(".//{http://www.andymatuschak.org/xml-namespaces/sparkle}version"))' "$1" }
live=0
code=$(get /mac/appcast.xml "$work/live.xml"); [[ "$code" == 404 ]] || live=$(feed_build "$work/live.xml")
[[ "$live" =~ '^[0-9]+$' ]] || { echo "The live feed can't be read." >&2; exit 1; }
(( live <= build )) || { echo "Build $live is live, which is newer than $build." >&2; exit 1; }

signature=$("$sign" --ed-key-file "$secret" "$work/$archive")
# With the key that the app has, not the one that signed.
node - "$work/$archive" "$key" "$signature" <<'EOF' || { echo "The key that signed isn't the one the app trusts." >&2; exit 1; }
const { createPublicKey, verify } = require("node:crypto")
const [file, key, said] = process.argv.slice(2)
const x = Buffer.from(key, "base64").toString("base64url")
const signature = Buffer.from(/edSignature="([^"]+)"/.exec(said)[1], "base64")
const trusted = createPublicKey({ key: { kty: "OKP", crv: "Ed25519", x }, format: "jwk" })
process.exit(verify(null, require("node:fs").readFileSync(file), trusted, signature) ? 0 : 1)
EOF
python3 -I scripts/appcast.py "$work/appcast.xml" "$site" "$archive" "$version" "$build" "$signature" "$notes"
[[ $(feed_build "$work/appcast.xml") == "$build" ]]
if [[ -n "$dry" ]]; then echo "Would publish $archive. Live now: build $live."; exit 0; fi

put() { cf r2 objects put "$1" --bucket-name $bucket --content-type "$2" --file "$3" >/dev/null }
# Uploads what is not there yet, and looks at what arrived.
release() { # file, type
  local code; code=$(get "/mac/releases/$1" "$work/live")
  if [[ "$code" == 404 ]]; then
    put "mac/releases/$1" "$2" "$work/$1"
    code=$(get "/mac/releases/$1" "$work/live")
  fi
  [[ "$code" == 200 && $(digest "$work/live") == $(digest "$work/$1") ]] || {
    echo "$1 isn't there as it was built. Raise release/build-number if another build $build is out. The feed wasn't changed." >&2; return 1; }
}
release "$archive" application/zip
release "$source" application/gzip
put mac/licences.txt "text/plain; charset=utf-8" "$app/Contents/Resources/licences.txt"
print -r -- "{\"archive\":\"$archive\",\"source\":\"$source\",\"version\":\"$version\",\"build\":\"$build\"}" > "$work/latest.json"
put mac/appcast.xml application/rss+xml "$work/appcast.xml"
put mac/latest.json application/json "$work/latest.json"
code=$(get /mac/appcast.xml "$work/served.xml")
[[ "$code" == 200 ]] && cmp -s "$work/served.xml" "$work/appcast.xml" || { echo "The feed doesn't show this build yet. Run this again in a minute." >&2; exit 1; }
echo "Published Spjallapp $version ($build): $site"
