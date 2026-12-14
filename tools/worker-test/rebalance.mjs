// Rewrites shards.json from measured CI times (issue #288): every Worker test file with its
// time, and the shards filled longest file first into the lightest one, so their sums stay even.
// shards.test.mjs holds each shard's wallTime() (how run.mjs runs it: longest first, SLOTS at a
// time) under 75% of a 600 s budget, and fails when a file is missing. Packing by wall time instead
// of sums was tried: within 6 s of this on the 2026-12-07 times, so the simpler rule stays.
//
//   node tools/worker-test/rebalance.mjs [--shards <n>] --run <id> [--run <id> ...]  # CI runs
//   node tools/worker-test/rebalance.mjs [--shards <n>] <job log> [<job log> ...]     # saved logs
//
// --shards sets the job count (check.yml's matrix, shard 1 included); default: shards.json's.
//
// Each shard job's log ends with run.mjs's table ("per-file wall time, slowest first"). Runs or
// logs are read in the order given and a later one wins, so pass the newest last; a file none
// of them timed (cut off by the cap, or new) keeps its time from the current shards.json. A
// file with no time at all is an error: run it once on CI (or put a local time in times_s).
// Shard 1 runs the rest of scripts/check and gets no file; KEEP_APART pairs never share one.
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const dir = dirname(fileURLToPath(import.meta.url));
const path = join(dir, "shards.json");

/** theme.test.mjs starts nine Workers: beside migrations one once missed its readiness window. */
export const KEEP_APART = [["theme.test.mjs", "migrations.test.mjs"]];

/** Per-file seconds from a job log (run.mjs printTiming); CI prefixes each line with a timestamp. */
export function parseTimes(log) {
  const times = new Map();
  let inTable = false;
  for (const raw of log.split("\n")) {
    const line = raw.replace(/^\d{4}-\d\d-\d\dT[\d:.]+Z /, "");
    if (line.includes("worker-test: per-file wall time")) {
      inTable = true;
      continue;
    }
    if (!inTable) continue;
    const m = /^ {2}(\S+\.test\.mjs)\s+([\d.]+) s$/.exec(line);
    if (m) times.set(m[1], Number(m[2]));
    else inTable = false;
  }
  return times;
}

/** Files run at once in a CI shard: run.mjs's concurrency on the 4-core runners (cores - 1). */
export const SLOTS = 3;

/** A shard's wall time as run.mjs runs it: longest first, each file into the freest of `slots`;
 * at least its longest file, about its sum / slots when no file dominates. */
export function wallTime(files, timeOf, slots = SLOTS) {
  const load = Array(slots).fill(0);
  for (const s of files.map(timeOf).sort((a, b) => b - a)) load[load.indexOf(Math.min(...load))] += s;
  return Math.max(...load);
}

/**
 * Files into shards 2..count, longest first, each into the lightest shard that holds none of its
 * KEEP_APART partners (ties: the lower shard). Returns { "1": [], "2": [...], ... }, names sorted.
 */
export function assign(times, count) {
  const shards = Array.from({ length: count + 1 }, () => ({ files: [], sum: 0 }));
  const order = [...times].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
  for (const [file, s] of order) {
    const apart = KEEP_APART.flatMap((p) => (p.includes(file) ? p.filter((x) => x !== file) : []));
    let best = 0;
    for (let k = 2; k <= count; k++) {
      if (shards[k].files.some((f) => apart.includes(f))) continue;
      if (best === 0 || shards[k].sum < shards[best].sum) best = k;
    }
    if (best === 0) throw new Error(`rebalance: no shard can take ${file} (KEEP_APART)`);
    shards[best].files.push(file);
    shards[best].sum += s;
  }
  return Object.fromEntries(shards.slice(1).map((s, i) => [String(i + 1), s.files.sort()]));
}

function jobLogs(run) {
  const ids = execFileSync("gh", ["api", `repos/{owner}/{repo}/actions/runs/${run}/jobs`, "-q", '.jobs[]|select(.name|test("shard"))|.id'], { encoding: "utf8" })
    .trim()
    .split("\n")
    .filter(Boolean);
  return ids.map((id) => execFileSync("gh", ["api", `repos/{owner}/{repo}/actions/jobs/${id}/logs`], { encoding: "utf8", maxBuffer: 256 << 20 }));
}

function main(args) {
  const table = JSON.parse(readFileSync(path, "utf8"));
  const runs = [];
  const logs = [];
  let count = Object.keys(table.shards).length;
  for (let i = 0; i < args.length; i++) {
    if (args[i] === "--run") runs.push(args[++i]);
    else if (args[i] === "--shards") count = Number(args[++i]);
    else logs.push(readFileSync(args[i], "utf8"));
  }
  if (!runs.length && !logs.length) throw new Error("rebalance: give --run <id> or job log files");
  for (const r of runs) logs.push(...jobLogs(r));
  const measured = new Map();
  for (const log of logs) for (const [f, s] of parseTimes(log)) measured.set(f, s);
  const files = readdirSync(dir).filter((f) => f.endsWith(".test.mjs")).sort();
  const times = new Map();
  const none = [];
  for (const f of files) {
    const s = measured.get(f) ?? table.times_s[f];
    if (s === undefined) none.push(f);
    else times.set(f, s);
  }
  if (none.length) throw new Error(`rebalance: no time for ${none.join(", ")}: run them once on CI, or put a local time in times_s`);
  if (!Number.isInteger(count) || count < 2) throw new Error("rebalance: --shards needs a whole number of at least 2");
  const shards = assign(times, count);
  const out = {
    source: runs.length ? `CI runs ${runs.join(", ")} (later wins), ${new Date().toISOString().slice(0, 10)}` : `job logs, ${new Date().toISOString().slice(0, 10)}`,
    times_s: Object.fromEntries([...times].sort((a, b) => a[0].localeCompare(b[0]))),
    shards,
  };
  writeFileSync(path, `${JSON.stringify(out, null, 1)}\n`);
  for (const [k, list] of Object.entries(shards)) {
    const sum = list.reduce((t, f) => t + times.get(f), 0);
    const wall = wallTime(list, (f) => times.get(f));
    console.log(`shard ${k}: ${list.length} files, sum ${sum.toFixed(1)} s, wall ~${wall.toFixed(1)} s`);
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv.slice(2));
  } catch (e) {
    console.error(e.message);
    process.exit(1);
  }
}
