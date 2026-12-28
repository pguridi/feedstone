#!/usr/bin/env bash
# Publishes what is in out/ as a release on GitHub. Only release.yml runs it, with CHANNEL, VERSION,
# TAG, PREVIOUS (the last stable tag, or nothing), GH_REPO and GITHUB_SHA.
# It can run again after a failure at any point.
set -euo pipefail
cd "$(dirname "$0")/.."

releases() { gh release list --limit 1000 --json tagName,isPrerelease,isDraft; }

# A run that is started again keeps its old version. By now a newer one can be out, and this one
# would become the newest download, or the dev feed would name it.
list="$(releases)"
newer="$(node scripts/release.mjs newer "$TAG" <<< "$list")"
if [ -n "$newer" ]; then
  echo "publish: $newer is already out, so $TAG is too old to publish. Nothing was changed." >&2
  exit 1
fi

# make_tag TAG: makes a tag for this commit. GitHub can refuse that when the workflow files of the
# commit differ from those of the default branch: see "When GitHub refuses the tag" in
# docs/releases.md. A tag that somebody made by hand for this commit is used as it is.
make_tag() {
  if ! gh api "repos/$GH_REPO/git/refs" -f ref="refs/tags/$1" -f sha="$GITHUB_SHA" --silent; then
    echo "publish: the tag $1 could not be made. If GitHub says that the token may not do it, see" \
      "\"When GitHub refuses the tag\" in docs/releases.md." >&2
    return 1
  fi
}

# commit_of TAG: prints the commit of a tag, or nothing.
commit_of() {
  gh api "repos/$GH_REPO/git/matching-refs/tags/$1" \
    --jq ".[] | select(.ref == \"refs/tags/$1\") | .object.sha"
}

existing="$(commit_of "$TAG")"
if [ -z "$existing" ]; then
  make_tag "$TAG"
elif [ "$existing" != "$GITHUB_SHA" ]; then
  echo "publish: $TAG is already another commit, and no version is published twice" >&2
  exit 1
fi

# state TAG: prints "draft", "published" or nothing, from $list.
state() {
  jq -r --arg tag "$1" \
    '.[] | select(.tagName == $tag) | if .isDraft then "draft" else "published" end' <<< "$list"
}

found="$(state "$TAG")"
case "$found" in
  published) echo "publish: $TAG is already published" ;;
  *)
    # A draft is what is left of an upload that failed.
    if [ -n "$found" ]; then gh release delete "$TAG" --yes; fi
    if [ "$CHANNEL" = stable ]; then
      gh release create "$TAG" out/*.dmg out/*.app.tar.gz out/latest.json --verify-tag --latest \
        --title "feedstone $VERSION" --generate-notes ${PREVIOUS:+--notes-start-tag "$PREVIOUS"}
    else
      gh release create "$TAG" out/*.dmg out/*.app.tar.gz out/latest.json --verify-tag --prerelease --latest=false \
        --title "feedstone Dev $VERSION" --notes "Made from the commit $GITHUB_SHA."
    fi
    ;;
esac

if [ "$CHANNEL" = dev ]; then
  # Dev builds are prereleases, and GitHub has no address for the newest one. This release is it.
  found="$(state dev-feed)"
  if [ -z "$found" ]; then
    existing="$(commit_of dev-feed)"
    if [ -z "$existing" ]; then make_tag dev-feed; fi
    gh release create dev-feed --verify-tag --prerelease --latest=false --title "Newest dev build" \
      --notes "The newest dev build, always at the same address. The installed dev apps read latest.json."
  fi
  # The feed comes last: the apps look only at it.
  gh release upload dev-feed out/*.dmg --clobber
  gh release upload dev-feed out/latest.json --clobber

  # The tags stay, so that no number is used twice.
  list="$(releases)"
  old="$(node scripts/release.mjs prune <<< "$list")"
  for tag in $old; do gh release delete "$tag" --yes; done
fi
