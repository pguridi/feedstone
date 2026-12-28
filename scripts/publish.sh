#!/usr/bin/env bash
# Publishes what is in out/ as a release on GitHub. Only release.yml runs it, with CHANNEL, VERSION,
# TAG, PREVIOUS (the last stable tag, or nothing), GH_REPO and GITHUB_SHA.
# It can run again after a failure at any point.
set -euo pipefail
cd "$(dirname "$0")/.."

# make_tag TAG: makes a tag for this commit. The token of a workflow may not make a release with a
# new tag when the workflows differ from those of the default branch, but it can use one that exists.
make_tag() {
  gh api "repos/$GH_REPO/git/refs" -f ref="refs/tags/$1" -f sha="$GITHUB_SHA" --silent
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

# state TAG: prints "draft", "published" or nothing.
state() {
  gh release list --limit 1000 --json tagName,isDraft \
    --jq ".[] | select(.tagName == \"$1\") | if .isDraft then \"draft\" else \"published\" end"
}

case "$(state "$TAG")" in
  published) echo "publish: $TAG is already published" ;;
  *)
    # A draft is what is left of an upload that failed.
    if [ -n "$(state "$TAG")" ]; then gh release delete "$TAG" --yes; fi
    if [ "$CHANNEL" = stable ]; then
      gh release create "$TAG" out/*.dmg out/*.app.tar.gz out/latest.json --verify-tag --latest \
        --title "feedstone $VERSION" --generate-notes ${PREVIOUS:+--notes-start-tag "$PREVIOUS"}
    else
      gh release create "$TAG" out/*.dmg out/*.app.tar.gz --verify-tag --prerelease --latest=false \
        --title "feedstone Dev $VERSION" --notes "Made from the commit $GITHUB_SHA."
    fi
    ;;
esac

if [ "$CHANNEL" = dev ]; then
  # Dev builds are prereleases, and GitHub has no address for the newest one. This release is it.
  if [ -z "$(state dev-feed)" ]; then
    if [ -z "$(commit_of dev-feed)" ]; then make_tag dev-feed; fi
    gh release create dev-feed --verify-tag --prerelease --latest=false --title "Newest dev build" \
      --notes "The newest dev build, always at the same address. The installed dev apps read latest.json."
  fi
  # The feed comes last: the apps look only at it.
  gh release upload dev-feed out/*.dmg --clobber
  gh release upload dev-feed out/latest.json --clobber

  # The tags stay, so that no number is used twice.
  gh release list --limit 1000 --json tagName,isPrerelease,isDraft | node scripts/release.mjs prune |
    while IFS= read -r tag; do gh release delete "$tag" --yes; done
fi
