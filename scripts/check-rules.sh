#!/usr/bin/env bash
# Checks the project rules that a compiler cannot. Usage: check-rules.sh [ROOT]
# Exits 0 when the tree is clean, 1 on a violation, 2 when it cannot check.
# It is a line-based safety net against mistakes, not a parser: review still counts.
set -u

root="${1:-$(cd "$(dirname "$0")/.." && pwd)}"
if ! cd "$root" 2>/dev/null || [ ! -d crates/core/src ] || [ ! -f crates/core/Cargo.toml ]; then
  echo "check-rules: $root has no crates/core" >&2
  exit 2
fi

violations=0
# report MESSAGE MATCHES: records a violation when MATCHES is not empty.
report() {
  if [ -n "$2" ]; then
    echo "$1"
    echo "$2" | sed 's/^/  /'
    violations=1
  fi
}

s='[[:space:]]'
# Upper-case SQL anywhere in the code, or SQL of any case at the start of a string.
sql_upper="(^|[^A-Za-z0-9_])(SELECT|PRAGMA|INSERT$s+(INTO|OR)|REPLACE$s+INTO|UPDATE$s+[A-Za-z_]+|DELETE$s+FROM|(CREATE|DROP|ALTER)$s+[A-Z]+|ATTACH$s+DATABASE|VACUUM)($s|\$)"
sql_string="\"$s*(select$s.*$s(from|where)$s|select$s+[0-9*]|pragma$s|insert$s+(into|or)$s|replace$s+into$s|update$s.*${s}set$s|delete$s+from$s|(create|drop|alter)$s+(table|index|view|trigger|virtual)$s|attach$s+database|vacuum)"

# 1. SQL only in crates/core/src/store/.
outside="$(find crates -path '*/src/*' -name '*.rs' ! -path 'crates/core/src/store/*')"
matches="$(
  echo "$outside" | while IFS= read -r file; do
    [ -n "$file" ] || continue
    { grep -nE "$sql_upper" "$file"; grep -niE "$sql_string" "$file"; } |
      grep -vE "^[0-9]+:$s*//" | sort -un | sed "s|^|$file:|"
  done
)"
report "SQL outside crates/core/src/store:" "$matches"
report "SQL file outside crates/core/src/store:" \
  "$(find crates -name '*.sql' ! -path 'crates/core/src/store/*' ! -path '*/target/*')"

# 2. No SQL built from text in store. Newlines are joined so a split macro is seen.
matches="$(
  find crates/core/src/store -name '*.rs' 2>/dev/null | while IFS= read -r file; do
    grep -vE "^$s*//" "$file" | tr '\n' ' ' |
      grep -oiE "(format|format_args|write|writeln|concat)!$s*\([^\"]*\"$s*(select|insert|replace|update|delete|create|drop|alter|pragma|attach|vacuum|with|where|and|or|order$s+by|limit|values)$s[^\"]*" |
      sed "s|^|$file: |"
  done
)"
report "SQL built from text; pass values as parameters:" "$matches"

# 3. Core does not depend on Tauri.
report "crates/core depends on Tauri:" \
  "$(sed 's/#.*//' crates/core/Cargo.toml | grep -nE '(^|[^A-Za-z0-9_-])tauri' | sed 's|^|crates/core/Cargo.toml:|')"

# 4. No HTML inserted in the UI.
if [ -d ui ]; then
  report "HTML inserted in the UI:" "$(
    find ui \( -name node_modules -o -name dist \) -prune -o -type f \
      \( -name '*.ts' -o -name '*.tsx' -o -name '*.js' -o -name '*.jsx' -o -name '*.html' \) \
      -exec grep -nE 'dangerouslySetInnerHTML|innerHTML|outerHTML|insertAdjacentHTML|createContextualFragment|document\.write|srcDoc|srcdoc' /dev/null {} +
  )"
fi

exit "$violations"
