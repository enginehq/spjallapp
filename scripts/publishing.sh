# What scripts/publish-mac.sh and scripts/publish-others.sh share. They source it from the top of the
# repository, with `dry` set.
[[ -z "$dry" || "$dry" == --dry-run ]] || { echo "The last word can only be --dry-run." >&2; exit 2; }

site=https://spjall.app bucket=spjallapp-updates
# Engine Apps.
export CLOUDFLARE_ACCOUNT_ID=6b488a643993a16bf76344bb1e94d0b4
secret=${SPARKLE_KEY:-$HOME/.keys/spjallapp-sparkle-ed25519.key}
[[ -f "$secret" ]] || { echo "Missing the key that signs updates. Set SPARKLE_KEY to its file." >&2; exit 1; }
key=$(<release/update-key.pub)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1); build=$(<release/build-number)
name="Spjallapp-$version-$build"
[[ "$version" =~ '^[0-9]+\.[0-9]+\.[0-9]+$' && "$build" =~ '^[0-9]+$' ]] || { echo "The version in Cargo.toml must look like 1.2.3, and release/build-number like 45." >&2; exit 1; }
sign="$(scripts/sparkle.sh)/bin/sign_update"
path=("$PWD/site/node_modules/.bin" $path)
command -v cf >/dev/null || { echo "Missing cf. Run bun install in site." >&2; exit 1; }

zmodload zsh/system
lock="$HOME/Library/Caches/app.spjall.publishing"
: >> "$lock"
zsystem flock -t 0 -f held "$lock" || { echo "Another publication is running." >&2; exit 1; }

# A copy, so that what is checked, signed and uploaded are the same bytes.
work=$(mktemp -d); trap 'rm -rf "${work:?}"' EXIT
digest() { shasum -a 256 "$1" | cut -d' ' -f1 }

get() { # path, file: prints 200 or 404, fails otherwise
  local code; code=$(curl -sSL --retry 3 -o "$2" -w '%{http_code}' "$site$1?$RANDOM") || return 1
  [[ "$code" == 200 || "$code" == 404 ]] || { echo "$site$1 answered $code." >&2; return 1; }
  print -r -- $code
}

# Whether what was built is what main on GitHub holds, in the source beside it and in these files.
is_main() { # revision, source, script...
  local revision="$1" source="$2"; shift 2
  [[ "$(gunzip -c "$source" | git get-tar-commit-id)" == "$revision" ]] || { echo "The package was built from “$revision”, and the source beside it isn't that." >&2; return 1; }
  git fetch -q origin main
  git diff --quiet "$revision" origin/main -- crates vendor Cargo.toml Cargo.lock release "$@" || {
    echo "The package was built from “$revision”, which isn't what main on GitHub holds." >&2; return 1; }
}

# With the key that the app has, not the one that signed.
trusted() { # file, signature
  node - "$1" "$key" "$2" <<'EOF' || { echo "The key that signed isn't the one the app trusts." >&2; return 1; }
const { createPublicKey, verify } = require("node:crypto")
const [file, key, said] = process.argv.slice(2)
const x = Buffer.from(key, "base64").toString("base64url")
const trusted = createPublicKey({ key: { kty: "OKP", crv: "Ed25519", x }, format: "jwk" })
process.exit(verify(null, require("node:fs").readFileSync(file), trusted, Buffer.from(said, "base64")) ? 0 : 1)
EOF
}

put() { cf r2 objects put "$1" --bucket-name $bucket --content-type "$2" --file "$3" >/dev/null }
# Uploads what is not there yet, and looks at what arrived.
release() { # system, file, type
  local code; code=$(get "/$1/releases/$2" "$work/live")
  if [[ "$code" == 404 ]]; then
    put "$1/releases/$2" "$3" "$work/$2"
    code=$(get "/$1/releases/$2" "$work/live")
  fi
  [[ "$code" == 200 && $(digest "$work/live") == $(digest "$work/$2") ]] || {
    echo "$2 isn't there as it was built. Raise release/build-number if another build $build is out. The apps were told nothing." >&2; return 1; }
}
