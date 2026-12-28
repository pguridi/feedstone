#!/usr/bin/env bash
# Tries updates with finished apps on this Mac: an old one takes a new one from a local server, and
# refuses what it must. It makes keys for this only, uses a home folder of its own, and publishes
# nothing. The apps open windows for a few seconds. Usage: try-updates.sh NEW_FOLDER
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
mkdir "$1"
work="$(cd "$1" && pwd -P)"
port=47613
tauri="$root/ui/node_modules/.bin/tauri"
server_pid=""

# Only programs that run from our own folder.
stop_apps() {
  pkill -f "^$work/home" || true
  while pgrep -f "^$work/home" > /dev/null; do sleep 0.1; done
}
finish() {
  stop_apps
  if [ -n "$server_pid" ]; then kill "$server_pid" || true; fi
}
trap finish EXIT
fail() { echo "FAIL: $1" >&2; [ ! -f "$work/log" ] || cat "$work/log" >&2; exit 1; }

for key in stable dev; do "$tauri" signer generate --ci --password "" -w "$work/$key" > /dev/null; done
sign() { # sign KEY VERSION FILE: prints the signature
  "$tauri" signer sign -f "$work/$1" --password "" --app-version "$2" "$3" > /dev/null
  cat "$3.sig"
}
for channel in stable dev; do
  cat > "$work/$channel.json" <<JSON
{ "plugins": { "updater": { "pubkey": "$(cat "$work/$channel.pub")",
  "endpoints": ["http://127.0.0.1:$port/latest.json"], "dangerousInsecureTransportProtocol": true } } }
JSON
done

mkdir "$work/web"
node -e '
  const [folder, port] = process.argv.slice(1);
  require("http").createServer((request, answer) => {
    try { answer.end(fs.readFileSync(folder + request.url)); } catch { answer.writeHead(404).end(); }
  }).listen(port, "127.0.0.1");' "$work/web" "$port" &
server_pid=$!

# shellcheck disable=SC2034 # Used by name, as ${!version}.
old_stable=0.0.1 new_stable=0.0.2 old_dev=0.0.2-dev.9 new_dev=0.0.2-dev.10
number=0
for channel in stable dev; do
  for age in old new; do
    version="${age}_$channel"
    number=$((number + 1))
    echo "building $channel ${!version}"
    bash "$root/scripts/build-app.sh" "$channel" "${!version}" "$number" "$work/$channel-$age" \
      --config "$work/$channel.json" --features update-trial --bundles app > "$work/build.log" 2>&1 ||
      { tail -40 "$work/build.log" >&2; exit 1; }
  done
done

# offer VERSION PACKAGE SIGNATURE
offer() {
  cp "$2" "$work/web/package"
  cat > "$work/web/latest.json" <<JSON
{ "version": "$1", "platforms": { "darwin-aarch64": {
  "url": "http://127.0.0.1:$port/package", "signature": "$3" } } }
JSON
}
# run WANTED: starts the installed app until it prints WANTED.
run() {
  : > "$work/log"
  # Opened by the system, as from the Finder. The new version inherits these when it starts.
  /usr/bin/open -n -g --env HOME="$work/home" --env CFFIXED_USER_HOME="$work/home" \
    --env FEEDSTONE_TRIAL_LOG="$work/log" "$app"
  for _ in $(seq 150); do
    if grep -qF "update-trial: $1" "$work/log"; then return; fi
    sleep 0.2
  done
  fail "the app did not say: $1"
}
installed() { plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist"; }

for channel in stable dev; do
  old="old_$channel" new="new_$channel"
  old="${!old}" new="${!new}"
  case "$channel" in
    stable) name="feedstone" id="dev.feedstone.app" other=dev ;;
    dev) name="feedstone Dev" id="dev.feedstone.app.dev" other=stable ;;
  esac
  app="$work/home/Applications/$name.app"
  data="$work/home/Library/Application Support/$id/feedstone.db"
  mkdir -p "$work/home/Applications"
  cp -R "$work/$channel-old/$name.app" "$app"
  if bash "$root/scripts/check-app.sh" "$app" "$channel" "$old" > "$work/log" 2>&1; then
    fail "check-app.sh accepts an app built for tests"
  fi

  package="$(echo "$work/$channel-new/"*.tar.gz)"
  older="$(echo "$work/$channel-old/"*.tar.gz)"
  foreign="$(echo "$work/$other-new/"*.tar.gz)"
  good="$(sign "$channel" "$new" "$package")"

  # The first start has no feed, and makes the data.
  : > "$work/web/latest.json"
  run "nothing Err(Unavailable)"; stop_apps
  sqlite3 "$data" "INSERT INTO setting (id, value, updated_at, device_id)
    VALUES (randomblob(16), '{\"theme\":\"dark\"}', '2026-01-01T00:00:00Z', randomblob(16))"
  mark() { sqlite3 "$data" "SELECT hex(id), hex(device_id), value FROM setting"; }
  before="$(mark)"
  [ -n "$before" ] || fail "the data could not be marked"

  refuses() { # refuses WHAT ANSWER
    run "nothing $2"; stop_apps
    [ "$(installed)" = "$old" ] || fail "$1 was installed"
    echo "ok: $channel refuses $1"
  }
  cp "$package" "$work/changed"
  printf 'X' | dd of="$work/changed" bs=1 seek=100000 conv=notrunc 2> /dev/null
  offer "$new" "$work/changed" "$good"; refuses "a changed byte" "Err(Refused)"
  cp "$package" "$work/copy"
  offer "$new" "$package" "$(sign "$other" "$new" "$work/copy")"; refuses "the key of $other" "Err(Refused)"
  cp "$older" "$work/copy"
  signature="$(sign "$channel" "$old" "$work/copy")"
  offer "$old" "$older" "$signature"; refuses "the same version" "Ok(())"
  offer "$new" "$older" "$signature"; refuses "an old version announced as a new one" "Err(Refused)"
  cp "$older" "$work/copy"
  offer "0.0.1-dev.1" "$older" "$(sign "$channel" 0.0.1-dev.1 "$work/copy")"; refuses "an older version" "Ok(())"
  cp "$foreign" "$work/copy"
  # Newer than both, so that only the app inside can be the reason.
  offer 9.0.0 "$foreign" "$(sign "$channel" 9.0.0 "$work/copy")"; refuses "the app of $other" "Err(Refused)"
  [ "$(mark)" = "$before" ] || fail "the data changed"

  # As an app from the internet that the user has already allowed to open. macOS must not ask again.
  xattr -w com.apple.quarantine "01c1;$(printf %x "$(date +%s)");Safari;$(uuidgen)" "$app"
  offer "$new" "$package" "$good"
  run "running $new"
  [ "$(installed)" = "$new" ] || fail "the new version is not on the disk"
  codesign --verify --deep --strict "$app"
  if xattr -r "$app" | grep -F com.apple.quarantine; then fail "macOS takes the update for a download"; fi
  # It has the newest version now.
  for _ in $(seq 100); do
    if grep -qF "update-trial: nothing Ok(())" "$work/log"; then break; fi
    sleep 0.2
  done
  grep -qF "update-trial: nothing Ok(())" "$work/log" || fail "the new version is not content"
  [ "$(mark)" = "$before" ] || fail "the data is not the one from before"
  stop_apps
  echo "ok: $channel went from $old to $new, and kept its data"
done
echo "The apps are in $work/home/Applications."
