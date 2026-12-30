#!/bin/zsh
# Fetches Sparkle, which puts new versions of the downloaded Mac app in place, into target/sparkle.
# The checksum is the one Sparkle's own Package.swift names for this version.
set -euo pipefail
cd "${0:A:h}/.."
version=2.10.1
sum=4c2e48a3e50ebcc2c88a58a4c7264a1a99c3c31857ce754357afb9cdb323022a
into=target/sparkle/$version
if [[ ! -x "$into/bin/sign_update" ]]; then
  part=$(mktemp -d); trap 'rm -rf "$part"' EXIT
  curl -fsSL --retry 3 -o "$part/sparkle.zip" "https://github.com/sparkle-project/Sparkle/releases/download/$version/Sparkle-for-Swift-Package-Manager.zip"
  [[ "$(shasum -a 256 "$part/sparkle.zip" | cut -d' ' -f1)" == "$sum" ]] || { echo "What came is not Sparkle $version." >&2; exit 1; }
  mkdir "$part/out"; ditto -x -k "$part/sparkle.zip" "$part/out"
  mkdir -p "${into:h}"; rm -rf "$into"; mv "$part/out" "$into"
fi
print -r -- "$into"
