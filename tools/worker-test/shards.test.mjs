// The CI shards (shards.mjs) run every test file exactly once between them, shards.json names
// every file with its measured time and only files that exist, and the test shards' summed times
// stay within 10% of each other (#288). rebalance.mjs, which writes shards.json, is checked here too.
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { assign, KEEP_APART, parseTimes } from "./rebalance.mjs";
import { listed, parseShard, SHARD_COUNT, shardOf } from "./shards.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const files = readdirSync(here).filter((f) => f.endsWith(".test.mjs"));
const table = JSON.parse(readFileSync(join(here, "shards.json"), "utf8"));
const REBALANCE = "run `node tools/worker-test/rebalance.mjs --run <green CI run id>` (or put a local time in times_s first)";
/** How far apart the test shards' summed times may drift before CI nears the cap on one of them. */
const SPREAD = 1.1;

test("every test file is in exactly one shard", () => {
  const count = new Map(files.map((f) => [f, 0]));
  for (let k = 1; k <= SHARD_COUNT; k++) for (const f of files) if (shardOf(f) === k) count.set(f, count.get(f) + 1);
  const bad = [...count].filter(([, n]) => n !== 1);
  assert.deepEqual(bad, [], "files in no shard or in two");
});

test("shards.json lists each file once and only files that exist", () => {
  const l = listed();
  assert.deepEqual(l.filter((f, i) => l.indexOf(f) !== i), [], "listed twice");
  assert.deepEqual(l.filter((f) => !files.includes(f)), [], "listed but missing: remove from shards.json");
});

test("every test file is listed in shards.json with a measured time", () => {
  const l = new Set(listed());
  assert.deepEqual(files.filter((f) => !l.has(f)), [], `not in any shard: ${REBALANCE}`);
  assert.deepEqual(files.filter((f) => typeof table.times_s[f] !== "number"), [], `no time in times_s: ${REBALANCE}`);
  assert.deepEqual(Object.keys(table.times_s).filter((f) => !files.includes(f)), [], "times_s names a file that is gone: remove it");
});

test("the test shards' measured times are within 10% of each other; shard 1 has none", () => {
  assert.deepEqual(table.shards["1"], [], "shard 1 runs the rest of scripts/check");
  const sums = Object.entries(table.shards)
    .filter(([k]) => k !== "1")
    .map(([k, list]) => [k, list.reduce((t, f) => t + (table.times_s[f] ?? 0), 0)]);
  const max = Math.max(...sums.map((x) => x[1]));
  const min = Math.min(...sums.map((x) => x[1]));
  assert.ok(max <= min * SPREAD, `shard sums ${sums.map(([k, v]) => `${k}: ${v.toFixed(0)} s`).join(", ")} are more than 10% apart: ${REBALANCE}`);
});

test("KEEP_APART pairs never share a shard", () => {
  for (const [a, b] of KEEP_APART) assert.notEqual(shardOf(a), shardOf(b), `${a} and ${b}`);
});

test("an unlisted file gets a stable test shard, never shard 1", () => {
  for (const name of ["brand-new-file.test.mjs", "a.test.mjs", "zz-other.test.mjs"]) {
    const k = shardOf(name);
    assert.ok(k >= 2 && k <= SHARD_COUNT, `${name}: ${k}`);
    assert.equal(shardOf(name), k);
  }
});

test("rebalance reads run.mjs's table from a CI log, and stops at its end", () => {
  const log = [
    "2026-12-01T10:01:25.1Z worker-test: per-file wall time, slowest first",
    "2026-12-01T10:01:25.1Z   editor-sync.test.mjs           120.5 s",
    "2026-12-01T10:01:25.1Z   r2cron.test.mjs                  9.0 s",
    "2026-12-01T10:01:25.1Z worker-test: 2/2 files, run 130.0 s, sum of files 129.5 s",
    "2026-12-01T10:01:25.1Z   later.test.mjs                   1.0 s",
  ].join("\n");
  assert.deepEqual([...parseTimes(log)], [["editor-sync.test.mjs", 120.5], ["r2cron.test.mjs", 9]]);
});

test("rebalance fills the lightest shard longest first, keeps pairs apart and never uses shard 1", () => {
  const times = new Map([["theme.test.mjs", 100], ["migrations.test.mjs", 90], ["a.test.mjs", 80], ["b.test.mjs", 30], ["c.test.mjs", 20], ["d.test.mjs", 10]]);
  const shards = assign(times, 3);
  // theme 100 -> 2; migrations 90 -> 3 (apart); a 80 -> 3 (90 < 100); b, c, d -> 2 (lighter each time).
  assert.deepEqual(shards, { 1: [], 2: ["b.test.mjs", "c.test.mjs", "d.test.mjs", "theme.test.mjs"], 3: ["a.test.mjs", "migrations.test.mjs"] });
  // Two test shards only, and the pair would land together by size: kept apart anyway.
  const forced = assign(new Map([["theme.test.mjs", 100], ["x.test.mjs", 95], ["migrations.test.mjs", 5]]), 3);
  assert.notDeepEqual(
    Object.values(forced).find((l) => l.includes("theme.test.mjs")),
    Object.values(forced).find((l) => l.includes("migrations.test.mjs")),
  );
});

test("WORKER_TEST_SHARD is parsed strictly", () => {
  assert.equal(parseShard(undefined), undefined);
  const n = SHARD_COUNT;
  assert.equal(parseShard(`${n}/${n}`), n);
  for (const bad of [`0/${n}`, `${n + 1}/${n}`, `1/${n + 1}`, "x", "1"]) assert.throws(() => parseShard(bad), /WORKER_TEST_SHARD/, bad);
});
