// Runs queue.sh with a home folder of its own, so that it never waits for real work.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { testFolder } from "./test-folder.mjs";

const script = fileURLToPath(new URL("queue.sh", import.meta.url));
const options = { concurrency: true, timeout: 60_000 };

function home(t) {
  const folder = testFolder(t);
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
  /** Whether something is left of the temporary folder in which a command made `made`. */
  const isLeft = () => existsSync(dirname(readFileSync(at("made"), "utf8").trim()));
  /** The number of the process that writes it to `pid`. */
  const pidOf = async () => {
    const read = () => existsSync(at("pid")) && Number(readFileSync(at("pid"), "utf8"));
    await until("it runs", read);
    return read();
  };
  return { at, env, run, isLeft, pidOf };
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

test("the exit code, the output and the arguments pass through", options, async (t) => {
  const { run, isLeft } = home(t);
  const done = run("mktemp -d \"$TMPDIR/x.XXXXXX\" > made; echo out; echo err >&2; exit 7");
  assert.equal(await done.code, 7);
  assert.ok(!isLeft());
  assert.deepEqual([done.out, done.err], ["out\n", "err\n"]);
  assert.equal(await run("kill -KILL $$").code, 128 + 9);
  for (const flags of [["--limit", "soon"], ["--limit"], ["--limit", "9".repeat(20), "true"]]) {
    const wrong = spawn(script, flags);
    assert.equal(await new Promise((resolve) => wrong.on("exit", resolve)), 2);
  }
});

test("of two at once, one waits and says for what", options, async (t) => {
  const { at, run } = home(t);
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

test("the small lane has two jobs and does not wait for the heavy one", options, async (t) => {
  const { at, run } = home(t);
  const heavy = run("touch runs; until [ -e go ]; do sleep 0.1; done");
  await until("the heavy one runs", () => existsSync(at("runs")));
  const small = run("echo $CARGO_BUILD_JOBS $NEXTEST_TEST_THREADS", "--small");
  assert.equal(await small.code, 0);
  assert.equal(small.out, "2 2\n");
  writeFileSync(at("go"), "");
  assert.equal(await heavy.code, 0);
});

test("a command that has its turn can use the script again", options, async (t) => {
  const nested = home(t).run(`'${script}' bash -c 'exit 3'`);
  assert.equal(await nested.code, 3);
});

test("when the holder is killed, its command ends too, and only then the next one starts", options, async (t) => {
  const { run, isLeft, pidOf } = home(t);
  const holder = run("mktemp -d \"$TMPDIR/x.XXXXXX\" > made; trap 'sleep 1; touch ended; exit' TERM; echo $$ > pid; while :; do sleep 0.1; done");
  const pid = await pidOf();
  const next = run("[ -e ended ]");
  await until("the next one waits", () => next.err.includes("waiting"));
  holder.child.kill("SIGKILL");
  assert.equal(await next.code, 0);
  assert.ok(!isAlive(pid));
  assert.ok(!isLeft());
});

test("a daemon that a command leaves behind does not keep the lane", options, async (t) => {
  const { at, run } = home(t);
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

test("a run that is too long is ended with all that it started", options, async (t) => {
  const { at, run, isLeft } = home(t);
  // They do not listen to the first signal.
  const long = run("mktemp -d \"$TMPDIR/x.XXXXXX\" > made; trap '' TERM; (while :; do sleep 0.1; done) & echo $! > child; wait", "--limit", "1");
  assert.equal(await long.code, 124);
  assert.match(long.err, /queue: ended after 1 seconds/);
  assert.ok(!isAlive(Number(readFileSync(at("child"), "utf8"))));
  assert.equal(await run("exit 0").code, 0);
  assert.ok(!isLeft());
});

test("whoever stops the script stops the command", options, async (t) => {
  const { run, isLeft, pidOf } = home(t);
  const stopped = run("mktemp -d \"$TMPDIR/x.XXXXXX\" > made; echo $$ > pid; exec sleep 60");
  const pid = await pidOf();
  stopped.child.kill("SIGTERM");
  assert.equal(await stopped.code, 143);
  assert.ok(!isLeft());
  assert.ok(!isAlive(pid));
});

test("a folder that cannot be removed does not stop the lane, and goes when it can be", options, async (t) => {
  const { at, env, run, isLeft } = home(t);
  // As a test that was killed leaves it.
  const locks = 'mktemp -d "$TMPDIR/x.XXXXXX" > made; mkdir "$TMPDIR/locked"; touch "$TMPDIR/locked/file"; chmod 500 "$TMPDIR/locked"';
  assert.equal(await run(locks).code, 0);
  assert.ok(!isLeft(), "without the permission to write");
  mkdirSync(at("bin"));
  writeFileSync(at("bin/rm"), "#!/bin/sh\nexit 1\n");
  chmodSync(at("bin/rm"), 0o755);
  env.PATH = `${at("bin")}:${env.PATH}`;
  assert.equal(await run(locks).code, 0);
  assert.equal(await run("exit 0").code, 0);
  assert.ok(isLeft());
  rmSync(at("bin/rm"));
  assert.equal(await run("exit 0").code, 0);
  assert.ok(!isLeft());
});

test("a command that outlives the script keeps its folder, and the next run after it removes that", options, async (t) => {
  const { run, isLeft, pidOf } = home(t);
  const holder = run('mktemp -d "$TMPDIR/x.XXXXXX" > made; echo $$ > pid; exec sleep 60');
  const pid = await pidOf();
  try {
    // The watcher is the other child of the script.
    let watcher;
    await until("the watcher is there", () => {
      const children = spawnSync("pgrep", ["-P", `${holder.child.pid}`], { encoding: "utf8" }).stdout.split("\n");
      return (watcher = children.map(Number).find((child) => child && child !== pid));
    });
    process.kill(watcher, "SIGKILL");
    holder.child.kill("SIGKILL");
    await holder.code;
    assert.equal(await run("exit 0").code, 0);
    assert.ok(isAlive(pid) && isLeft());
  } finally {
    process.kill(pid, "SIGKILL");
  }
  await until("it has ended", () => !isAlive(pid));
  assert.equal(await run("exit 0").code, 0);
  assert.ok(!isLeft());
});

test("without a home folder it says so", options, () => {
  for (const HOME of ["", "relative"]) {
    const { FEEDSTONE_QUEUE: _, ...env } = process.env;
    const { status, stderr } = spawnSync(script, ["true"], { env: { ...env, HOME }, encoding: "utf8" });
    assert.equal(status, 1);
    assert.match(stderr, /^queue: HOME /);
  }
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
