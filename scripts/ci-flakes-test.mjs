// Tests scripts/ci-flakes.mjs on made-up runs: no network. Run by scripts/check.
import assert from "node:assert/strict";
import { analyse, failedTests, render, table } from "./ci-flakes.mjs";

const at = (m) => new Date(Date.UTC(2026, 11, 10, 0, m)).toISOString();
const run = (id, sha, conclusion, start, end, attempt = 1) => ({ id, head_sha: sha, conclusion, run_attempt: attempt, run_started_at: at(start), updated_at: at(end) });
const webkit = { name: "admin in WebKit", step: "Run scripts/webkit-smoke" };
const shard = { name: "check shard 5", step: "Run scripts/check" };

// Run 1: failed once, rerun green (a rerun). Run 2 and 3: same commit, red then a new green run.
// Run 4: red and never green (a real bug, not a flake). Run 5: green first try.
const runs = [
  run(1, "aaa", "success", 20, 50, 2),
  run(2, "bbb", "failure", 0, 20),
  run(3, "bbb", "success", 30, 60),
  run(4, "ccc", "failure", 0, 10),
  run(5, "ddd", "success", 0, 10),
];
const events = analyse(runs, {
  attempts: (r) => (r.id === 1 ? [{ attempt: 1, run_started_at: at(0), jobs: [webkit] }] : []),
  failedJobs: (r) => (r.id === 2 ? [shard] : []),
});
assert.deepEqual(events.map((e) => [e.run, e.attempt, e.waitMs / 60000]), [[1, 1, 50], [2, 1, 60]]);

const rows = table(events);
assert.deepEqual(rows.map((r) => [r.label, r.count, r.waitMin]), [
  ["check shard 5: Run scripts/check", 1, 60], // equal counts: the costlier first
  ["admin in WebKit: Run scripts/webkit-smoke", 1, 50],
]);
assert.match(render(rows), /admin in WebKit/);
assert.equal(render([]), "No run went red then green on the same commit.");

// The same failure twice counts twice, and a run with no failed job read is still listed.
const twice = table([{ run: 7, waitMs: 60000, jobs: [shard] }, { run: 8, waitMs: 120000, jobs: [shard] }, { run: 9, waitMs: 0, jobs: [] }]);
assert.deepEqual(twice.map((r) => [r.label, r.count, r.waitMin]), [["check shard 5: Run scripts/check", 2, 3], ["(no failed job read): (no step)", 1, 0]]);

const log = [
  "check shard 8/8\tUNKNOWN STEP\t2026-12-09T20:28:41.9250425Z not ok 49 - timeout: a receiver that never answers",
  "check shard 8/8\tUNKNOWN STEP\t2026-12-09T20:28:41.9251298Z     not ok 3 - nested (indented: ignored)",
  "check shard 1/8\tUNKNOWN STEP\t2026-12-09T20:47:31.1360653Z ---- plugins::use_activates stdout ----",
].join("\n");
assert.deepEqual(failedTests(log), ["timeout: a receiver that never answers", "plugins::use_activates"]);
console.log("ci-flakes-test: ok");
