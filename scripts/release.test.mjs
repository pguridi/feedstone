import assert from "node:assert/strict";
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { test } from "node:test";
import { compare, feed, keyBytes, newerThan, plan, toDelete, verify } from "./release.mjs";

const stable = (version, tags = []) => plan({ channel: "stable", version, tags, count: 120 });
const dev = (version, tags = [], count = 120) => plan({ channel: "dev", version, tags, count });

test("versions are ordered by number, and a dev build comes before its release", () => {
  const ordered = ["0.9.9", "0.10.0-dev.9", "0.10.0-dev.10", "0.10.0", "0.10.1-dev.1", "1.0.0"];
  assert.deepEqual([...ordered].reverse().sort(compare), ordered);
  assert.equal(compare("1.0.0-dev.3", "1.0.0-dev.3"), 0);
});

test("a stable release has the version of the repo", () => {
  assert.deepEqual(stable("0.2.0", ["v0.1.0", "v0.2.0-dev.99", "dev-feed"]), {
    version: "0.2.0", tag: "v0.2.0", build: 120, previous: "v0.1.0",
  });
  assert.equal(stable("0.1.0").tag, "v0.1.0");
});

test("a stable version that is not newer is refused, and the message says what to do", () => {
  for (const version of ["0.2.0", "0.1.9"]) {
    assert.throws(() => stable(version, ["v0.2.0", "v0.1.0"]), /Cargo\.toml.*newer than 0\.2\.0/s);
  }
  for (const version of ["0.2", "0.2.0-dev.1", "0.2.0-rc.1", "01.2.0", "", "0.2.0\nx=1"]) {
    assert.throws(() => stable(version), /not a version/, version);
  }
});

test("a dev build is before the next version, and its number grows", () => {
  // The next version is known.
  assert.equal(dev("0.2.0", ["v0.1.0"]).version, "0.2.0-dev.120");
  assert.equal(dev("0.1.0").version, "0.1.0-dev.120");
  // It is not known yet, because the last one was just released.
  assert.equal(dev("0.2.0", ["v0.2.0"]).version, "0.2.1-dev.120");
  assert.equal(dev("0.2.0", ["v0.2.0"]).build, 120);
});

test("no dev build is made that the installed ones would refuse", () => {
  assert.throws(() => dev("0.2.0", ["v0.2.0-dev.120"]), /not newer than v0\.2\.0-dev\.120/);
  assert.throws(() => dev("0.2.0", ["v0.2.0-dev.121"]), /not newer/);
  assert.throws(() => dev("0.2.0", ["v0.3.0-dev.5"]), /not newer/);
});

test("other channels and strange tags change nothing", () => {
  assert.throws(() => plan({ channel: "beta", version: "1.0.0", tags: [], count: 1 }), /beta/);
  const tags = ["v9.0.0-rc.1", "9.0.0", "v9", "x-v9.0.0", "v9.0.0-dev.1.2", "v9.0.0-dev", "dev-feed"];
  assert.equal(stable("0.1.0", tags).tag, "v0.1.0");
  assert.equal(dev("0.1.0", tags).tag, "v0.1.0-dev.120");
});

const release = (tagName, more) => ({ tagName, isPrerelease: true, isDraft: false, ...more });

test("the newest five dev builds stay", () => {
  const builds = [8, 9, 10, 11, 12, 13, 100].map((n) => release(`v0.2.0-dev.${n}`));
  assert.deepEqual(toDelete(builds), ["v0.2.0-dev.9", "v0.2.0-dev.8"]);
  assert.deepEqual(toDelete(builds.slice(0, 5)), []);
  assert.deepEqual(toDelete([]), []);
});

test("only a dev prerelease is ever deleted", () => {
  const newest = [1, 2, 3, 4, 5].map((n) => release(`v9.0.0-dev.${n}`));
  const others = [
    release("v0.1.0", { isPrerelease: false }),
    release("v0.1.0"),
    release("dev-feed"),
    release("v0.1.0-dev.1", { isPrerelease: false }),
    release("v0.1.0-dev.1", { isDraft: true }),
    release("v0.1.0-dev.1x"),
    release("xv0.1.0-dev.1"),
    release("v0.1.0-dev.1\nv0.1.0"),
    release("v0.1.0-dev."),
    release("v0.1.0-DEV.1"),
    release("v0.1.0-rc.1"),
    release("--yes"),
  ];
  assert.deepEqual(toDelete([...others, ...newest]), []);
  assert.deepEqual(toDelete([...others, ...newest, release("v0.1.0-dev.1")]), ["v0.1.0-dev.1"]);
});

test("the feed names the package of its own release", () => {
  const { version, platforms } = feed({ channel: "dev", version: "0.2.0-dev.7", signature: "c2ln\n" });
  assert.equal(version, "0.2.0-dev.7");
  assert.deepEqual(platforms, {
    "darwin-aarch64": {
      url: "https://github.com/pguridi/feedstone/releases/download/v0.2.0-dev.7/feedstone-dev.app.tar.gz",
      signature: "c2ln",
    },
  });
  const { url } = feed({ channel: "stable", version: "0.2.0", signature: "" }).platforms["darwin-aarch64"];
  assert.match(url, /\/v0\.2\.0\/feedstone\.app\.tar\.gz$/);
});

test("a release knows whether something newer of its channel is out", () => {
  const releases = [
    release("v0.2.0", { isPrerelease: false }),
    release("v0.4.0", { isPrerelease: false, isDraft: true }),
    release("v0.3.0-dev.10"),
    release("v0.3.0-dev.9"),
    release("dev-feed"),
  ];
  assert.equal(newerThan("v0.1.0", releases), "v0.2.0");
  assert.equal(newerThan("v0.2.0", releases), "");
  assert.equal(newerThan("v0.3.0", releases), "");
  assert.equal(newerThan("v0.3.0-dev.8", releases), "v0.3.0-dev.10");
  assert.equal(newerThan("v0.3.0-dev.10", releases), "");
  assert.equal(newerThan("v0.1.0", []), "");
  assert.throws(() => newerThan("dev-feed", releases), /not a tag/);
});

/** Signs like minisign, which Tauri uses. */
function signer(id = "12345678") {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const raw = publicKey.export({ type: "spki", format: "der" }).subarray(-32);
  const box = (...lines) => Buffer.from(`${lines.join("\n")}\n`).toString("base64");
  const key = Buffer.concat([Buffer.from("Ed"), Buffer.from(id), raw]).toString("base64");
  return {
    key: box("untrusted comment: public key", key),
    sign(content, comment = "timestamp:1\tfile:a\tversion:1.0.0") {
      const hash = createHash("blake2b512").update(content).digest();
      const signature = sign(null, hash, privateKey);
      const all = sign(null, Buffer.concat([signature, Buffer.from(comment)]), privateKey);
      const first = Buffer.concat([Buffer.from("ED"), Buffer.from(id), signature]);
      return box("untrusted comment: x", first.toString("base64"), `trusted comment: ${comment}`, all.toString("base64"));
    },
  };
}

test("a signature is checked with the key that is inside the app", () => {
  const { key, sign } = signer();
  const content = Buffer.from("the package");
  const good = { key, content, signature: sign(content), version: "1.0.0" };
  verify(good);
  const edited = Buffer.from(Buffer.from(good.signature, "base64").toString().replace("version:1.0.0", "version:2.0.0"));
  for (const [what, bad] of Object.entries({
    "other content": { content: Buffer.from("the packagf") },
    "another key": { key: signer().key },
    "another key with its own number": { key: signer("87654321").key },
    "another version": { version: "1.0.1" },
    "an edited version": { signature: edited.toString("base64"), version: "2.0.0" },
    "no version": { signature: sign(content, "timestamp:1\tfile:a") },
    "no signature": { signature: "" },
    "no key": { key: "" },
  })) {
    assert.throws(() => verify({ ...good, ...bad }), /signature|public key/, what);
  }
});

test("only a public key is taken for one", () => {
  assert.equal(keyBytes(signer().key).length, 42);
  const box = (bytes) => Buffer.from(`untrusted comment: x\n${Buffer.from(bytes).toString("base64")}\n`).toString("base64");
  // As long as the private key that Tauri makes.
  for (const bad of ["", "x", box("Ed" + "k".repeat(156)), box("RW" + "k".repeat(40))]) {
    assert.throws(() => keyBytes(bad), /not a public key/);
  }
});
