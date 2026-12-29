#!/usr/bin/env bash
# Tests scripts/check-rules.sh against small trees made in a temporary folder.
set -u

here="$(cd "$(dirname "$0")" && pwd)"
check="$here/check-rules.sh"
tmp="$(mktemp -d "${TMPDIR:-/tmp}/feedstone.XXXXXX")"
trap 'rm -rf "$tmp"' EXIT
failures=0

if [ ! -f "$check" ]; then
  echo "FAIL: $check not found"
  exit 1
fi

# Makes a tree that breaks no rule and prints its path.
clean_tree() {
  local root
  root="$(mktemp -d "$tmp/tree XXXXXX")"
  mkdir -p "$root/crates/core/src/store" "$root/crates/core/src/fetch" "$root/ui/src"
  cat > "$root/crates/core/Cargo.toml" <<'TOML'
[package]
name = "feedstone-core" # must not depend on tauri

[dependencies]
url = "2"
TOML
  cat > "$root/crates/core/src/store/articles.rs" <<'RUST'
pub const GET: &str = "SELECT title FROM article WHERE id = ?1";
pub fn backup_name(version: u32) -> String {
    format!("backup-{version}.db")
}
RUST
  cat > "$root/crates/core/src/fetch/client.rs" <<'RUST'
// SELECT is only mentioned in this comment.
pub const TAGS: [&str; 2] = ["select", "option"];
RUST
  echo 'export const Title = () => <h1>{title}</h1>;' > "$root/ui/src/title.tsx"
  echo "$root"
}

# expect STATUS NAME ROOT [TEXT]: TEXT must appear in the output.
expect() {
  local output status problem=""
  output="$(bash "$check" "$3" 2>&1)"
  status=$?
  if [ "$status" -ne "$1" ]; then
    problem="expected exit $1, got $status"
  elif [[ "$output" != *"${4:-}"* ]]; then
    problem="output does not mention $4"
  fi
  if [ -n "$problem" ]; then
    echo "FAIL: $2: $problem"
    echo "$output" | sed 's/^/    /'
    failures=$((failures + 1))
  else
    echo "ok: $2"
  fi
}

# tree_with FILE: writes standard input to FILE in a clean tree and sets root.
tree_with() {
  root="$(clean_tree)"
  mkdir -p "$(dirname "$root/$1")"
  cat > "$root/$1"
}
# rejects NAME FILE and accepts NAME FILE: check standard input as FILE.
rejects() {
  tree_with "$2"
  expect 1 "$1" "$root" "$2"
}
accepts() {
  tree_with "$2"
  expect 0 "$1" "$root"
}

expect 0 "clean tree with a parameterised query" "$(clean_tree)"
expect 2 "folder without crates/core" "$tmp/nowhere"

rejects "SQL outside store" crates/core/src/fetch/x.rs <<'EOT'
const Q: &str = "SELECT 1";
EOT
rejects "lower-case SQL outside store" crates/core/src/fetch/x.rs <<'EOT'
const Q: &str = "delete from article";
EOT
rejects "SQL on its own line outside store" crates/core/src/fetch/x.rs <<'EOT'
const Q: &str = "
    INSERT INTO article (id) VALUES (?1)";
EOT
rejects "SQL in another crate" crates/desktop/src/main.rs <<'EOT'
const Q: &str = "SELECT 1";
EOT
rejects "SQL file outside store" crates/core/src/fetch/x.sql <<'EOT'
select 1;
EOT
rejects "SQL built with format!" crates/core/src/store/x.rs <<'EOT'
fn q(x: &str) -> String { format!("SELECT {x}") }
EOT
rejects "SQL built with format! over several lines" crates/core/src/store/x.rs <<'EOT'
fn q(x: &str) -> String {
    format!(
        "SELECT title FROM article WHERE id = {}",
        x
    )
}
EOT
rejects "tauri dependency in core" crates/core/Cargo.toml <<'EOT'
[dependencies]
tauri = "2"
EOT
rejects "tauri dependency table in core" crates/core/Cargo.toml <<'EOT'
[dependencies.tauri]
version = "2"
EOT
rejects "renamed tauri dependency in core" crates/core/Cargo.toml <<'EOT'
[dependencies]
shell = { package = "tauri", version = "2" }
EOT
rejects "dangerouslySetInnerHTML" ui/src/x.tsx <<'EOT'
export const X = () => <p dangerouslySetInnerHTML={{ __html: x }} />;
EOT
rejects "innerHTML" ui/src/x.ts <<'EOT'
element.innerHTML = x;
EOT

# Text built into SQL inside store.
rejects "query extended with format!" crates/core/src/store/x.rs <<'EOT'
const GET: &str = "SELECT title FROM article";
fn q(id: &str) -> String { format!("{GET} WHERE id = '{id}'") }
EOT
rejects "format! with a line continuation" crates/core/src/store/x.rs <<'EOT'
fn q(id: &str) -> String {
    format!(
        "\
        SELECT title FROM article WHERE id = '{id}'"
    )
}
EOT
rejects "lower-case format! with a line continuation" crates/core/src/store/x.rs <<'EOT'
fn q(id: &str) -> String {
    format!(
        "\
        select title from {id}"
    )
}
EOT
rejects "SQL after an escaped quote" crates/core/src/store/x.rs <<'EOT'
fn q(x: &str) -> String { format!("\"{x}\" IN (SELECT id FROM article)") }
EOT
rejects "subquery in format!" crates/core/src/store/x.rs <<'EOT'
fn q(x: &str) -> String { format!("(SELECT {x})") }
EOT
rejects "EXPLAIN in format!" crates/core/src/store/x.rs <<'EOT'
fn q(x: &str) -> String { format!("EXPLAIN QUERY PLAN SELECT {x}") }
EOT
rejects "comparison in format!" crates/core/src/store/x.rs <<'EOT'
fn q(x: &str) -> String { format!("title = {x}") }
EOT
rejects "lower-case select in format!" crates/core/src/store/x.rs <<'EOT'
fn q(x: &str) -> String { format!("select {x}") }
EOT
rejects "lower-case limit in format!" crates/core/src/store/x.rs <<'EOT'
fn q(n: &str) -> String { format!("limit {n}") }
EOT
rejects "SQL built with write!" crates/core/src/store/x.rs <<'EOT'
fn q(s: &mut String, x: &str) { write!(s, "SELECT {x}").unwrap(); }
EOT
rejects "SQL built with replace" crates/core/src/store/x.rs <<'EOT'
fn q(x: &str) -> String { "SELECT title FROM article WHERE id = X".replace("X", x) }
EOT
rejects "SQL built with join" crates/core/src/store/x.rs <<'EOT'
fn q(x: &str) -> String { ["SELECT title FROM article WHERE id =", x].join(" ") }
EOT
rejects "SQL built with +" crates/core/src/store/x.rs <<'EOT'
fn q(x: &str) -> String { "SELECT title FROM article WHERE id = ".to_string() + x }
EOT
rejects "SQL added with +" crates/core/src/store/x.rs <<'EOT'
fn q(base: String, x: &str) -> String { base + " WHERE id = " + x }
EOT
rejects "SQL built with push_str" crates/core/src/store/x.rs <<'EOT'
fn q(s: &mut String, x: &str) { s.push_str(" WHERE id = "); s.push_str(x); }
EOT

# SQL and rusqlite outside store.
rejects "lower-case SQL over several lines" crates/core/src/fetch/x.rs <<'EOT'
const Q: &str = "select title
    from article";
EOT
rejects "SQL in an example" crates/core/examples/read.rs <<'EOT'
const Q: &str = "SELECT 1";
EOT
rejects "rusqlite outside store" crates/core/src/fetch/x.rs <<'EOT'
use rusqlite::Connection;
EOT
rejects "rusqlite in an example" crates/core/examples/read.rs <<'EOT'
fn main() { let _ = rusqlite::Connection::open("x"); }
EOT
accepts "rusqlite and SQL in a test" crates/core/tests/common/mod.rs <<'EOT'
fn count(c: &rusqlite::Connection) { c.execute("SELECT 1", []); }
EOT
accepts "rusqlite in store" crates/core/src/store/x.rs <<'EOT'
use rusqlite::Connection;
EOT

# Ordinary text.
accepts "sentences and comments outside store" crates/core/src/fetch/x.rs <<'EOT'
const A: [&str; 6] = [
    "select the longest text from the page",
    "Select your country from the list",
    "delete from the list",
    "update the feed and set the date",
    "Vacuum cleaners reviewed",
    "<SELECT name=x><OPTION>a</OPTION></SELECT>",
];
const N: u32 = 1; // SELECT is only a word here, and so is rusqlite
/* SELECT is only
   a word here */
EOT
accepts "messages in store" crates/core/src/store/x.rs <<'EOT'
fn a(f: &mut Formatter, e: &str, n: u32) {
    write!(f, "update failed: {e}");
    write!(f, "with {n} rows");
    format!("limit {n} exceeded");
}
const Q: &str = concat!("SELECT title FROM article ", "WHERE id = ?1");
EOT
rejects "SQL between strings that look like comment marks" crates/core/src/fetch/x.rs <<'EOT'
const A: &str = "text/html, */*";
const Q: &str = "SELECT 1";
const B: &str = "*/*";
EOT

# HTML in the UI.
rejects "setHTMLUnsafe" ui/src/x.ts <<'EOT'
element.setHTMLUnsafe(x);
EOT
rejects "innerHTML in an .mjs file" ui/src/x.mjs <<'EOT'
element.innerHTML = x;
EOT

# HTML inserted by a page or script outside the UI, such as the player page.
rejects "innerHTML in a page of the desktop crate" crates/desktop/src/player.html <<'EOT'
<script>document.body.innerHTML = location.hash;</script>
EOT
rejects "innerHTML in a script at the root" tools/x.js <<'EOT'
element.innerHTML = x;
EOT
for name in icon.svg page.htm page.xhtml module.mts module.cts module.cjs; do
  rejects "innerHTML in $name" "ui/public/$name" <<'EOT'
element.innerHTML = x;
EOT
done
rejects "parseFromString" ui/src/x.ts <<'EOT'
new DOMParser().parseFromString(x, "text/html");
EOT
rejects "innerHTML in a script written in Rust" crates/desktop/src/player.rs <<'EOT'
const SCRIPT: &str = "
    document.body.innerHTML = location.hash";
EOT
accepts "innerHTML in a Rust comment" crates/desktop/src/player.rs <<'EOT'
// Never set innerHTML here.
EOT
accepts "hostile pages used by tests" crates/core/tests/pages/x.html <<'EOT'
<script>document.body.innerHTML = 1;</script>
EOT
accepts "installed packages and build output" ui/node_modules/x/x.js <<'EOT'
element.innerHTML = x;
EOT
accepts "Rust build output" target/doc/x.js <<'EOT'
element.innerHTML = x;
EOT

# The lint for text outside the locale files.
rejects "no-literal-text turned off" ui/src/x.tsx <<'EOT'
// eslint-disable-next-line react-hooks/refs, feedstone/no-literal-text -- only this once
EOT
rejects "no-literal-text turned off for a file" ui/src/x.tsx <<'EOT'
/* eslint feedstone/no-literal-text: "off" */
EOT
rejects "letters-in-rem turned off" ui/src/x.tsx <<'EOT'
// eslint-disable-next-line feedstone/letters-in-rem -- only this once
EOT
rejects "every lint rule turned off" ui/src/x.tsx <<'EOT'
/* eslint-disable */
EOT
rejects "every lint rule turned off with a reason" ui/src/x.tsx <<'EOT'
// eslint-disable-next-line -- only this once
EOT
rejects "rules turned off in a comment over several lines" ui/src/x.tsx <<'EOT'
/* eslint-disable
   feedstone/no-literal-text */
EOT
accepts "another lint rule turned off" ui/src/x.tsx <<'EOT'
// eslint-disable-next-line react-hooks/incompatible-library -- nothing is memoised here
EOT

rejects "a file of tests that never runs" crates/core/tests/it/store.rs <<'EOT'
#[test]
fn never_runs() {}
EOT
rejects "a folder of tests that never runs" crates/core/tests/it/store/mod.rs <<'EOT'
#[test]
fn never_runs() {}
EOT
# Tests clean up after themselves.
rejects "a temporary folder made by a test" crates/core/tests/common/x.rs <<'EOT'
let folder = std::env::temp_dir().join("feedstone");
EOT
rejects "a temporary folder made by a test inside a crate" crates/desktop/src/x.rs <<'EOT'
let folder = env::temp_dir();
EOT
rejects "a temporary folder made by a test of a script" scripts/x.test.mjs <<'EOT'
const folder = mkdtempSync(join(tmpdir(), "feedstone-"));
EOT
rejects "a temporary folder made without the helper" crates/desktop/tests/it/x.rs <<'EOT'
let folder = tempfile::tempdir().unwrap();
EOT
accepts "the helper of the tests" crates/core/tests/it/common/folder.rs <<'EOT'
let folder = tempfile::tempdir().unwrap();
EOT

root="$(clean_tree)"
mkdir -p "$root/crates/core/tests/it"
echo 'mod store;' > "$root/crates/core/tests/it/main.rs"
touch "$root/crates/core/tests/it/store.rs"
expect 0 "a file of tests that main.rs names" "$root"

if [ "$failures" -gt 0 ]; then
  echo "$failures failed"
  exit 1
fi
echo "all passed"
