#!/bin/zsh
# Puts a build from scripts/distribute-others.sh where people and installed apps find it.
#
#   scripts/publish-others.sh windows|android|linux-x86_64|linux-aarch64 "What changed" [--dry-run]
#
# Uploads to the spjallapp-updates bucket with your `cf` login; the site serves it under
# https://spjall.app/<system>. What the apps read, latest.txt, goes last and is signed: see
# crates/app/src/newer.rs. A build is never replaced: to go back, release the earlier source with a
# higher build number. If this stops halfway, run it again.
set -euo pipefail
cd "${0:A:h}/.."
system="${1:?Say which system}"; notes="${2:?Say what changed}"; dry=${3:-}
source scripts/publishing.sh
# What an installed app gets as its new version, what people download, and of what kind that is.
case "$system" in
  windows) archive="$name-windows.exe"; app="$archive"; kind=application/octet-stream ;;
  android) archive="$name-android.apk"; app="$archive"; kind=application/vnd.android.package-archive ;;
  linux-x86_64|linux-aarch64) app="$name-$system"; archive="$app.tar.gz"; kind=application/gzip ;;
  *) echo "There is no app for $system." >&2; exit 2 ;;
esac
source="$name-source.tar.gz"
for file in "$archive" "$app" "$source" "$name-$system.revision" "$name-$system.licences.txt"; do
  [[ -f "out/release/$file" ]] || { echo "Missing out/release/$file. Run scripts/distribute-others.sh $system first." >&2; exit 1; }
  cp "out/release/$file" "$work"
done
{ read -r revision; read -r is; } < "$work/$name-$system.revision"
[[ "$is" == "$(digest "$work/$app")" ]] || { echo "$app isn't what was built last." >&2; exit 1; }
is_main "$revision" "$work/$source" scripts/{distribute-others.sh,licences.py,linux.Containerfile} "scripts/app-${system%%-*}.sh"
if [[ "$system" == windows ]]; then
  scripts/signed-windows.sh "$work/$app"
fi
if [[ "$system" == linux-* ]]; then
  [[ "$(tar -xzOf "$work/$archive" bin/spjallapp | shasum -a 256 | cut -d' ' -f1)" == "$is" ]] || { echo "$archive holds another program than $app." >&2; exit 1; }
fi

live=0
code=$(get "/$system/latest.txt" "$work/live.txt")
[[ "$code" == 404 ]] || live=$(sed -n '3s/.* //p' "$work/live.txt")
[[ "$live" =~ '^[0-9]+$' ]] || { echo "What is live can't be read." >&2; exit 1; }
(( live <= build )) || { echo "Build $live is live, which is newer than $build." >&2; exit 1; }

print -r -- "spjallapp $system
$version $build
$(stat -f %z "$work/$app") $is
$app
$notes" > "$work/said.txt"
signature=$("$sign" -p --ed-key-file "$secret" "$work/said.txt")
trusted "$work/said.txt" "$signature"
{ print -r -- "$signature"; cat "$work/said.txt"; } > "$work/latest.txt"
if [[ -n "$dry" ]]; then echo "Would publish $archive. Live now: build $live."; tail -n +2 "$work/latest.txt"; exit 0; fi

release "$system" "$archive" "$kind"
[[ "$app" == "$archive" ]] || release "$system" "$app" application/octet-stream
release "$system" "$source" application/gzip
put "$system/licences.txt" "text/plain; charset=utf-8" "$work/$name-$system.licences.txt"
print -r -- "{\"archive\":\"$archive\",\"source\":\"$source\",\"version\":\"$version\",\"build\":\"$build\"}" > "$work/latest.json"
put "$system/latest.json" application/json "$work/latest.json"
put "$system/latest.txt" "text/plain; charset=utf-8" "$work/latest.txt"
code=$(get "/$system/latest.txt" "$work/served.txt")
[[ "$code" == 200 ]] && cmp -s "$work/served.txt" "$work/latest.txt" || { echo "The apps don't see this build yet. Run this again in a minute." >&2; exit 1; }
echo "Published Spjallapp $version ($build) for $system: $site"
