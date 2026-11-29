// Which test files belong to which CI shard (WORKER_TEST_SHARD=k/n, see run.mjs).
// shards.json lists the files by measured CI time (4 cores; "times_s" is the measurement of
// run 46261628268, 2026-11-29, kept for the next rebalance). Shard 1 runs the rest of
// scripts/check and scripts/perf (about 6 min), so it gets no file at all and scripts/worker-test
// skips its build there; shards 2 and 3 split every file evenly (about 760 s each).
// theme.test.mjs starts nine Workers: once all at once beside editor-sync and migrations, one
// missed the 60 s readiness window (run 46251492477). It starts them three at a time and is kept
// apart from migrations; its log prints each start's time.
// A file not listed (new, or unmeasured) goes to shard (sum of its name's char codes) % n + 1:
// stable and spread out, so a new file needs no edit here; rebalance when the table drifts.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const table = JSON.parse(readFileSync(join(dirname(fileURLToPath(import.meta.url)), "shards.json"), "utf8"));
export const SHARD_COUNT = Object.keys(table.shards).length;

/** The 1-based shard of a test file name (no directory), out of SHARD_COUNT. */
export function shardOf(name) {
  for (const [k, names] of Object.entries(table.shards)) if (names.includes(name)) return Number(k);
  return ([...name].reduce((t, c) => t + c.charCodeAt(0), 0) % SHARD_COUNT) + 1;
}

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
