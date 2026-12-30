#!/usr/bin/env bash
# Runs heavy work one at a time on this computer, over all workspaces: whole suites, clippy, builds.
# Usage: queue.sh [--small] [--limit SECONDS] COMMAND...
#
# --small  For a single test file: another lane, also one at a time, with two jobs.
# --limit  How long the command may run once it has its turn, 1800 seconds by default. Then it and all
#          that it started are ended, and the exit code is 124. Otherwise it is that of the command.
#
# The command gets a temporary folder of its own, which goes with all that is left in it, also when a test
# was killed and could not clean up. What cannot be removed then is left to the next run.
set -u

lane=heavy limit=1800
while :; do
  case "${1-}" in
    --small) lane=small; shift ;;
    --limit) limit="${2-}"; shift 2 || break ;;
    *) break ;;
  esac
done
if [ $# -eq 0 ] || ! [[ "$limit" =~ ^[0-9]{1,6}$ ]]; then
  echo "usage: queue.sh [--small] [--limit SECONDS] COMMAND..." >&2
  exit 2
fi
if [ "$lane" = small ]; then
  export CARGO_BUILD_JOBS=2 NEXTEST_TEST_THREADS=2 RUST_TEST_THREADS=2
fi
# A command that has its turn may use this script again, and would wait for itself.
if [ -n "${FEEDSTONE_QUEUE-}" ]; then exec "$@"; fi
export FEEDSTONE_QUEUE="$lane"

case "${HOME-}" in
  /*) ;;
  *) echo "queue: HOME has to be a whole path, and is '${HOME-}'" >&2; exit 1 ;;
esac
if [ "$(uname)" = Darwin ]; then
  cache="$HOME/Library/Caches" lock=lockf
  try() { lockf -s -t 0 9; }
else
  cache="${XDG_CACHE_HOME:-$HOME/.cache}" lock=flock
  try() { flock -n 9; }
fi
command -v "$lock" > /dev/null || { echo "queue: there is no $lock" >&2; exit 1; }
folder="$cache/feedstone-queue"
mkdir -p "$folder" || exit 1
# This script and its watcher hold the open file, so the lane stays taken until the command and its group
# have ended, also when one of the two is killed. Then the system frees it. The command does not get the
# file, or a daemon that it leaves behind would keep the lane.
exec 9>> "$folder/$lane.lock" || exit 1

# It asks and sleeps in between. The lockf of macOS can wait by itself, but keeps a whole core busy meanwhile.
told="" waited=""
until try; do
  now="$(cat "$folder/$lane.txt" 2> /dev/null)"
  if [ -z "$waited" ] || [ "$now" != "$told" ]; then
    echo "queue: waiting for ${now:-another run}" >&2
  fi
  told="$now" waited=1
  sleep 2
done
echo "$* (in $PWD, since $(date +%H:%M))" > "$folder/$lane.txt"
[ -z "$waited" ] || echo "queue: it is our turn" >&2

# Whether a process group lives.
is_there() { kill -0 -- "-$1" 2> /dev/null; }
# Removes the temporary folders of this lane whose process group has ended. A test may have left a folder
# in them that nobody can write to. One that stays is in nobody's way.
tidy() {
  local old number
  for old in "$folder/$lane".*.tmp; do
    number="${old%.tmp}"
    if [ -d "$old" ] && ! is_there "${number##*.}"; then
      rm -rf "$old" 2> /dev/null || { chmod -R u+rwx "$old"; rm -rf "$old"; } 2> /dev/null
    fi
  done
}
# Also here, so that the command has the space.
tidy

# A signal that comes before the command can be ended is remembered, and handled below.
stopped=""
trap 'stopped=130' INT
trap 'stopped=143' TERM HUP
# Each job is a process group of its own, which can be ended as a whole. The folder has its number.
set -m
# shellcheck disable=SC2016 # For the other shell.
sh -c 'own="$0.$$.tmp"; mkdir -p "$own" || exit 1; export TMPDIR="$own"; exec "$@"' "$folder/$lane" "$@" < /dev/null 9>&- &
group=$!
end() {
  local signal
  for signal in TERM KILL; do
    kill "-$signal" -- "-$group" 2> /dev/null
    for _ in $(seq 50); do
      is_there "$group" || break
      sleep 0.1
    done
  done
  tidy
}
# Ends the command at its limit, and also when somebody killed this script.
watch() {
  while is_there "$group"; do
    if ! kill -0 $$ 2> /dev/null; then end; exit; fi
    if [ "$SECONDS" -ge "$limit" ]; then
      # From here on it is not stopped halfway.
      trap '' TERM
      echo "queue: ended after $limit seconds" >&2
      end
      exit 124
    fi
    sleep 1
  done
}
SECONDS=0
watch &
watcher=$!
trap 'end; exit 130' INT
trap 'end; exit 143' TERM HUP
if [ -n "$stopped" ]; then end; exit "$stopped"; fi

wait "$group"
code=$?
kill -- "-$watcher" 2> /dev/null
wait "$watcher" 2> /dev/null
[ $? = 124 ] && code=124
# Also what the command left running.
end
exit "$code"
