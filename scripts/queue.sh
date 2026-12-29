#!/usr/bin/env bash
# Runs heavy work one at a time on this computer, over all workspaces: whole suites, clippy, builds.
# Usage: queue.sh [--small] [--limit SECONDS] COMMAND...
#
# --small  For a single test file: another lane, also one at a time, with two jobs.
# --limit  How long the command may run once it has its turn, 1800 seconds by default. Then it and all
#          that it started are ended, and the exit code is 124. Otherwise it is that of the command.
#
# The command gets a temporary folder of its own, which goes with all that is left in it, also when a test
# was killed and could not clean up. If nothing here was left to do that, the next run does.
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

if [ "$(uname)" = Darwin ]; then
  cache="$HOME/Library/Caches" lock=lockf
  try() { lockf -s -t "$1" 9; }
else
  cache="${XDG_CACHE_HOME:-$HOME/.cache}" lock=flock
  try() { flock -w "$1" 9; }
fi
command -v "$lock" > /dev/null || { echo "queue: there is no $lock" >&2; exit 1; }
folder="$cache/feedstone-queue"
mkdir -p "$folder" || exit 1
# This script and its watcher hold the open file, so the lane stays taken until the command and its group
# have ended, also when one of the two is killed. Then the system frees it. The command does not get the
# file, or a daemon that it leaves behind would keep the lane.
exec 9>> "$folder/$lane.lock" || exit 1

told="" wait=0
until try "$wait"; do
  now="$(cat "$folder/$lane.txt" 2> /dev/null)"
  if [ "$wait" = 0 ] || [ "$now" != "$told" ]; then
    echo "queue: waiting for ${now:-another run}" >&2
  fi
  told="$now" wait=30
done
echo "$* (in $PWD, since $(date +%H:%M))" > "$folder/$lane.txt"
[ "$wait" = 0 ] || echo "queue: it is our turn" >&2

# Only one run at a time has this lane, and so this folder.
export TMPDIR="$folder/$lane.tmp"
rm -rf "${folder:?}/$lane.tmp"
mkdir "$TMPDIR" || exit 1

# Each job is a process group of its own, which can be ended as a whole.
set -m
"$@" < /dev/null 9>&- &
group=$!
is_there() { kill -0 -- "-$group" 2> /dev/null; }
end() {
  kill -TERM -- "-$group" 2> /dev/null
  for _ in $(seq 50); do
    is_there || break
    sleep 0.1
  done
  kill -KILL -- "-$group" 2> /dev/null
  rm -rf "${folder:?}/$lane.tmp"
}
# Ends the command at its limit, and also when somebody killed this script.
watch() {
  while is_there; do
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

wait "$group"
code=$?
kill -- "-$watcher" 2> /dev/null
wait "$watcher" 2> /dev/null
[ $? = 124 ] && code=124
# Also what the command left running.
end
exit "$code"
