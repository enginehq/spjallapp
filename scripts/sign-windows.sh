#!/bin/sh
# Signs a Windows program, so that Windows says whose it is instead of warning of an unknown one.
#
#   scripts/sign-windows.sh out/spjallapp.exe
#
# The key never leaves Certum: sign in to SimplySign Desktop first, with the code from your phone. It
# needs `brew install osslsigncode libp11`. release/windows-certificate.pem is what everybody sees in
# the signed program, with those who vouch for it; it is good until 17 September 2029. What is signed
# before that stays good, as the time is signed along.
set -eu
cd "$(dirname "$0")/.."
program=${1:?Say which program}
module=${SPJALLAPP_WINDOWS_KEYS:-/usr/local/lib/libSimplySignPKCS.dylib}
provider=$(brew --prefix libp11)/lib/ossl-modules/pkcs11prov.dylib
for file in "$program" "$module" "$provider"; do
  [ -f "$file" ] || { echo "Missing $file." >&2; exit 1; }
done
work=$(mktemp -d); trap 'rm -rf "${work:?}"' EXIT
osslsigncode sign -provider "$provider" -pkcs11module "$module" -key 'pkcs11:type=private' \
  -certs release/windows-certificate.pem -h sha256 -n Spjallapp -i https://spjall.app \
  -ts http://time.certum.pl -in "$program" -out "$work/signed.exe" > "$work/said" 2>&1 || {
  cat "$work/said" >&2; echo "Not signed. Is SimplySign Desktop signed in?" >&2; exit 1; }
scripts/signed-windows.sh "$work/signed.exe"
mv "$work/signed.exe" "$program"
