#!/bin/sh
# Fails unless a Windows program is signed with our certificate, and with the time.
set -eu
cd "$(dirname "$0")/.."
ours=$(openssl x509 -in release/windows-certificate.pem -noout -serial | cut -d= -f2)
said=$(osslsigncode verify -CAfile /etc/ssl/cert.pem -TSA-CAfile /etc/ssl/cert.pem -in "$1" 2>&1) &&
  printf '%s' "$said" | grep -qi "serial *: *$ours" && printf '%s' "$said" | grep -q "Timestamp time" || {
  printf '%s\n' "$said" | tail -20 >&2; echo "$1 isn't signed as it should be." >&2; exit 1; }
