#!/usr/bin/env bash
# Tests scripts/publish.sh with a `gh` that keeps tags and releases in a file. It needs jq.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "${tmp:?}"' EXIT
export STATE="$tmp/state.json" PATH="$tmp/bin:$PATH" GH_REPO=o/r

mkdir "$tmp/bin"
cat > "$tmp/bin/gh" <<'GH'
#!/usr/bin/env bash
# Like GitHub in what publish.sh uses. FAIL_AT is a part of the call that fails.
set -euo pipefail
call="$*"
if [ -n "${FAIL_AT:-}" ] && [[ "$call" == *"$FAIL_AT"* ]]; then
  # An upload that fails leaves a draft.
  if [[ "$call" == "release create"* ]]; then
    jq --arg t "$3" '.releases[$t] = {draft: true, pre: false, files: []}' "$STATE" > "$STATE.new"
    mv "$STATE.new" "$STATE"
  fi
  exit 1
fi
filter=. files=() pre=false latest=auto
args=("$@")
for ((i = 0; i < $#; i++)); do
  case "${args[i]}" in
    --jq) filter="${args[i + 1]}" ;;
    --prerelease) pre=true ;;
    --latest) latest=true ;;
    --latest=false) latest=false ;;
    out/*) files+=("$(basename "${args[i]}")=$(cat "${args[i]}")") ;;
  esac
done
list="$(printf '%s\n' ${files[@]+"${files[@]}"} | jq -R . | jq -sc 'map(select(. != ""))')"
save() { jq "$@" "$STATE" > "$STATE.new" && mv "$STATE.new" "$STATE"; }
case "$call" in
  "api "*"/git/matching-refs/tags/"*)
    jq --arg p "${2##*/tags/}" '[.tags | to_entries[] | select(.key | startswith($p)) |
      {ref: ("refs/tags/" + .key), object: {sha: .value}}]' "$STATE" | jq -r "$filter" ;;
  "api "*"/git/refs "*)
    tag="${4#ref=refs/tags/}"
    jq -e --arg t "$tag" '.tags[$t] == null' "$STATE" > /dev/null
    save --arg t "$tag" --arg s "${6#sha=}" '.tags[$t] = $s' ;;
  "release list "*)
    jq '[.releases | to_entries[] |
      {tagName: .key, isDraft: .value.draft, isPrerelease: .value.pre}]' "$STATE" | jq -r "$filter" ;;
  "release create "*)
    jq -e --arg t "$3" '.tags[$t] != null and .releases[$t] == null' "$STATE" > /dev/null
    save --arg t "$3" --argjson p "$pre" --arg l "$latest" --argjson f "$list" \
      '.releases[$t] = {draft: false, pre: $p, files: $f} | if $l == "true" then .latest = $t else . end' ;;
  "release upload "*)
    save --arg t "$3" --argjson f "$list" \
      '.releases[$t].files |= (map(select(split("=")[0] as $n | $f | all(split("=")[0] != $n))) + $f)' ;;
  "release delete "*) save --arg t "$3" 'del(.releases[$t])' ;;
  *) echo "gh: unknown call: $call" >&2; exit 2 ;;
esac
GH
chmod +x "$tmp/bin/gh"
echo '{"tags": {}, "releases": {}, "latest": null}' > "$STATE"

# publish CHANNEL VERSION COMMIT
publish() {
  local name=feedstone repo
  repo="$(mktemp -d "$tmp/repo.XXXXXX")"
  mkdir "$repo/scripts" "$repo/out"
  cp "$here/publish.sh" "$here/release.mjs" "$repo/scripts/"
  if [ "$1" = dev ]; then name=feedstone-dev; fi
  for file in "$name.dmg" "$name.app.tar.gz" "$name.app.tar.gz.sig" latest.json; do
    echo "$2" > "$repo/out/$file"
  done
  CHANNEL="$1" VERSION="$2" TAG="v$2" PREVIOUS="" GITHUB_SHA="$3" \
    bash "$repo/scripts/publish.sh" > "$tmp/log" 2>&1
}
is() {
  if ! jq -e "$2" "$STATE" > /dev/null; then
    echo "FAIL: $1"; cat "$tmp/log" "$STATE"; exit 1
  fi
  echo "ok: $1"
}
refused() {
  local what="$1"; shift
  cp "$STATE" "$tmp/before"
  if publish "$@"; then echo "FAIL: $what"; exit 1; fi
  if ! cmp -s "$STATE" "$tmp/before"; then echo "FAIL: $what changed something"; exit 1; fi
  echo "ok: $what"
}

publish dev 0.1.0-dev.1 c1
is "the first dev build makes the feed, and is not the latest release" \
  '.latest == null and .releases["dev-feed"].pre and .releases["v0.1.0-dev.1"].pre'
publish stable 0.1.0 c2
is "a stable release is the latest, and has its own feed" \
  '.latest == "v0.1.0" and (.releases["v0.1.0"] | (.pre | not) and (.files | index("latest.json=0.1.0") != null))'
is "it leaves the dev feed alone" \
  '.releases["dev-feed"].files | sort == ["feedstone-dev.dmg=0.1.0-dev.1", "latest.json=0.1.0-dev.1"]'
for n in 3 4 5 6 7 10; do publish dev "0.1.1-dev.$n" "c$n"; done
is "the dev feed follows the newest build" \
  '.latest == "v0.1.0" and (.releases["dev-feed"].files | sort == ["feedstone-dev.dmg=0.1.1-dev.10", "latest.json=0.1.1-dev.10"])'
is "five dev builds, the stable release and the feed stay" \
  '.releases | keys == ["dev-feed", "v0.1.0", "v0.1.1-dev.10", "v0.1.1-dev.4", "v0.1.1-dev.5", "v0.1.1-dev.6", "v0.1.1-dev.7"]'
is "the tags of deleted builds stay" '.tags["v0.1.0-dev.1"] == "c1"'
refused "a version is not published again from another commit" stable 0.1.0 c99

for step in "git/refs" "release create" "release upload dev-feed out/feedstone-dev.dmg" \
  "release upload dev-feed out/latest.json" "release delete"; do
  n=$((${n:-10} + 1))
  if FAIL_AT="$step" publish dev "0.1.1-dev.$n" "c$n"; then echo "FAIL: '$step' did not fail"; exit 1; fi
  publish dev "0.1.1-dev.$n" "c$n"
  is "running again after '$step' failed finishes the release" \
    "(.releases | length == 7) and (.releases[\"v0.1.1-dev.$n\"] | (.draft | not) and .pre) and
      (.releases[\"dev-feed\"].files | index(\"latest.json=0.1.1-dev.$n\") != null)"
done
