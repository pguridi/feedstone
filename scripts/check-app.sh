#!/usr/bin/env bash
# Checks a built macOS app before it is offered as a download. Usage: check-app.sh APP
# Build the UI first: its file names must match the ones inside the app.
set -euo pipefail

app="$1"
binary="$app/Contents/MacOS/feedstone"
cd "$(dirname "$0")/.."

codesign --verify --deep --strict "$app"

if [ "$(lipo -archs "$binary")" != "arm64" ]; then
  echo "check-app: not built for Apple Silicon" >&2
  exit 1
fi

# An app built for development has no UI inside, and opens the address of Vite instead.
for file in ui/dist/assets/*; do
  if ! grep -aqF "/assets/$(basename "$file")" "$binary"; then
    echo "check-app: $file is not inside the app" >&2
    exit 1
  fi
done
echo "check-app: ok"
