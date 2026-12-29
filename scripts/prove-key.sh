#!/usr/bin/env bash
# Proves that a private key opens with its password and belongs to a public key, by signing a file
# with it. It asks for the password, and prints and keeps neither. Usage: prove-key.sh KEY PUBLIC_KEY
# PUBLIC_KEY is a file, or `stable` or `dev` for the one in the app.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
tmp="$(mktemp -d "${TMPDIR:-/tmp}/feedstone.XXXXXX")"
trap 'rm -rf "${tmp:?}"' EXIT

date > "$tmp/file"
# Its output is only the signature of that file.
"$root/scripts/signer/node_modules/.bin/tauri" signer sign -f "$1" --app-version 0.0.0 "$tmp/file" > /dev/null
node "$root/scripts/release.mjs" verify "$2" "$tmp/file" "$tmp/file.sig" 0.0.0
echo "prove-key: ok, this key opens and belongs to $2"
