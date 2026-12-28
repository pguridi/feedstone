#!/usr/bin/env node
// The decisions of a release. `.github/workflows/release.yml` acts on them, and
// `docs/releases.md` explains them.
//
//   release.mjs plan CHANNEL                      prints version=, tag=, build= and previous=
//   release.mjs key                               fails when the app has no public key yet
//   release.mjs verify PACKAGE SIGNATURE VERSION  checks a signature like the app does
//   release.mjs feed CHANNEL VERSION SIGNATURE    prints the feed that the apps read
//   release.mjs prune < RELEASES                  prints the tags of the dev builds to delete
import { execFileSync } from "node:child_process";
import { createHash, createPublicKey, verify as verifySignature } from "node:crypto";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const RELEASES = "https://github.com/pguridi/feedstone/releases";
/** The name of the package of each channel. */
const packages = { stable: "feedstone.app.tar.gz", dev: "feedstone-dev.app.tar.gz" };
const KEEP = 5;

const NUMBER = "(0|[1-9]\\d*)";
const STABLE = new RegExp(`^${NUMBER}\\.${NUMBER}\\.${NUMBER}$`);
const DEV = new RegExp(`^${NUMBER}\\.${NUMBER}\\.${NUMBER}-dev\\.${NUMBER}$`);
const isStableTag = (tag) => tag.startsWith("v") && STABLE.test(tag.slice(1));
const isDevTag = (tag) => tag.startsWith("v") && DEV.test(tag.slice(1));

const parts = (version) => {
  const [, ...numbers] = version.match(DEV) ?? version.match(STABLE);
  // A dev build comes before the release of the same number.
  return [...numbers.map(Number), ...(numbers.length === 3 ? [Infinity] : [])];
};

/** Orders two versions of ours, for `sort`. */
export function compare(a, b) {
  const [left, right] = [parts(a), parts(b)];
  const at = left.findIndex((number, i) => number !== right[i]);
  return at < 0 ? 0 : left[at] < right[at] ? -1 : 1;
}

const newest = (tags, isWanted) =>
  tags.filter(isWanted).map((tag) => tag.slice(1)).sort(compare).at(-1);

/**
 * What to release now. `version` is the one in the repo, `tags` are all tags on GitHub, and `count`
 * is the number of commits, which only grows. macOS wants such a number too.
 */
export function plan({ channel, version, tags, count }) {
  if (!Object.hasOwn(packages, channel)) throw new Error(`There is no channel "${channel}".`);
  if (!STABLE.test(version)) {
    throw new Error(`"${version}" in Cargo.toml is not a version like 0.2.0.`);
  }
  const last = newest(tags, isStableTag);
  const isNew = !last || compare(version, last) > 0;
  const previous = last ? `v${last}` : "";
  if (channel === "stable") {
    if (!isNew) {
      throw new Error(
        `Every merge into main is a release, and version ${version} cannot be one: ${last} is ` +
          `already out.\nOn develop, change \`version\` in the Cargo.toml of the root to one that is ` +
          `newer than ${last}, run \`cargo check\` to update Cargo.lock, and commit both.`,
      );
    }
    return { version, tag: `v${version}`, build: count, previous };
  }
  const [major, minor, patch] = parts(isNew ? version : last);
  const next = `${major}.${minor}.${isNew ? patch : patch + 1}-dev.${count}`;
  const lastDev = newest(tags, isDevTag);
  if (lastDev && compare(next, lastDev) <= 0) {
    throw new Error(
      `The dev build ${next} is not newer than v${lastDev}, so no installed app would take it. ` +
        `Was this commit already published, or did the version or the history go back?`,
    );
  }
  return { version: next, tag: `v${next}`, build: count, previous };
}

/** The dev builds that are no longer needed, from the newest to the oldest. Nothing else. */
export function toDelete(releases) {
  return releases
    .filter(({ tagName, isPrerelease, isDraft }) => isPrerelease && !isDraft && isDevTag(tagName))
    .map(({ tagName }) => tagName)
    .sort((a, b) => compare(b.slice(1), a.slice(1)))
    .slice(KEEP);
}

export function feed({ channel, version, signature }) {
  const url = `${RELEASES}/download/v${version}/${packages[channel]}`;
  return { version, platforms: { "darwin-aarch64": { url, signature: signature.trim() } } };
}

/** What comes before the 32 bytes of an Ed25519 key in the format that Node reads. */
const KEY_START = Buffer.from("302a300506032b6570032100", "hex");

const lines = (text) => Buffer.from(text, "base64").toString().split("\n");

/**
 * Throws unless `signature` is that of `content`, by `key`, for this version. Tauri signs with a key
 * that does not match the one in the app and only warns.
 */
export function verify({ key, signature, content, version }) {
  const fail = (why) => {
    throw new Error(`The signature is not good: ${why}.`);
  };
  const publicKey = Buffer.from(lines(key)[1] ?? "", "base64");
  if (publicKey.length !== 42) throw new Error("The public key in tauri.conf.json is not one.");
  const [, first, comment, second] = lines(signature);
  const signed = Buffer.from(first ?? "", "base64");
  const start = "trusted comment: ";
  if (signed.length !== 74 || signed.toString("latin1", 0, 2) !== "ED" || !comment?.startsWith(start)) {
    fail("it is not one of Tauri");
  }
  if (!signed.subarray(2, 10).equals(publicKey.subarray(2, 10))) fail("it is of another key");
  const ed25519 = createPublicKey({
    key: Buffer.concat([KEY_START, publicKey.subarray(10)]), format: "der", type: "spki",
  });
  const own = signed.subarray(10);
  const hash = createHash("blake2b512").update(content).digest();
  if (!verifySignature(null, hash, ed25519, own)) fail("the content is another");
  const trusted = comment.slice(start.length);
  const all = Buffer.concat([own, Buffer.from(trusted)]);
  if (!verifySignature(null, all, ed25519, Buffer.from(second ?? "", "base64"))) {
    fail("its comment was changed");
  }
  if (!trusted.split("\t").includes(`version:${version}`)) fail(`it is not for version ${version}`);
}

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");
const git = (...args) => execFileSync("git", args, { encoding: "utf8" }).trim();

function publicKey() {
  const key = JSON.parse(read("crates/desktop/tauri.conf.json")).plugins.updater.pubkey;
  if (!key) {
    throw new Error("There is no key for updates yet, so nothing can be released: see docs/releases.md.");
  }
  return key;
}

const commands = {
  plan(channel) {
    if (git("rev-parse", "--is-shallow-repository") === "true") {
      throw new Error("The whole history is needed, to count the commits.");
    }
    const [, version] = read("Cargo.toml").match(/^\[workspace\.package\]\n[^[]*?^version = "([^"\n]*)"$/m) ?? [];
    const refs = git("ls-remote", "--tags", "--refs", "origin").split("\n").filter(Boolean);
    const tags = refs.map((line) => line.split("\t")[1].replace("refs/tags/", ""));
    const count = Number(git("rev-list", "--count", "HEAD"));
    return Object.entries(plan({ channel, version: version ?? "", tags, count }))
      .map(([name, value]) => `${name}=${value}`)
      .join("\n");
  },
  key: () => void publicKey(),
  verify(path, signaturePath, version) {
    const signature = readFileSync(signaturePath, "utf8");
    verify({ key: publicKey(), signature, content: readFileSync(path), version });
  },
  feed: (channel, version, signaturePath) =>
    JSON.stringify(feed({ channel, version, signature: readFileSync(signaturePath, "utf8") }), null, 2),
  prune: () => toDelete(JSON.parse(readFileSync(0, "utf8"))).join("\n"),
};

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [name, ...args] = process.argv.slice(2);
  try {
    if (!Object.hasOwn(commands, name ?? "")) throw new Error(`There is no command "${name}".`);
    const answer = commands[name](...args);
    if (answer) console.log(answer);
  } catch (error) {
    console.error(`release: ${error.message}`);
    process.exit(1);
  }
}
