# Releases

A push to `develop` publishes a dev build. A push to `main` publishes a stable release. The installed apps find them, and update when their user restarts them.

| | Stable | Dev | Local |
|---|---|---|---|
| App | feedstone | feedstone Dev, with an orange icon | feedstone Local |
| Made from | `main` | `develop` | your own checkout |
| Version | `0.2.0`, from `Cargo.toml` | `0.2.0-dev.191` | from `Cargo.toml` |
| Data, in `~/Library/Application Support/` | `dev.feedstone.app` | `dev.feedstone.app.dev` | `dev.feedstone.app.local` |
| Updates from | `releases/latest/download/latest.json` | `releases/download/dev-feed/latest.json` | nowhere |

They are three separate apps and can run side by side. Each starts empty and never touches the data of another. Only one copy of each runs at a time, because it locks `feedstone.lock` in its folder. A second start waits up to 10 seconds for the first to end, as after an update, and then ends with one line on stderr. `pnpm tauri dev` shares the folder of feedstone Local, so quit that app first, also when it runs without a window. The identifier decides the channel, in `crates/desktop/src/channel.rs`; the differences are in `crates/desktop/channels/`.

## Before the first release

Only the owner can do this, and only once. Do the steps in this order: as long as a channel has no public key in the app, its release workflow stops at `plan`, says which key is missing, and publishes nothing.

Each channel has its own key and its own environment, so that a push to `develop` cannot sign anything for the stable apps. `develop` is the default branch.

The commands follow GitHub's documentation, but were not run before. Run them in the folder of the repo, with `gh` logged in as the owner. They print no private key and no password, and leave neither in the history of the shell: passwords are only typed when asked.

**Use zsh, and paste one block at a time.** Wait until a block has ended before you paste the next one. A command that asks for a password can take the next pasted line as its answer, and what you type after that would be on the screen and in the history. So each command that asks for something has a block of its own.

**1. Merge the workflows without a key**, into `develop` and then from `develop` into `main`. "Release" turns red at `plan` both times. That is right: nothing is published, no version is used up, and both branches now have the same workflow files.

**2. Protect the branches and the tags.** Whoever can push to a branch can publish to the installed apps of its channel. Nobody may move or delete a version tag; the workflow must still be able to make one.

```sh
gh api repos/pguridi/feedstone/rulesets --input - <<'JSON'
{ "name": "develop", "target": "branch", "enforcement": "active",
  "conditions": { "ref_name": { "include": ["refs/heads/develop"], "exclude": [] } },
  "rules": [
    { "type": "deletion" }, { "type": "non_fast_forward" },
    { "type": "pull_request", "parameters": {
      "required_approving_review_count": 0, "dismiss_stale_reviews_on_push": false,
      "require_code_owner_review": false, "require_last_push_approval": false,
      "required_review_thread_resolution": false } },
    { "type": "required_status_checks", "parameters": {
      "strict_required_status_checks_policy": false, "required_status_checks": [
        { "context": "test (macos-latest)" }, { "context": "test (ubuntu-latest)" },
        { "context": "test (windows-latest)" }, { "context": "checks" },
        { "context": "ui" }, { "context": "desktop" } ] } } ] }
JSON
gh api repos/pguridi/feedstone/rulesets --input - <<'JSON'
{ "name": "main", "target": "branch", "enforcement": "active",
  "conditions": { "ref_name": { "include": ["refs/heads/main"], "exclude": [] } },
  "rules": [
    { "type": "deletion" }, { "type": "non_fast_forward" },
    { "type": "pull_request", "parameters": {
      "allowed_merge_methods": ["merge"],
      "required_approving_review_count": 0, "dismiss_stale_reviews_on_push": false,
      "require_code_owner_review": false, "require_last_push_approval": false,
      "required_review_thread_resolution": false } },
    { "type": "required_status_checks", "parameters": {
      "strict_required_status_checks_policy": false, "required_status_checks": [
        { "context": "test (macos-latest)" }, { "context": "test (ubuntu-latest)" },
        { "context": "test (windows-latest)" }, { "context": "checks" },
        { "context": "ui" }, { "context": "desktop" }, { "context": "version" } ] } } ] }
JSON
gh api repos/pguridi/feedstone/rulesets --input - <<'JSON'
{ "name": "versions", "target": "tag", "enforcement": "active",
  "conditions": { "ref_name": { "include": ["refs/tags/v*"], "exclude": [] } },
  "rules": [ { "type": "deletion" }, { "type": "update" } ] }
JSON
```

Leave "immutable releases" off: the files of `dev-feed` are replaced with every dev build.

**3. Make the two keys**, outside the repo.

```sh
npm ci --ignore-scripts --prefix scripts/signer
mkdir -m 700 ~/feedstone-keys
```

Each of these asks for a password, twice. Take two long, different ones from a password manager.

```sh
scripts/signer/node_modules/.bin/tauri signer generate -w ~/feedstone-keys/dev.key
```

```sh
scripts/signer/node_modules/.bin/tauri signer generate -w ~/feedstone-keys/stable.key
```

**4. Back them up, and prove that the backup opens.** Attach the files `dev.key` and `stable.key` to entries in the password manager, next to their passwords. GitHub never shows a secret again, so this is the only copy. Then make a new folder:

```sh
mkdir -m 700 ~/feedstone-keys/restored
```

Save both files from the password manager into it, with the same names. Then run these, and copy the passwords from the password manager when asked:

```sh
scripts/prove-key.sh ~/feedstone-keys/restored/dev.key ~/feedstone-keys/dev.key.pub
```

```sh
scripts/prove-key.sh ~/feedstone-keys/restored/stable.key ~/feedstone-keys/stable.key.pub
```

Both must say `prove-key: ok`. Do not go on before they do.

**5. Make the two environments**, each open to one branch only.

```sh
gh api -X PUT repos/pguridi/feedstone/environments/release-dev --input - <<'JSON'
{ "deployment_branch_policy": { "protected_branches": false, "custom_branch_policies": true } }
JSON
gh api repos/pguridi/feedstone/environments/release-dev/deployment-branch-policies -f name=develop -f type=branch
gh api -X PUT repos/pguridi/feedstone/environments/release-stable --input - <<'JSON'
{ "deployment_branch_policy": { "protected_branches": false, "custom_branch_policies": true } }
JSON
gh api repos/pguridi/feedstone/environments/release-stable/deployment-branch-policies -f name=main -f type=branch
```

Check it. Each must print one line, `branch develop` and `branch main`:

```sh
gh api repos/pguridi/feedstone/environments/release-dev/deployment-branch-policies --jq '.branch_policies[] | "\(.type) \(.name)"'
gh api repos/pguridi/feedstone/environments/release-stable/deployment-branch-policies --jq '.branch_policies[] | "\(.type) \(.name)"'
```

**6. Only then add the secrets**, from the restored files.

```sh
gh secret set TAURI_SIGNING_PRIVATE_KEY --repo pguridi/feedstone --env release-dev < ~/feedstone-keys/restored/dev.key
gh secret set TAURI_SIGNING_PRIVATE_KEY --repo pguridi/feedstone --env release-stable < ~/feedstone-keys/restored/stable.key
```

These two ask for the password of the key, and do not show it. First dev, then stable:

```sh
gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD --repo pguridi/feedstone --env release-dev
```

```sh
gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD --repo pguridi/feedstone --env release-stable
```

Check that the repo itself has no secret, because every branch could use it:

```sh
gh secret list --repo pguridi/feedstone
```

It must say `no secrets found`. Into a file or a pipe it prints nothing.

**7. Put the public keys into the app**, in a pull request to `develop` that changes no workflow file. `set-key` refuses a private key. Both keys can go in together: stable is only released by a merge into `main`.

```sh
git switch -c public-keys origin/develop
node scripts/release.mjs set-key dev ~/feedstone-keys/dev.key.pub
node scripts/release.mjs set-key stable ~/feedstone-keys/stable.key.pub
git diff --stat
```

Only the two files in `crates/desktop/channels/` may show up. Before the commit, prove once more that the backup belongs to what the app will accept:

```sh
scripts/prove-key.sh ~/feedstone-keys/restored/dev.key dev
```

```sh
scripts/prove-key.sh ~/feedstone-keys/restored/stable.key stable
```

**8. Merge it.** This publishes the first dev build. Check that the run is green, install the dev app from the [newest dev build](https://github.com/pguridi/feedstone/releases/tag/dev-feed), and let it take a second one.

**9. Delete the keys from the computer.** They are in the password manager and on GitHub.

```sh
rm ~/feedstone-keys/dev.key ~/feedstone-keys/stable.key ~/feedstone-keys/restored/dev.key ~/feedstone-keys/restored/stable.key
```

**10. Merge `develop` into `main`** when you want the first stable release. It can be 0.1.0.

### When GitHub refuses the tag

GitHub does not let the token of a workflow touch a commit whose files in `.github/workflows/` differ from those of the default branch. Its documentation says so for releases; for making a tag, others have seen the same. A release for a tag that exists is allowed. So the job `publish` can only fail at its first change, the tag, and then nothing is published.

What we expect from the documentation, and the first real run of each channel proves:

- **Dev works.** `develop` is the default branch, so a dev commit is compared with its own branch. Only when two pushes follow each other closely, and the second one changes a workflow, can the first one fail. The second one then brings its changes too.
- **Stable works in the usual case.** Right after a merge of `develop` into `main`, both have the same workflow files. It is not a problem that `develop` was ahead before.
- **Stable fails** when a change of a workflow reaches `develop` between that merge and the end of the release, about 20 minutes, or before somebody runs a failed release again. So do not merge a change of a workflow while a stable release runs.

The way out works for both channels, needs no secret, and uses up no version: make the tag by hand, and run the job again. `publish` uses a tag that exists, if it is of the same commit. Take the tag and the commit from the failed run:

```sh
git fetch origin
git push origin COMMIT:refs/tags/vVERSION
gh run rerun RUN_ID --failed
```

If this happens often, the lasting way is a deploy key: an SSH key with write access to this repo only, as one more secret, which `publish` uses for nothing but the tag. GitHub's rule is about the token of a workflow, not about such keys. We do not have one, because it can also write to every branch that is not protected.

## A stable release

1. On `develop`, change `version` in the root `Cargo.toml`, run `cargo check` to update `Cargo.lock`, and commit both. Dev builds then count towards that version.
2. Open a pull request from `develop` to `main`. The check `version` fails if that version is not newer than the last release.
3. Merge it with a merge commit, not squashed, so that both branches keep the same history. The workflow does the rest.

Every merge into `main` is a release, so each one needs a new version. No version is ever published twice, and that is why the tags of deleted releases stay.

After a release, dev builds count towards the next patch version until `Cargo.toml` names another one.

## What the workflow does

`.github/workflows/release.yml` runs these jobs. Runs on the same branch wait for each other.

1. `ci`: everything a pull request runs, and the tests named `heavy_` on all three systems. Nothing is built for release if it fails.
2. `plan`: checks that the channel has its key, and decides the version (`scripts/release.mjs`). When it refuses, the run ends.
3. `build`: builds the app and its dmg without any secret and without a cache, and checks them (`scripts/check-app.sh`).
4. `sign`: the only job with a key, that of its own channel. It installs only the signer (`scripts/signer/`), signs the package together with its version, and checks the result against the public key in the app.
5. `publish`: the only job that may write to the repo (`scripts/publish.sh`). For dev it then moves the feed, and deletes all but the newest 5 dev builds.

`sign` and `publish` only take the files that `build` made, by their hash, and stop when there is any other file.

If a job fails, use "Re-run failed jobs". It finishes what was left, unless something newer of the channel is out by then: `publish` then stops before it changes anything, and there is nothing to do, because the newer one has these changes too. "Re-run all jobs" of a version that is already out stops at `plan`.

## When a release is bad

**The usual way: publish a newer one.** Revert the change on `develop`. The next dev build has it. Never take out a migration that an app has run: revert only the code around it, or the new build refuses every library that has it. For stable, also raise the version, and merge into `main`. The apps never install an older version, so this is the only way to reach those who already updated.

**To stop it from spreading**, before the fix is ready:
- Stable: delete the release on GitHub, but keep its tag. `latest` is then the release before. Apps that have downloaded the bad one but not restarted drop it at their next check.
- Dev: put the feed back to a good build. Each dev release keeps its own `latest.json`:

  ```sh
  mkdir ~/good-build
  gh release download v0.2.0-dev.190 --repo pguridi/feedstone --dir ~/good-build
  gh release upload dev-feed ~/good-build/latest.json ~/good-build/feedstone-dev-macos-apple-silicon.dmg --repo pguridi/feedstone --clobber
  ```


**To go back by hand**, install the dmg of an older release over the app. If the newer version had changed the database, the older one says so, leaves the data untouched, and offers to look for updates.

## If a key is lost or stolen

Each key is only for the apps of its channel. The other channel goes on as before.

**Lost:** the installed apps of the channel accept no other key, so they can never update again. Make a new key for it as above, release with it, and everyone installs the new dmg by hand, once. Their data stays.

**Stolen:** whoever has it also needs to publish in this repo, or to break HTTPS, before an installed app takes anything from them. Replace the key in the same way at once, and replace the secret.

## What an app checks

It looks at the start and every 4 hours, unless that is turned off in Settings, and when the user asks. It refuses:

- an address without HTTPS, also after a redirect, and a package from another site than the feed;
- a package whose signature is missing, or is not by the key of its channel;
- a version that is not newer, or is not the one that was signed;
- a package with another app inside, such as that of the other channel, or with another version;
- a package that could be unpacked as something else: a repeated file, a path or link that leads out of the app, or a path that goes through a link.

Nothing is installed until the user restarts. The restart waits for a refresh and for a write to end, but not for a download. If another copy of the app has already installed a newer version, that one starts.

The request says nothing about the user. GitHub sees the internet address, the time, and `feedstone/0.1`, which is the same for everyone.

Not prevented: whoever controls the releases on GitHub can keep an update back. They cannot make the app take one that is not ours.

## What macOS asks

The app is signed only ad hoc (`signingIdentity: "-"`), not by Apple. So macOS blocks the first start of an app from a dmg, and the user chooses "Open Anyway" once, for each of the two apps.

**An update does not ask again.** Tried on macOS 26.5 with both channels, on 2026-12-27: the old app had the mark of a download that the user had allowed, the updated app has no such mark, and the system opened it without a question. macOS asks about files that a browser marked as downloaded, and feedstone does not mark what it downloads. This was not tried with a dmg from a browser, and Apple can change it in any version of macOS.

- Permissions that macOS ties to the signature can be asked again after each update, because an ad hoc signature changes with every build. The app has none now. Keys in the Keychain, planned for later, would be affected. Signing by Apple solves both.
- If the app is not in Applications, or the user may not change it there, macOS can ask for an administrator, or the app says that the update could not be installed.

## Trying it on a Mac

`scripts/try-updates.sh NEW_FOLDER` builds an old and a new app of each channel with keys made for it, and updates the old one from a local server. It also tries what must be refused. The apps open for a few seconds and use a home folder inside `NEW_FOLDER`.

It uses the cargo feature `update-trial`, which allows http to this computer and restarts without being asked. `check-app.sh` refuses to release an app that has it.
