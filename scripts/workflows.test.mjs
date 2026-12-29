// Holds what keeps the workflows safe: who may write, who sees a key, what waits for what, and what may
// be cached. It reads the files by their indentation, so it also fails when one is written in another way.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");
const plain = (path) => read(path).replace(/^\s*#.*\n/gm, "");
const text = plain(".github/workflows/release.yml");
const ci = plain(".github/workflows/ci.yml");
const list = (path) => readdirSync(new URL(`../${path}`, import.meta.url)).map((name) => `${path}${name}`);
const workflows = list(".github/workflows/");
const actions = list(".github/actions/").map((folder) => `${folder}/action.yml`);

/** Splits a part of the file into its keys at this depth. */
function parts(source, depth) {
  const found = {};
  let name;
  for (const line of source.split("\n")) {
    const [, key, rest] = line.match(new RegExp(`^ {${depth}}([\\w-]+):(.*)$`)) ?? [];
    if (key) found[(name = key)] = rest.trim();
    else if (name && line.trim()) found[name] += `\n${line}`;
  }
  return found;
}
const file = parts(text, 0);
const jobs = Object.fromEntries(Object.entries(parts(file.jobs, 2)).map(([name, job]) => [name, parts(job, 4)]));
/** A workflow with the actions of this repo that it uses, and those that they use. */
const withActions = (source) => {
  const used = new Set([...source.matchAll(/uses: \.\/(\.github\/actions\/\S+)/g)].map(([, action]) => action));
  return [source, ...[...used].map((action) => withActions(plain(`${action}/action.yml`)))].join("\n");
};
/** What each step that uses this action gives it. There has to be one. */
const steps = (source, action) => {
  const found = source.split(`uses: ${action}`).slice(1).map((step) => step.match(/^.*\n +with:\n((?: {8,}\S.*\n)+)/)?.[1]);
  assert.ok(found.length > 0 && found.every(Boolean), action);
  return found;
};
const clean = (part) => part?.replace(/\s+/g, " ").trim();

test("the jobs wait for each other, and nothing skips a failure", () => {
  const needs = Object.fromEntries(Object.entries(jobs).map(([name, job]) => [name, job.needs ?? ""]));
  assert.deepEqual(needs, {
    ci: "", plan: "", build: "[ci, plan]", sign: "[plan, build]", publish: "[plan, build, sign]",
  });
  assert.doesNotMatch(text, /continue-on-error|always\(\)|failure\(\)|cancelled\(\)|\|\| true/);
  assert.equal(clean(file.on), "push: branches: [develop, main]");
  assert.match(file.concurrency, /cancel-in-progress: false\n {2}queue: max/);
});

test("only the last job may write to the repo", () => {
  assert.equal(clean(file.permissions), "contents: read");
  assert.equal(clean(jobs.publish.permissions), "contents: write");
  for (const [name, job] of Object.entries(jobs)) {
    if (name !== "publish") assert.equal(job.permissions, undefined, name);
  }
  assert.equal(text.match(/\bwrite\b/g).length, 1);
  assert.equal(text.match(/persist-credentials: false/g).length, text.match(/actions\/checkout@/g).length);
});

test("only the signing step sees a key, and each branch only that of its channel", () => {
  assert.equal(
    jobs.sign.environment,
    "${{ github.ref == 'refs/heads/main' && 'release-stable' || 'release-dev' }}",
  );
  for (const [name, job] of Object.entries(jobs)) {
    if (name === "sign") continue;
    assert.equal(job.environment, undefined, name);
    assert.doesNotMatch(Object.values(job).join("\n"), /secrets/, name);
  }
  const withKey = jobs.sign.steps.split(/\n {6}- /).filter((step) => step.includes("secrets."));
  assert.equal(withKey.length, 1);
  assert.match(withKey[0], /^run: scripts\/signer\/node_modules\/\.bin\/tauri signer sign /);
  // Everything else that the job runs: no packages of the UI, and no install scripts.
  assert.match(jobs.sign.steps, /npm ci --ignore-scripts/);
  assert.doesNotMatch(jobs.sign.steps, /setup-ui|pnpm/);
});

test("each artifact is taken by its name, and is what was built", () => {
  const downloads = text.split("actions/download-artifact@").slice(1);
  assert.equal(downloads.length, 3);
  for (const download of downloads) assert.match(download, /^.*\n {8}with:\n {10}name: (app|signature)\n/);
  // After the last download, and before anything uses the files.
  const next = (name) => jobs[name].steps.split("actions/download-artifact@").at(-1).split(/\n {6}- /)[1].trim();
  assert.equal(next("sign"), "run: bash scripts/check-files.sh out");
  assert.equal(next("publish"), "run: bash scripts/check-files.sh out 1");
});

test("a file that is changed, missing or too many stops the run", () => {
  const sum = (content) => createHash("sha256").update(content).digest("hex");
  const sums = `${sum("one")}  ./a.dmg\n${sum("two")}  ./a.app.tar.gz`;
  const built = { "a.dmg": "one", "a.app.tar.gz": "two" };
  const check = (files, more = [], known = sums) => {
    const folder = mkdtempSync(join(tmpdir(), "feedstone-files-"));
    for (const [name, content] of Object.entries(files)) writeFileSync(join(folder, name), content);
    const script = fileURLToPath(new URL("check-files.sh", import.meta.url));
    return spawnSync("bash", [script, folder, ...more], { env: { ...process.env, SUMS: known } }).status === 0;
  };
  assert.ok(check(built));
  assert.ok(check({ ...built, "a.sig": "s" }, ["1"]));
  assert.ok(!check({ ...built, "a.dmg": "other" }), "changed");
  assert.ok(!check({ "a.dmg": "one" }), "missing");
  assert.ok(!check({}), "none");
  assert.ok(!check(built, [], ""), "no hashes");
  assert.ok(!check({ ...built, "b.dmg": "x" }), "one more");
  assert.ok(!check({ ...built, ".hidden": "x" }), "one more, hidden");
  assert.ok(!check({ ...built, "a.sig": "s", "b.dmg": "x" }, ["1"]), "one more beside the signature");
  assert.ok(!check(built, ["1"]), "no signature");
});

test("a refusal of plan ends the run", () => {
  assert.equal(clean(file.defaults), "run: shell: bash");
  assert.doesNotMatch(text, /^ {8}shell:/m);
  const [, command] = jobs.plan.steps.match(/id: plan\n {8}run: (.*)/);
  const folder = mkdtempSync(join(tmpdir(), "feedstone-plan-"));
  const script = join(folder, "step.sh");
  const run = (exit) => {
    writeFileSync(script, `node() { echo version=1; return ${exit}; }\n${command}\n`);
    // How GitHub runs a step with `shell: bash`. Without that, it leaves out pipefail.
    const args = ["--noprofile", "--norc", "-eo", "pipefail", script];
    return spawnSync("bash", args, { env: { ...process.env, CHANNEL: "dev", GITHUB_OUTPUT: join(folder, "out") } }).status;
  };
  assert.equal(run(0), 0);
  assert.equal(run(1), 1);
});

test("every action is pinned by its commit", () => {
  for (const path of [...workflows, ...actions]) {
    for (const [, action] of read(path).matchAll(/uses: (\S+)/g)) {
      if (!action.startsWith("./")) assert.match(action, /@[0-9a-f]{40}$/, path);
    }
    // The action that installs tools has the checksum of each version that it knows, and must not look
    // for others elsewhere.
    for (const [, tool] of read(path).matchAll(/install-action@.*\n\s+with:\n((?: {8}.*\n)+)/g)) {
      assert.match(tool, /^ +tool: [\w-]+@\d+\.\d+\.\d+\n +fallback: none\n$/, path);
    }
  }
});

test("nothing from a cache gets into what is published", () => {
  // The jobs that build, sign and publish. setup-node has a cache unless it is turned off, and nothing
  // else may name one.
  for (const setup of steps(withActions(text), "actions/setup-node")) assert.match(setup, /^ +package-manager-cache: false$/m);
  assert.doesNotMatch(withActions(text).replace(/^ *package-manager-cache: false\n/gm, ""), /cache|setup-rust/i);
  // The other jobs of the run give them nothing: no outputs, and only reports as files.
  assert.equal(clean(parts(ci, 0).on), "pull_request: workflow_call:");
  assert.doesNotMatch(ci, /outputs:|build-app|tauri/);
  const uploads = steps(withActions(ci), "actions/upload-artifact");
  for (const upload of uploads) assert.match(upload, /^ +name: junit-/);
});

test("only develop saves a cache, and never programs", () => {
  const caches = steps(withActions(ci), "Swatinem/rust-cache");
  assert.equal(withActions(ci).match(/cache@/g).length, caches.length);
  for (const cache of caches) {
    assert.equal(clean(cache), "save-if: ${{ github.ref == 'refs/heads/develop' }} cache-bin: false");
  }
});

test("both crates are tested, and after a merge with all tests on all systems", () => {
  assert.match(parts(parts(ci, 0).jobs, 2).test, /^ {8}os: \[macos-latest, ubuntu-latest, windows-latest\]$/m);
  assert.deepEqual(steps(ci, "./.github/actions/nextest").map(clean), [
    "package: feedstone-core profile: ${{ github.event_name == 'pull_request' && 'pull-request' || 'ci' }} name: core-${{ matrix.os }}",
    "package: feedstone-desktop name: desktop",
  ]);
  // Only the profile of pull requests leaves out tests.
  assert.match(read(".github/actions/nextest/action.yml"), /^ {4}default: ci$/m);
  const profiles = plain(".config/nextest.toml").split(/^(?=\[)/m).filter((part) => part.includes("default-filter"));
  assert.equal(profiles.length, 1);
  assert.match(profiles[0], /^\[\[profile\.pull-request\.overrides\]\]\n/);
});

test("the checks of a pull request can only read", () => {
  assert.equal(clean(parts(ci, 0).permissions), "contents: read");
  assert.equal(ci.match(/permissions:/g).length, 1);
  assert.doesNotMatch(withActions(ci), /secrets|\bwrite\b|pull_request_target/);
  // Without this the reports would need the permission to write checks.
  for (const report of steps(withActions(ci), "mikepenz/action-junit-report")) {
    assert.match(report, /^ +annotate_only: true$/m);
  }
});

test("the signer has the same Tauri as the app is built with", () => {
  const cli = (path) => JSON.parse(read(path));
  const version = cli("ui/package.json").devDependencies["@tauri-apps/cli"];
  assert.equal(cli("scripts/signer/package.json").dependencies["@tauri-apps/cli"], version);
  const { packages } = cli("scripts/signer/package-lock.json");
  assert.equal(packages["node_modules/@tauri-apps/cli"].version, version);
  for (const [path, entry] of Object.entries(packages)) {
    if (!path) continue;
    assert.match(path, /^node_modules\/@tauri-apps\/cli/);
    assert.ok(entry.integrity, path);
  }
});
