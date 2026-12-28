// Holds what keeps release.yml safe: who may write, who sees a key, and what waits for what. It
// reads the file by its indentation, so it also fails when the file is written in another way.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");
const text = read(".github/workflows/release.yml").replace(/^\s*#.*\n/gm, "");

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
  for (const name of ["sign", "publish"]) assert.match(jobs[name].steps, /sha256sum --check --strict/, name);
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
  const workflows = readdirSync(new URL("../.github/workflows/", import.meta.url));
  for (const path of [...workflows.map((name) => `.github/workflows/${name}`), ".github/actions/setup-ui/action.yml"]) {
    for (const [, action] of read(path).matchAll(/uses: (\S+)/g)) {
      if (!action.startsWith("./")) assert.match(action, /@[0-9a-f]{40}$/, path);
    }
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
