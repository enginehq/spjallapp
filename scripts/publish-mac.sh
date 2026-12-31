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
source scripts/publishing.sh
archive="$name-macOS.zip"; source="$name-source.tar.gz"
[[ -f "out/release/$archive" && -f "out/release/$source" ]] || { echo "Missing out/release/$archive or the source beside it. Run scripts/distribute-mac.sh first." >&2; exit 1; }

cp "out/release/$archive" "out/release/$source" "$work"
ditto -x -k "$work/$archive" "$work"
app="$work/Spjallapp.app"
value() { /usr/libexec/PlistBuddy -c "Print :$1" "$app/Contents/Info.plist" }
[[ "$(value CFBundleShortVersionString) $(value CFBundleVersion) $(value CFBundleIdentifier)" == "$version $build app.spjall" ]] || {
  echo "The package isn't Spjallapp $version ($build)." >&2; exit 1; }
# Installed apps only take updates from the address and key they carry. A release with others could
# never be updated.
[[ "$(value SUFeedURL) $(value SUPublicEDKey)" == "$site/mac/appcast.xml $key" ]] || { echo "The package has another update address or key." >&2; exit 1; }
xcrun stapler validate -q "$app" && spctl --assess --type execute "$app" || { echo "The package isn't notarized." >&2; exit 1; }
is_main "$(value SpjallappSourceRevision)" "$work/$source" scripts/{app-mac.sh,distribute-mac.sh,sparkle.sh,licences.py,spjallapp.entitlements}

feed_build() { python3 -I -c 'import sys, xml.etree.ElementTree as t; print(t.parse(sys.argv[1]).findtext(".//{http://www.andymatuschak.org/xml-namespaces/sparkle}version"))' "$1" }
live=0
code=$(get /mac/appcast.xml "$work/live.xml"); [[ "$code" == 404 ]] || live=$(feed_build "$work/live.xml")
[[ "$live" =~ '^[0-9]+$' ]] || { echo "The live feed can't be read." >&2; exit 1; }
(( live <= build )) || { echo "Build $live is live, which is newer than $build." >&2; exit 1; }

signature=$("$sign" --ed-key-file "$secret" "$work/$archive")
trusted "$work/$archive" "$(sed -n 's/.*edSignature="\([^"]*\)".*/\1/p' <<< "$signature")"
python3 -I scripts/appcast.py "$work/appcast.xml" "$site" "$archive" "$version" "$build" "$signature" "$notes"
[[ $(feed_build "$work/appcast.xml") == "$build" ]]
if [[ -n "$dry" ]]; then echo "Would publish $archive. Live now: build $live."; exit 0; fi

release mac "$archive" application/zip
release mac "$source" application/gzip
put mac/licences.txt "text/plain; charset=utf-8" "$app/Contents/Resources/licences.txt"
print -r -- "{\"archive\":\"$archive\",\"source\":\"$source\",\"version\":\"$version\",\"build\":\"$build\"}" > "$work/latest.json"
put mac/appcast.xml application/rss+xml "$work/appcast.xml"
put mac/latest.json application/json "$work/latest.json"
code=$(get /mac/appcast.xml "$work/served.xml")
[[ "$code" == 200 ]] && cmp -s "$work/served.xml" "$work/appcast.xml" || { echo "The feed doesn't show this build yet. Run this again in a minute." >&2; exit 1; }
echo "Published Spjallapp $version ($build): $site"
