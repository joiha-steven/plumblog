// Which test files belong to which CI shard (WORKER_TEST_SHARD=k/n, see run.mjs).
// shards.json holds every file's measured CI time ("times_s", 4 cores, concurrency 3; "source"
// names the runs) and the shards made from it by rebalance.mjs: shard 1 runs the rest of
// scripts/check and scripts/perf, so it gets no file and scripts/worker-test skips its build
// there; shards 2 to n split the files so each one's wall time (rebalance.mjs wallTime) stays
// under 75% of the 600 s cap (shards.test.mjs fails past that, and for a file missing from the
// table). After adding a test file, or when times drift, run
// `node tools/worker-test/rebalance.mjs --run <green CI run id>`; past 75% even then, add a shard.
// theme.test.mjs starts nine Workers: once all at once beside editor-sync and migrations, one
// missed the 60 s readiness window (run 46251492477). It starts them three at a time and is kept
// apart from migrations (rebalance.mjs KEEP_APART); its log prints each start's time.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const table = JSON.parse(readFileSync(join(dirname(fileURLToPath(import.meta.url)), "shards.json"), "utf8"));
export const SHARD_COUNT = Object.keys(table.shards).length;

/** The 1-based shard of a test file name (no directory), out of SHARD_COUNT. */
export function shardOf(name) {
  for (const [k, names] of Object.entries(table.shards)) if (names.includes(name)) return Number(k);
  // Not listed yet (shards.test.mjs fails until it is): a test shard, never shard 1, whose job
  // runs the rest of scripts/check and would otherwise build the Worker for it.
  return ([...name].reduce((t, c) => t + c.charCodeAt(0), 0) % (SHARD_COUNT - 1)) + 2;
}

/** A file's measured seconds (shards.json), 0 when not listed. */
export const timeOf = (name) => table.times_s[name] ?? 0;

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
