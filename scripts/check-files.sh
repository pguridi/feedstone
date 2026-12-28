#!/usr/bin/env bash
# Stops when a folder is not exactly what was built: the files whose hashes are in SUMS, and as many
# others as expected. Usage: SUMS=... check-files.sh FOLDER [OTHERS]
set -euo pipefail

cd "$1"
shasum -a 256 --check --strict <<< "$SUMS"
wanted=$(($(wc -l <<< "$SUMS") + ${2:-0}))
found="$(find . -mindepth 1 | wc -l)"
if [ "$found" -ne "$wanted" ]; then
  echo "check-files: $((found)) files instead of $wanted" >&2
  find . -mindepth 1 >&2
  exit 1
fi
