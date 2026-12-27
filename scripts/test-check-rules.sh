#!/usr/bin/env bash
# Tests scripts/check-rules.sh against small trees made in a temporary folder.
set -u

here="$(cd "$(dirname "$0")" && pwd)"
check="$here/check-rules.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0

if [ ! -f "$check" ]; then
  echo "FAIL: $check not found"
  exit 1
fi

# Makes a tree that breaks no rule and prints its path.
clean_tree() {
  local root="$tmp/$1"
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
  local output status
  output="$(bash "$check" "$3" 2>&1)"
  status=$?
  if [ "$status" -ne "$1" ]; then
    echo "FAIL: $2: expected exit $1, got $status"
    echo "$output" | sed 's/^/    /'
    failures=$((failures + 1))
  elif [ -n "${4:-}" ] && [[ "$output" != *"$4"* ]]; then
    echo "FAIL: $2: output does not mention $4"
    echo "$output" | sed 's/^/    /'
    failures=$((failures + 1))
  else
    echo "ok: $2"
  fi
}

# rejects NAME FILE: writes standard input to FILE in a clean tree.
count=0
rejects() {
  count=$((count + 1))
  local root
  root="$(clean_tree "bad $count")"
  mkdir -p "$(dirname "$root/$2")"
  cat > "$root/$2"
  expect 1 "$1" "$root" "$2"
}

expect 0 "clean tree with a parameterised query" "$(clean_tree clean)"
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

if [ "$failures" -gt 0 ]; then
  echo "$failures failed"
  exit 1
fi
echo "all passed"
