// Runs queue.sh with a home folder of its own, so that it never waits for real work.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("queue.sh", import.meta.url));
const options = { concurrency: true, timeout: 60_000 };

function home() {
  const folder = mkdtempSync(join(tmpdir(), "feedstone-queue-"));
  const env = { ...process.env, HOME: folder, XDG_CACHE_HOME: join(folder, "cache") };
  delete env.FEEDSTONE_QUEUE;
  const at = (name) => join(folder, name);
  /** Runs a line of bash through the queue. */
  const run = (line, ...flags) => {
    const child = spawn(script, [...flags, "bash", "-c", line], { cwd: folder, env });
    const run = { child, out: "", err: "" };
    child.stdout.on("data", (data) => (run.out += data));
    child.stderr.on("data", (data) => (run.err += data));
    run.code = new Promise((resolve) => child.on("exit", (code, signal) => resolve(code ?? signal)));
    return run;
  };
  return { at, run };
}

async function until(what, is) {
  for (const start = Date.now(); !(await is()); await sleep(20)) {
    assert.ok(Date.now() - start < 30_000, `never: ${what}`);
  }
}

const isAlive = (pid) => {
  try {
    return process.kill(pid, 0);
  } catch {
    return false;
  }
};

test("the exit code, the output and the arguments pass through", options, async () => {
  const { run } = home();
  const done = run("echo out; echo err >&2; exit 7");
  assert.equal(await done.code, 7);
  assert.deepEqual([done.out, done.err], ["out\n", "err\n"]);
  assert.equal(await run("kill -KILL $$").code, 128 + 9);
  for (const flags of [["--limit", "soon"], ["--limit"], ["--limit", "9".repeat(20), "true"]]) {
    const wrong = spawn(script, flags);
    assert.equal(await new Promise((resolve) => wrong.on("exit", resolve)), 2);
  }
});

test("of two at once, one waits and says for what", options, async () => {
  const { at, run } = home();
  // Fails when the other one is there.
  const alone = "mkdir busy && sleep 1 && rmdir busy";
  const first = run(alone);
  await until("the first one runs", () => existsSync(at("busy")));
  const second = run(alone);
  await until("the second one waits", () => second.err.includes("waiting for bash -c mkdir busy"));
  assert.ok(existsSync(at("busy")));
  assert.deepEqual(await Promise.all([first.code, second.code]), [0, 0]);
  assert.match(second.err, /queue: it is our turn/);
  assert.equal(first.err, "");
});

test("the small lane has two jobs and does not wait for the heavy one", options, async () => {
  const { at, run } = home();
  const heavy = run("touch runs; until [ -e go ]; do sleep 0.1; done");
  await until("the heavy one runs", () => existsSync(at("runs")));
  const small = run("echo $CARGO_BUILD_JOBS $NEXTEST_TEST_THREADS", "--small");
  assert.equal(await small.code, 0);
  assert.equal(small.out, "2 2\n");
  writeFileSync(at("go"), "");
  assert.equal(await heavy.code, 0);
});

test("a command that has its turn can use the script again", options, async () => {
  const nested = home().run(`'${script}' bash -c 'exit 3'`);
  assert.equal(await nested.code, 3);
});

test("when the holder is killed, its command ends too, and only then the next one starts", options, async () => {
  const { at, run } = home();
  const holder = run("trap 'sleep 1; touch ended; exit' TERM; echo $$ > pid; while :; do sleep 0.1; done");
  await until("it runs", () => existsSync(at("pid")) && readFileSync(at("pid"), "utf8"));
  const next = run("[ -e ended ]");
  await until("the next one waits", () => next.err.includes("waiting"));
  holder.child.kill("SIGKILL");
  assert.equal(await next.code, 0);
  assert.ok(!isAlive(Number(readFileSync(at("pid"), "utf8"))));
});

test("a daemon that a command leaves behind does not keep the lane", options, async () => {
  const { at, run } = home();
  // In a process group of its own, so nothing ends it with the command.
  const first = run("set -m; sleep 10 & echo $! > pid");
  assert.equal(await first.code, 0);
  const pid = Number(readFileSync(at("pid"), "utf8"));
  try {
    const next = run("exit 0");
    assert.equal(await next.code, 0);
    assert.equal(next.err, "");
    assert.ok(isAlive(pid));
  } finally {
    process.kill(pid);
  }
});

test("a run that is too long is ended with all that it started", options, async () => {
  const { at, run } = home();
  // They do not listen to the first signal.
  const long = run("trap '' TERM; (while :; do sleep 0.1; done) & echo $! > child; wait", "--limit", "1");
  assert.equal(await long.code, 124);
  assert.match(long.err, /queue: ended after 1 seconds/);
  assert.ok(!isAlive(Number(readFileSync(at("child"), "utf8"))));
  assert.equal(await run("exit 0").code, 0);
});

test("whoever stops the script stops the command", options, async () => {
  const { at, run } = home();
  const stopped = run("echo $$ > pid; exec sleep 60");
  await until("it runs", () => existsSync(at("pid")) && readFileSync(at("pid"), "utf8"));
  stopped.child.kill("SIGTERM");
  assert.equal(await stopped.code, 143);
  assert.ok(!isAlive(Number(readFileSync(at("pid"), "utf8"))));
});

test("the hook points to the script when an agent starts heavy work without it", options, () => {
  const hook = fileURLToPath(new URL("../.claude/hooks/queue.mjs", import.meta.url));
  const stops = (command) => {
    const { status, stderr } = spawnSync("node", [hook], { input: JSON.stringify({ tool_input: { command } }) });
    assert.equal(stderr.includes("scripts/queue.sh cargo"), status === 2, `${stderr}`);
    return status === 2;
  };
  for (const command of [
    "cargo test -p feedstone-core",
    "cd ui && cargo clippy --all-targets -- -D warnings",
    "CARGO_BUILD_JOBS=4 rtk cargo nextest run",
    "cargo +stable --locked build",
    "cargo-nextest nextest run",
    "echo 'x'; (time /opt/homebrew/bin/cargo build)",
    "git commit -F - <<'EOF'\nbuild\nEOF\ncargo test",
    "scripts/queue.sh cargo fmt; cargo test",
  ]) {
    assert.ok(stops(command), command);
  }
  for (const command of [
    "scripts/queue.sh cargo test -p feedstone-core",
    "scripts/queue.sh --small cargo nextest run --test it pipeline::",
    "cargo fmt --check && cargo tree",
    "cargo test --help",
    "cargo nextest list | wc -l",
    "cargo test -p feedstone-core -- --list",
    "cargo nextest replay --no-pager",
    "git commit -m 'ci: cargo test; cargo build'",
    "git commit -F - <<'EOF'\ncargo test is out\nEOF",
    "grep -rn cargo test docs",
    "cargo run -p feedstone-core --example read -- https://a.example",
  ]) {
    assert.ok(!stops(command), command);
  }
});
