# Releases

A push to `develop` publishes a dev build. A push to `main` publishes a stable release. The installed apps find them, and update when their user restarts them.

| | Stable | Dev | Local |
|---|---|---|---|
| App | feedstone | feedstone Dev, with an orange icon | feedstone Local |
| Made from | `main` | `develop` | your own checkout |
| Version | `0.2.0`, from `Cargo.toml` | `0.2.0-dev.191` | from `Cargo.toml` |
| Data, in `~/Library/Application Support/` | `dev.feedstone.app` | `dev.feedstone.app.dev` | `dev.feedstone.app.local` |
| Updates from | `releases/latest/download/latest.json` | `releases/download/dev-feed/latest.json` | nowhere |

They are three separate apps and can run side by side. Each starts empty and never touches the data of another. The identifier decides the channel, in `crates/desktop/src/channel.rs`; the differences are in `crates/desktop/channels/`.

## Before the first release

Only the owner can do this, and only once. Until it is done, the release workflow stops before it builds, and says that there is no key.

1. Make the key. Choose a long password, from a password manager.

   ```sh
   cd ui && pnpm install
   pnpm tauri signer generate -w ~/feedstone-updates.key
   ```

2. **Back up** `~/feedstone-updates.key` and its password in the password manager, before anything else. GitHub never shows a secret again.
3. On GitHub, under Settings, Environments, make an environment with the name `release`. Under "Deployment branches and tags", choose "Selected branches and tags", and add the branches `develop` and `main`. No other branch, and no tag.
4. In that environment, not in the secrets of the repo, add two secrets:
   - `TAURI_SIGNING_PRIVATE_KEY`: the content of `~/feedstone-updates.key`
   - `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: the password
5. Put the content of `~/feedstone-updates.key.pub` in `plugins.updater.pubkey` of `crates/desktop/tauri.conf.json`, and commit it. It is not secret.
6. Delete `~/feedstone-updates.key` from the computer, once the backup is proven to open.
7. Under Settings, Rules, protect `develop` and `main`: changes only through a pull request, with the checks of CI required. For `main`, also require `version`. Whoever can push to these branches can publish to every installed app.
8. Leave "immutable releases" off: the files of `dev-feed` are replaced with every dev build.
9. Merge into `develop`. When the run of "Release" is green, install the dev app from the [newest dev build](https://github.com/pguridi/feedstone/releases/tag/dev-feed).

**Workflow files.** GitHub does not let the token of a workflow make a release for a commit whose files in `.github/workflows/` differ from those in `main`, the default branch. We make the tag first and then a release for that tag, which the documentation does not forbid, but only a real run can prove it. If the job `publish` fails with "cannot be authorized", merge the change of the workflows into `main` first, then choose "Re-run failed jobs".

## A stable release

1. On `develop`, change `version` in the root `Cargo.toml`, run `cargo check` to update `Cargo.lock`, and commit both. Dev builds then count towards that version.
2. Open a pull request from `develop` to `main`. The check `version` fails if that version is not newer than the last release.
3. Merge it. The workflow does the rest.

Every merge into `main` is a release, so each one needs a new version. No version is ever published twice, and that is why the tags of deleted releases stay.

After a release, dev builds count towards the next patch version until `Cargo.toml` names another one.

## What the workflow does

`.github/workflows/release.yml` runs these jobs. Runs on the same branch wait for each other.

1. `ci`: everything a pull request runs. Nothing is built for release if it fails.
2. `plan`: decides the version (`scripts/release.mjs`).
3. `build`: builds the app and its dmg without any secret, and checks them (`scripts/check-app.sh`).
4. `sign`: the only job with the key. It signs the package together with its version, and checks the result against the public key in the app.
5. `publish`: the only job that may write to the repo (`scripts/publish.sh`). For dev it then moves the feed, and deletes all but the newest 5 dev builds.

If a job fails, "Re-run failed jobs" is safe. "Re-run all jobs" of a dev build that is already out stops at `plan`.

## When a release is bad

**The usual way: publish a newer one.** Revert the change on `develop`. The next dev build has it. For stable, also raise the version, and merge into `main`. The apps never install an older version, so this is the only way to reach those who already updated.

**To stop it from spreading**, before the fix is ready:
- Stable: delete the release on GitHub, but keep its tag. `latest` is then the release before. Apps that have downloaded the bad one but not restarted drop it at their next check.
- Dev: upload the `latest.json` of a good build to the release `dev-feed`.

**To go back by hand**, install the dmg of an older release over the app. If the newer version had changed the database, the older one says so, leaves the data untouched, and offers to look for updates.

## If the key is lost or stolen

**Lost:** the installed apps accept no other key, so they can never update again. Make a new key as above, release with it, and everyone installs the new dmg by hand, once. Their data stays.

**Stolen:** whoever has it also needs to publish in this repo, or to break HTTPS, before an installed app takes anything from them. Replace the key in the same way at once, and remove the old secret.

## What an app checks

It looks at the start and every 4 hours, unless that is turned off in Settings, and when the user asks. It refuses:

- an address without HTTPS, also after a redirect, and a package from another site than the feed;
- a package whose signature is missing, or is not by our key;
- a version that is not newer, or is not the one that was signed;
- a package with another app inside, such as that of the other channel, or with another version.

Nothing is installed until the user restarts. The restart waits for a refresh and for a write to end.

The request says nothing about the user. GitHub sees the internet address, the time, and `feedstone/0.1`, which is the same for everyone.

Not prevented: whoever controls the releases on GitHub can keep an update back. They cannot make the app take one that is not ours.

## What macOS asks

The app is signed only ad hoc (`signingIdentity: "-"`), not by Apple. So macOS blocks the first start of an app from a dmg, and the user chooses "Open Anyway" once, for each of the two apps.

**An update does not ask again.** Tried on macOS 26.5 with both channels, on 2026-12-27: the old app had the mark of a download that the user had allowed, the updated app has no such mark, and the system opened it without a question. macOS asks about files that a browser marked as downloaded, and feedstone does not mark what it downloads. This was not tried with a dmg from a browser, and Apple can change it in any version of macOS.

- Permissions that macOS ties to the signature can be asked again after each update, because an ad hoc signature changes with every build. The app has none now. Keys in the Keychain, planned for later, would be affected. Signing by Apple solves both.
- If the app is not in Applications, or the user may not change it there, macOS can ask for an administrator, or the app says that the update could not be installed.

## Trying it on a Mac

`scripts/try-updates.sh NEW_FOLDER` builds an old and a new app of each channel with a key made for it, and updates the old one from a local server. It also tries what must be refused. The apps open for a few seconds and use a home folder inside `NEW_FOLDER`.

It uses the cargo feature `update-trial`, which allows http to this computer and restarts without being asked. `check-app.sh` refuses to release an app that has it.
