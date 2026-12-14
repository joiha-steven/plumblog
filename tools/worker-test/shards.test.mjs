// The CI shards (shards.mjs) run every test file exactly once between them (a file not in
// shards.json still runs: feature PRs never edit it), shards.json names only files that exist
// with their measured time, and every test shard's wall time stays under 75% of the 600 s budget (#288). rebalance.mjs, which writes shards.json, is checked here
// too, and that no file starts its Workers concurrently.
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { assign, KEEP_APART, parseTimes, SLOTS, wallTime } from "./rebalance.mjs";
import { DEFAULT_S, listed, parseShard, SHARD_COUNT, shardMap, shardOf } from "./shards.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const files = readdirSync(here).filter((f) => f.endsWith(".test.mjs"));
const table = JSON.parse(readFileSync(join(here, "shards.json"), "utf8"));
const REBALANCE = "run `node tools/worker-test/rebalance.mjs --run <green CI run id>` (or put a local time in times_s first)";
/** A test shard's wall time may use this much of the 600 s budget: CI runners vary by ~10%, and a slow one far more (run.mjs's bounds sit well above). */
const HEADROOM = 0.75;
const CAP_S = 600;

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

test("times_s names only files that exist, and every listed file has a time", () => {
  assert.deepEqual(listed().filter((f) => typeof table.times_s[f] !== "number"), [], `no time in times_s: ${REBALANCE}`);
  assert.deepEqual(Object.keys(table.times_s).filter((f) => !files.includes(f)), [], "times_s names a file that is gone: remove it");
});

test("every test shard's wall time is at most 75% of the 600 s budget; shard 1 has none", () => {
  assert.deepEqual(table.shards["1"], [], "shard 1 runs the rest of scripts/check");
  const walls = Object.entries(table.shards)
    .filter(([k]) => k !== "1")
    .map(([k]) => [k, wallTime(files.filter((f) => shardOf(f) === Number(k)), (f) => table.times_s[f] ?? DEFAULT_S)]);
  const over = walls.filter(([, s]) => s > HEADROOM * CAP_S);
  assert.deepEqual(over, [], `shard wall times ${walls.map(([k, s]) => `${k}: ${s.toFixed(0)} s`).join(", ")}: ${REBALANCE}, or add a shard (check.yml's matrix and --shards)`);
});

test("wallTime runs files longest first, each into the freest slot, as run.mjs does", () => {
  const t = { a: 300, b: 100, c: 100, d: 100, e: 100 };
  // 3 slots: a | b, e | c, d -> 300, 200, 200.
  assert.equal(wallTime(["a", "b", "c", "d", "e"], (f) => t[f], 3), 300);
  assert.equal(wallTime(["b", "c", "d", "e"], (f) => t[f], 3), 200);
  assert.equal(wallTime([], (f) => t[f], 3), 0);
  assert.equal(SLOTS, 3);
});


test("KEEP_APART pairs never share a shard", () => {
  for (const [a, b] of KEEP_APART) assert.notEqual(shardOf(a), shardOf(b), `${a} and ${b}`);
});

test("an unlisted file runs in exactly one test shard, never shard 1, and the pick is stable", () => {
  const names = [...files, "brand-new-file.test.mjs", "a-new.test.mjs"];
  const m = shardMap(names);
  for (const n of ["brand-new-file.test.mjs", "a-new.test.mjs"]) assert.ok(m.get(n) >= 2 && m.get(n) <= SHARD_COUNT, `${n}: ${m.get(n)}`);
  assert.deepEqual([...shardMap(names)], [...m], "same input, same shards");
  // The union of the shards is every file once, listed or not.
  const per = Array.from({ length: SHARD_COUNT }, (_, i) => names.filter((n) => m.get(n) === i + 1));
  assert.deepEqual(per.flat().sort(), [...names].sort());
});

test("unlisted files go, by name, to the test shard with the smallest total, lowest number on a tie", () => {
  const shards = { 1: [], 2: ["big.test.mjs"], 3: ["small.test.mjs"], 4: [] };
  const t = { "big.test.mjs": 100, "small.test.mjs": 10 };
  const m = shardMap(["big.test.mjs", "small.test.mjs", "b.test.mjs", "a.test.mjs", "c.test.mjs"], shards, (f) => t[f] ?? 60);
  // a -> 4 (empty), b -> 3 (10 vs 60), c -> 4 (60 vs 70).
  assert.deepEqual([m.get("a.test.mjs"), m.get("b.test.mjs"), m.get("c.test.mjs")], [4, 3, 4]);
  assert.equal(m.get("big.test.mjs"), 2);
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

/** The text of the call opened at `open` (its "("), strings skipped: to its matching ")". */
function callText(src, open) {
  let depth = 0;
  for (let i = open; i < src.length; i++) {
    const c = src[i];
    if (c === '"' || c === "'" || c === "`") {
      for (i++; i < src.length && src[i] !== c; i++) if (src[i] === "\\") i++;
    } else if (c === "(") depth++;
    else if (c === ")" && --depth === 0) return src.slice(open, i + 1);
  }
  return src.slice(open);
}

/** `file:line` of every Promise.all whose call starts a Worker. */
export function concurrentStarts(sources) {
  const found = [];
  for (const [file, src] of sources) {
    for (const m of src.matchAll(/Promise\.all\(/g)) {
      if (/\bstartWorker\(/.test(callText(src, m.index + m[0].length - 1))) found.push(`${file}:${src.slice(0, m.index).split("\n").length}`);
    }
  }
  return found;
}

// Shards run three files at once: a file that also starts its Workers at once missed the 60 s
// ready window on CI (limit-key.test.mjs, theme.test.mjs, entry.test.mjs). harness.test.mjs starts
// three at once on purpose, to test the port lock; this file names the pattern in its own check.
test("no test file starts Workers concurrently: harness.mjs startWorkers starts them in turn", () => {
  const sources = files.filter((f) => f !== "harness.test.mjs" && f !== "shards.test.mjs").map((f) => [f, readFileSync(join(here, f), "utf8")]);
  assert.deepEqual(concurrentStarts(sources), [], "use startWorkers([...configs]) from harness.mjs");
  const batched = "for (const b of batches) {\n  await Promise.all(\n    b.map(async (o) => {\n      const t0 = Date.now();\n      w.push(await startWorker(o));\n    }),\n  );\n}";
  const plain = "a;\n[p, q] = await Promise.all([startWorker({ seedSql: `x);` }), startWorker({})]);\nawait Promise.all(ws.map((w) => w.stop()));";
  assert.deepEqual(concurrentStarts([["x.test.mjs", plain], ["y.test.mjs", batched]]), ["x.test.mjs:2", "y.test.mjs:2"]);
});
