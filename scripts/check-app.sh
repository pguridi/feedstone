#!/usr/bin/env bash
# Checks a built macOS app before it is offered to anyone. Usage: check-app.sh APP CHANNEL VERSION
# Build the UI first: its file names must match the ones inside the app.
set -euo pipefail

app="$1" channel="$2" version="$3"
binary="$app/Contents/MacOS/feedstone"
cd "$(dirname "$0")/.."

fail() {
  echo "check-app: $1" >&2
  exit 1
}

codesign --verify --deep --strict "$app"
[ "$(lipo -archs "$binary")" = "arm64" ] || fail "not built for Apple Silicon"

# An app built for development has no UI inside, and opens the address of Vite instead.
for file in ui/dist/assets/*; do
  grep -aqF "/assets/$(basename "$file")" "$binary" || fail "$file is not inside the app"
done

# The installed apps refuse an update that is another app or version. A wrong identifier would also
# use the data of another app.
wanted() { node -p "JSON.parse(fs.readFileSync('crates/desktop/channels/$channel.json', 'utf8')).$1"; }
info() { plutil -extract "$1" raw "$app/Contents/Info.plist"; }
[ "$(info CFBundleIdentifier)" = "$(wanted identifier)" ] || fail "not the app of $channel"
[ "$(info CFBundleShortVersionString)" = "$version" ] || fail "not version $version"
grep -aqF "$(wanted 'plugins.updater.endpoints[0]')" "$binary" || fail "not the feed of $channel"
grep -aqF -- "$(wanted plugins.updater.pubkey)" "$binary" || fail "not the key of $channel"

# An app built to try updates takes them from this computer, and restarts without being asked.
if grep -aqF "update-trial" "$binary"; then
  fail "built with the feature update-trial, which is only for tests"
fi
echo "check-app: ok"
