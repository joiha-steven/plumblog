// Runs every tools/worker-test/*.test.mjs like `node --test` (one process per file, in
// parallel), with a bound on the whole run: when it is exceeded, the files that have not
// finished are named and the run fails, instead of sitting idle until CI cancels the job.
// A single stuck test is named sooner by the per-test timer in harness.mjs.
import { mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { availableParallelism, tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { run } from "node:test";
import { spec, tap } from "node:test/reporters";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseShard, shardMap, timeOf } from "./shards.mjs";

// Measured on CI (4 cores, concurrency 3): the files sum to about 6900 s (2026-12-09); the run is
// CPU-bound, so CI splits it in nine jobs with WORKER_TEST_SHARD=k/9 (shards.mjs): shard 1 none
// (it runs the rest of scripts/check), shards 2 to 9 about 1000 s of files each (#288).
// A hang guard, not a speed gate: a hang is normally caught much sooner by the per-test timer,
// so this only backstops what that cannot see. 15 min while one job ran the whole suite (564 s);
// back to 10 min per CI shard since the third shard (issue #168), over twice the slowest one.
// A run without WORKER_TEST_SHARD (scripts/check on a laptop) runs every file, so it keeps 15 min:
// a 4-core machine needs about 8.
// WORKER_TEST_TOTAL_MS, WORKER_TEST_DIR and WORKER_TEST_REPORTER exist for run.test.mjs only.
const shard = parseShard(process.env.WORKER_TEST_SHARD);
const TOTAL_MS = Number(process.env.WORKER_TEST_TOTAL_MS ?? (shard === undefined ? 900_000 : 600_000));

// WORKER_TEST_ONLY=a.test.mjs,b.test.mjs (scripts/worker-test --only=...) runs just those.
const only = process.env.WORKER_TEST_ONLY ? process.env.WORKER_TEST_ONLY.split(",") : undefined;

const dir = process.env.WORKER_TEST_DIR ?? dirname(fileURLToPath(import.meta.url));
const all = readdirSync(dir).filter((f) => f.endsWith(".test.mjs"));
const shardOfFile = shardMap(all);
const files = all
  .filter((f) => shard === undefined || shardOfFile.get(f) === shard)
  .filter((f) => only === undefined || only.includes(f))
  // Longest first (measured, shards.json), so no long file starts last and runs alone past the
  // others; ties and unmeasured files by name.
  .sort((a, b) => timeOf(b) - timeOf(a) || a.localeCompare(b))
  .map((f) => join(dir, f));

const missing = only ? only.filter((f) => !files.some((p) => p.endsWith(`/${f}`))) : [];
if (missing.length > 0) {
  console.error(`worker-test: FAIL: --only names a file that does not exist or is not in this shard: ${missing.join(", ")}`);
  process.exit(1);
}

const concurrency = Math.max(1, availableParallelism() - 1);
const startedAt = Date.now();
const timingDir = mkdtempSync(join(tmpdir(), "plumblog-worker-timing."));
const timingFile = join(timingDir, "times.tsv");
process.env.WORKER_TEST_TIMING_FILE = timingFile; // inherited by the file processes

// One line per finished file (slowest first), then the totals. On stderr so the TAP on stdout
// stays exactly what the reporter wrote. Files cut off by the bound have no line.
function printTiming() {
  let rows = [];
  try {
    rows = readFileSync(timingFile, "utf8").trim().split("\n").filter(Boolean).map((l) => {
      const [f, ms] = l.split("\t");
      return { name: f.startsWith(dir) ? f.slice(dir.length + 1) : f, ms: Number(ms) };
    });
  } catch {
    // No file finished, nothing to print.
  }
  rows.sort((a, b) => b.ms - a.ms);
  const w = Math.max(0, ...rows.map((r) => r.name.length));
  const lines = rows.map((r) => `  ${r.name.padEnd(w)}  ${(r.ms / 1000).toFixed(1).padStart(6)} s`);
  const sum = rows.reduce((t, r) => t + r.ms, 0);
  console.error(
    `\nworker-test: per-file wall time, slowest first\n${lines.join("\n")}\n` +
      `worker-test: ${rows.length}/${files.length} files, run ${((Date.now() - startedAt) / 1000).toFixed(1)} s, ` +
      `sum of files ${(sum / 1000).toFixed(1)} s, concurrency ${concurrency}, availableParallelism ${availableParallelism()}`,
  );
  rmSync(timingDir, { recursive: true, force: true });
}

const unfinished = new Set(files);
let failed = false;
const controller = new AbortController();
const stream = run({
  files,
  concurrency,
  signal: controller.signal,
  execArgv: ["--import", pathToFileURL(join(dirname(fileURLToPath(import.meta.url)), "timing-hook.mjs")).href],
});
stream.on("test:summary", (d) => unfinished.delete(d.file));
stream.on("test:fail", () => (failed = true));
const reporter = (process.env.WORKER_TEST_REPORTER ?? (process.stdout.isTTY ? "spec" : "tap")) === "spec" ? spec : tap;
const out = stream.compose(reporter);
out.pipe(process.stdout);
// Leave when the reporter has written its last byte (summary included); exiting on the test
// stream's own end would cut the output short.
out.on("end", () => {
  printTiming();
  process.exitCode = failed ? 1 : 0;
  process.stdout.write("", () => process.exit());
});

setTimeout(() => {
  const names = [...unfinished].map((f) => `  ${f.slice(dir.length + 1)}`).join("\n");
  console.error(`\nworker-test: FAIL: run exceeded ${TOTAL_MS / 1000} s; files not yet reported finished (reports arrive in file order, so a later file may be done):\n${names}`);
  controller.abort();
  printTiming();
  // scripts/worker-test's exit trap kills any wrangler group the aborted files left behind.
  setTimeout(() => process.exit(1), 2_000);
}, TOTAL_MS).unref();
