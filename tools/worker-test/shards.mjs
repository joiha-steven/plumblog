// Which test files belong to which CI shard (WORKER_TEST_SHARD=k/n, see run.mjs).
// shards.json lists the files by measured CI time (4 cores, main run 46235332489, 2026-11-29;
// "times_s" is that measurement, kept for the next rebalance). Shard 1 also runs the rest of
// scripts/check and scripts/perf (about 6 min), so it gets only small files (about 80 s of file
// time); shards 2 and 3 split the rest (about 650 s each), so all three end together.
// theme.test.mjs starts nine Workers: once all at once beside editor-sync and migrations (shard
// 3), one missed the 60 s readiness window (run 46251492477). It now starts them three at a time
// and runs on shard 2, without the two heaviest files; its log prints each start's time.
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
