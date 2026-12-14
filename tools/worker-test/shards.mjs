// Which test files belong to which CI shard (WORKER_TEST_SHARD=k/n, see run.mjs).
// shards.json holds every file's measured CI time ("times_s", 4 cores, concurrency 3; "source"
// names the runs) and the shards made from it by rebalance.mjs: shard 1 runs the rest of
// scripts/check and scripts/perf, so it gets no file and scripts/worker-test skips its build
// there; shards 2 to n split the files so each one's wall time (rebalance.mjs wallTime) stays
// under 75% of a 600 s budget (shards.test.mjs fails past that). A new test file needs no entry:
// it runs on the lightest test shard (shardMap) until the PM runs
// `node tools/worker-test/rebalance.mjs --run <green CI run id>`, the only writer of shards.json;
// past 75% even then, add a shard.
// theme.test.mjs starts nine Workers: once all at once beside editor-sync and migrations, one
// missed the 60 s readiness window (run 46251492477). It starts them three at a time and is kept
// apart from migrations (rebalance.mjs KEEP_APART); its log prints each start's time.
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const table = JSON.parse(readFileSync(join(dirname(fileURLToPath(import.meta.url)), "shards.json"), "utf8"));
export const SHARD_COUNT = Object.keys(table.shards).length;

/** Seconds assumed for a file with no time in shards.json (a new file, until the PM rebalances). */
export const DEFAULT_S = 60;

/** A file's measured seconds (shards.json), DEFAULT_S when not listed. */
export const timeOf = (name) => table.times_s[name] ?? DEFAULT_S;

/**
 * Name -> 1-based shard for every test file in `names`. Listed files keep their shard. An
 * unlisted file (a new one: feature PRs never edit shards.json, only rebalance.mjs does) goes,
 * in name order, to the test shard (never shard 1, whose job runs the rest of scripts/check)
 * with the smallest total time so far, the lowest number on a tie. Same input, same answer, so
 * every CI job agrees without talking to the others.
 */
export function shardMap(names, shards = table.shards, time = timeOf) {
  const out = new Map();
  const load = {};
  for (const k of Object.keys(shards)) load[k] = 0;
  for (const [k, list] of Object.entries(shards)) {
    for (const n of list) {
      if (!names.includes(n)) continue;
      out.set(n, Number(k));
      load[k] += time(n);
    }
  }
  const testShards = Object.keys(shards).filter((k) => k !== "1");
  for (const n of [...names].filter((n) => !out.has(n)).sort()) {
    const k = testShards.reduce((best, c) => (load[c] < load[best] ? c : best));
    out.set(n, Number(k));
    load[k] += time(n);
  }
  return out;
}

const here = dirname(fileURLToPath(import.meta.url));
const realFiles = () => readdirSync(here).filter((f) => f.endsWith(".test.mjs"));

/** The 1-based shard of a test file of this directory, out of SHARD_COUNT. */
export const shardOf = (name) => shardMap(realFiles()).get(name);

/** Parses "k/n"; undefined means everything runs. Throws on a value that cannot be honoured. */
export function parseShard(value) {
  if (value === undefined || value === "") return undefined;
  const m = /^(\d+)\/(\d+)$/.exec(value);
  const k = m && Number(m[1]);
  if (!m || Number(m[2]) !== SHARD_COUNT || k < 1 || k > SHARD_COUNT) {
    throw new Error(`WORKER_TEST_SHARD must be 1/${SHARD_COUNT} .. ${SHARD_COUNT}/${SHARD_COUNT}, got "${value}"`);
  }
  return k;
}

export const listed = () => Object.values(table.shards).flat();
