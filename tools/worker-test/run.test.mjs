// run.mjs: a failing run shows the failing test and its error in both reporters, and the run's
// bounds (stalled, or too long in all) name the unfinished file, kill it and exit non-zero.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { SHARD_COUNT } from "./shards.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const { NODE_TEST_CONTEXT, WORKER_TEST_SHARD, WORKER_TEST_ONLY, ...BASE_ENV } = process.env; // else node treats the child as a test worker
const runner = (fixture, env) =>
  spawnSync(process.execPath, [join(HERE, "run.mjs")], {
    encoding: "utf8",
    timeout: 60_000,
    env: { ...BASE_ENV, WORKER_TEST_DIR: join(HERE, "fixtures", fixture), ...env },
  });

for (const [reporter, summary] of [["tap", /# duration_ms/], ["spec", /duration_ms/]]) {
  test(`a failing run prints the failing test, its error and the summary (${reporter} reporter)`, () => {
    const r = runner("run-fail", { WORKER_TEST_REPORTER: reporter });
    assert.equal(r.status, 1, r.stdout + r.stderr);
    assert.match(r.stdout, /the failing one/);
    assert.match(r.stdout, /marker-expected-one-got-two/);
    assert.match(r.stdout, /passes/);
    assert.match(r.stdout, summary);
    // The timing table goes to stderr; stdout stays what the reporter wrote.
    assert.match(r.stderr, /per-file wall time, slowest first/);
    assert.match(r.stderr, /bad\.test\.mjs +\d+\.\d s/);
    assert.match(r.stderr, /ok\.test\.mjs +\d+\.\d s/);
    assert.match(r.stderr, /2\/2 files, run [\d.]+ s, sum of files [\d.]+ s, concurrency \d+, availableParallelism \d+/);
    assert.doesNotMatch(r.stdout, /per-file wall time/);
  });
}

test("the whole-run bound names the unfinished file, kills it and exits non-zero", () => {
  const r = runner("run-hang", { WORKER_TEST_TOTAL_MS: "3000" });
  assert.notEqual(r.error?.code, "ETIMEDOUT", "run.mjs never ended");
  assert.equal(r.status, 1, r.stdout + r.stderr);
  assert.match(r.stderr, /run exceeded 3 s/);
  assert.match(r.stderr, /stuck\.test\.mjs \(running \d+ s\)/);
});

test("a run where no file finishes within the stall bound is cut, naming what it waits for", () => {
  const r = runner("run-hang", { WORKER_TEST_STALL_MS: "3000", WORKER_TEST_TOTAL_MS: "120000" });
  assert.notEqual(r.error?.code, "ETIMEDOUT", "run.mjs never ended");
  assert.equal(r.status, 1, r.stdout + r.stderr);
  assert.match(r.stderr, /no test file finished in 3 s/);
  assert.match(r.stderr, /waiting for: stuck\.test\.mjs \(running \d+ s\)/);
  // One timing table: a second, empty one once hid the first.
  assert.equal(r.stderr.match(/per-file wall time/g).length, 1, r.stderr);
});

test("a slow run that keeps finishing files outlives the stall bound", () => {
  // 9 s of files under a 7 s stall bound: each finish (1, 5, 9 s) starts the bound again.
  const r = runner("run-slow", { WORKER_TEST_STALL_MS: "7000" });
  assert.equal(r.status, 0, r.stdout + r.stderr);
  assert.match(r.stderr, /3\/3 files/);
});

test("WORKER_TEST_SHARD runs only that shard's files; the shards together run all", () => {
  const ran = (k) => {
    const r = runner("run-fail", { WORKER_TEST_REPORTER: "tap", WORKER_TEST_SHARD: `${k}/${SHARD_COUNT}` });
    return [...r.stderr.matchAll(/^ {2}(\S+\.test\.mjs) /gm)].map((m) => m[1]);
  };
  const all = Array.from({ length: SHARD_COUNT }, (_, i) => ran(i + 1)).flat();
  assert.deepEqual(all.sort(), ["bad.test.mjs", "ok.test.mjs"]);
});

test("a malformed WORKER_TEST_SHARD fails the run instead of running everything", () => {
  const r = runner("run-fail", { WORKER_TEST_SHARD: `${SHARD_COUNT + 1}/${SHARD_COUNT}` });
  assert.notEqual(r.status, 0);
  assert.match(r.stderr, /WORKER_TEST_SHARD/);
});

test("WORKER_TEST_ONLY runs just the named files", () => {
  const r = runner("run-fail", { WORKER_TEST_REPORTER: "tap", WORKER_TEST_ONLY: "ok.test.mjs" });
  assert.equal(r.status, 0, r.stdout + r.stderr);
  assert.match(r.stderr, /1\/1 files/);
  assert.doesNotMatch(r.stderr, /bad\.test\.mjs/);
});

test("WORKER_TEST_ONLY naming a missing file fails and names it", () => {
  const r = runner("run-fail", { WORKER_TEST_REPORTER: "tap", WORKER_TEST_ONLY: "ok.test.mjs,nope.test.mjs" });
  assert.equal(r.status, 1, r.stdout + r.stderr);
  assert.match(r.stderr, /does not exist.*: nope\.test\.mjs$/m);
  assert.doesNotMatch(r.stderr, /: ok\.test\.mjs/);
});
