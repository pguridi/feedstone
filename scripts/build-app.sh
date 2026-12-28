#!/usr/bin/env bash
# Builds the macOS app of a channel, and packs it for an update.
# Usage: build-app.sh CHANNEL VERSION BUILD OUT [OPTIONS OF tauri build...]
# BUILD is a number that grows with each version. OUT is a new folder, so that nothing of an earlier
# build can be in it. Check the app with check-app.sh.
set -euo pipefail

channel="$1" version="$2" build="$3"
mkdir "$4"
out="$(cd "$4" && pwd)"
shift 4
root="$(cd "$(dirname "$0")/.." && pwd)"

case "$channel" in
  stable) name="feedstone" file="feedstone" ;;
  dev) name="feedstone Dev" file="feedstone-dev" ;;
  *) echo "build-app: there is no channel $channel" >&2; exit 1 ;;
esac

numbers="{\"version\":\"$version\",\"bundle\":{\"macOS\":{\"bundleVersion\":\"$build\"}}}"
bundle="$root/target/release/bundle"
cd "$root/ui"
pnpm tauri build --config "$root/crates/desktop/channels/$channel.json" --config "$numbers" "$@" -- --locked

cp -R "$bundle/macos/$name.app" "$out/"
# Without the files that macOS adds for its own attributes.
COPYFILE_DISABLE=1 tar -czf "$out/$file.app.tar.gz" -C "$out" "$name.app"
case " $* " in
  *" --bundles app "*) ;;
  # Its full name, because the folder keeps those of earlier builds.
  *) cp "$bundle/dmg/${name}_${version}_aarch64.dmg" "$out/$file-macos-apple-silicon.dmg" ;;
esac
