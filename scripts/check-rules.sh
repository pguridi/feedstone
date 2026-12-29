#!/usr/bin/env bash
# Checks the project rules that a compiler cannot. Usage: check-rules.sh [ROOT]
# Exits 0 when the tree is clean, 1 on a violation, 2 when it cannot check.
#
# It is a small safety net of text patterns, not a parser: review still counts.
# It does not see:
# - SQL split between variables, or passed through a function or our own macro;
# - push_str or replace called with a variable, when no SQL is written in the call;
# - lower-case SQL that does not start its string, unless a value is compared with it;
# - code after " //" inside a string, or strings confused by a '"' character literal;
# - a renamed Tauri dependency inherited from the root Cargo.toml.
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
# Prints a Rust file as one line without comments, so split strings and macros are seen.
code() {
  sed -E "s,(^|$s)//.*,," "$1" | tr '\n' ' ' | sed -E "s,$s/\*([^*]|\*+[^*/])*\*+/, ,g"
}

# rust_files [CONDITION...]: finds the Rust files that are not tests.
rust_files() {
  find crates -name '*.rs' ! -path 'crates/*/tests/*' ! -path '*/target/*' "$@"
}

# A string literal, and the start of one.
literal='"([^"\\]|\\.)*"'
start="\"[(\\\\[:space:]]*"
name="[^[:space:]\"]+"
# Lower-case SQL looks like English, so it must start a string and have the shape of a statement.
statement="$start(select$s[^\"]*${s}from$s+$name$s*(\"|;|,|\(|(where|join|inner|left|order|group|limit|as)$s)|select$s+(\*|[0-9]+$s*[\";]|[a-z_]+\()|insert$s+(into|or)$s|replace$s+into$s|update$s+$name$s+set$s|delete$s+from$s+$name$s*(\"|;|where$s)|(create|drop|alter)$s+(table|index|view|trigger|virtual)$s|pragma$s|attach$s+database|vacuum$s*(\"|;|into$s))"

# 1. SQL and rusqlite only in crates/core/src/store/. Tests may use both.
upper="(^|[^A-Za-z0-9_<])(SELECT|PRAGMA|INSERT$s+(INTO|OR)|REPLACE$s+INTO|UPDATE$s+[A-Za-z_]+|DELETE$s+FROM|(CREATE|DROP|ALTER)$s+[A-Z]+|ATTACH$s+DATABASE|VACUUM)$s[^\"]*"
rusqlite="(^|[^A-Za-z0-9_])rusqlite([^A-Za-z0-9_]|\$)"
report "SQL or rusqlite outside crates/core/src/store:" "$(
  rust_files ! -path 'crates/core/src/store/*' |
    while IFS= read -r file; do
      text="$(code "$file")"
      {
        echo "$text" | grep -oE "$upper|$rusqlite"
        echo "$text" | grep -oiE "$statement"
      } | sed "s|^|$file: |"
    done
)"
report "SQL file outside crates/core/src/store:" \
  "$(find crates -name '*.sql' ! -path 'crates/core/src/store/*' ! -path '*/target/*')"

# 2. No SQL built from text in store: first find built strings, then keep those with SQL.
built="((format|format_args|write|writeln)!$s*\([^\";]*|(String::from|push_str)\($s*|\[$s*)$literal|$literal$s*(\+|\.(to_string|to_owned|replace)\()"
built_upper="(SELECT|INSERT|REPLACE|UPDATE|DELETE|CREATE|DROP|ALTER|PRAGMA|ATTACH|VACUUM|WITH|FROM|JOIN|WHERE|AND|OR|SET|VALUES|GROUP|ORDER|LIMIT|UNION|RETURNING)"
fragment="$start(select$s+\{|from$s+\{|where$s|(and|or)$s+$name$s*([<>=]|(like|in|is)$s)|(order|group)$s+by$s|limit$s+$name$s*(\"|offset$s)|values$s*\(|with$s+$name$s+as$s)"
compared="[[:alnum:]_)]$s*([<>!]?=|[<>]$s|like$s)$s*'?%?\{"
report "SQL built from text; pass values as parameters:" "$(
  find crates/core/src/store -name '*.rs' 2>/dev/null | while IFS= read -r file; do
    strings="$(code "$file" | grep -oE "$built")"
    {
      echo "$strings" | grep -wE "$built_upper"
      echo "$strings" | grep -iE "$statement|$fragment|$compared"
    } | sort -u | sed "s|^|$file: |"
  done
)"

# 3. Core does not depend on Tauri.
report "crates/core depends on Tauri:" \
  "$(sed 's/#.*//' crates/core/Cargo.toml | grep -nE '(^|[^A-Za-z0-9_-])tauri' | sed 's|^|crates/core/Cargo.toml:|')"

# 4. No HTML inserted by any page or script, or by a script written in Rust. Tests of a crate may
# hold hostile pages.
html='innerHTML|outerHTML|setHTMLUnsafe|insertAdjacentHTML|createContextualFragment|parseFromString|document\.write|srcdoc'
report "HTML inserted in a page:" "$(
  find . \( -name node_modules -o -name dist -o -name target -o -name testset -o -name '.?*' -o -path './crates/*/tests' \) -prune -o \
    -type f \( -name '*.[jt]s' -o -name '*.[jt]sx' -o -name '*.[cm][jt]s' -o -name '*.htm' -o -name '*.html' -o -name '*.xhtml' -o -name '*.svg' \) \
    -exec grep -niE "$html" /dev/null {} + |
    sed 's|^\./||'
  rust_files -exec grep -liE "$html" {} + |
    while IFS= read -r file; do
      code "$file" | grep -oiE "$html" | sed "s|^|$file: |"
    done
)"

# 5. The lints for text outside the locale files and for the size of letters stay on. A comment without a rule turns off all.
if [ -d ui/src ]; then
  report "A rule of our own turned off:" \
    "$(grep -rnE "no-literal-text|letters-in-rem|eslint-disable(-next-line|-line)?$s*(\*/|--|\$)" ui/src)"
fi

# 6. Every file of tests belongs to the program. Without its `mod` line in main.rs it would never run.
report "A file of tests that main.rs does not name:" "$(
  for file in crates/*/tests/it/*.rs crates/*/tests/it/*/mod.rs; do
    module="${file#crates/*/tests/it/}"
    module="${module%.rs}"
    module="${module%/mod}"
    [ -e "$file" ] && [ "$module" != main ] || continue
    grep -qx "mod $module;" "${file%%/it/*}/it/main.rs" || echo "$file"
  done
)"

# 7. A folder of a test goes with it, also when it fails. The helpers see to that: `folder.rs` beside the
# tests of each crate, `scripts/test-folder.mjs`. Tests inside the crates count too.
report "A temporary folder that nobody may remove; use the helper of the tests:" "$(
  find crates -name '*.rs' ! -path '*/target/*' ! -path 'crates/*/examples/*' ! -path 'crates/*/tests/*/folder.rs' \
    -exec grep -nE '(^|[^[:alnum:]_])(temp_dir\(|tempfile::)' /dev/null {} +
  find scripts -name '*.mjs' ! -name test-folder.mjs ! -path '*/node_modules/*' \
    -exec grep -nE 'mkdtemp|tmpdir\(' /dev/null {} + 2>/dev/null
)"

exit "$violations"
