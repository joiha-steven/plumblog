// Runs every tools/worker-test/*.test.mjs like `node --test` (one process per file, in
// parallel), with bounds on the run: when one is exceeded, the files it was waiting for are
// named and the run fails, instead of sitting idle until CI cancels the job.
// A single stuck test is named sooner by the per-test timer in harness.mjs.
import { mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { availableParallelism, tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { run } from "node:test";
import { spec, tap } from "node:test/reporters";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseShard, shardMap, timeOf } from "./shards.mjs";

// Measured on CI (4 cores, concurrency 3): the files sum to about 6900 s (2026-12-09); the run is
// CPU-bound, so CI splits it in ten jobs with WORKER_TEST_SHARD=k/10 (shards.mjs): shard 1 none
// (it runs the rest of scripts/check), shards 2 to 10 about 1200 s of files each (#288).
// Hang guards, not speed gates: a hang is normally caught much sooner by the per-test timer, so
// these only backstop what that cannot see. STALL: no file has finished for this long (the
// slowest file took 279 s on a slow runner). TOTAL: the hard end of a shard, 18 min, so this
// message comes before GitHub kills the job: its 30 min, less about 5 min of setup and build and
// up to 4 more when cold, leaves 3 min spare. One 600 s clock for the whole shard cut a healthy slow run with 24 of
// 25 files done (#886). shards.test.mjs still holds each shard's measured time under 450 s.
// WORKER_TEST_STALL_MS, _TOTAL_MS, _DIR and _REPORTER exist for run.test.mjs only.
const shard = parseShard(process.env.WORKER_TEST_SHARD);
const STALL_MS = Number(process.env.WORKER_TEST_STALL_MS ?? 420_000);
const TOTAL_MS = Number(process.env.WORKER_TEST_TOTAL_MS ?? (shard === undefined ? 1_800_000 : 1_080_000));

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

const short = (f) => (f.startsWith(dir) ? f.slice(dir.length + 1) : f);

// What the file processes have written so far (timing-hook.mjs): when each started, how long
// each finished one took.
function progress() {
  const started = new Map();
  const finished = new Map();
  try {
    for (const l of readFileSync(timingFile, "utf8").split("\n").filter(Boolean)) {
      const [f, a, b] = l.split("\t");
      if (a === "start") started.set(f, Number(b));
      else finished.set(f, Number(a));
    }
  } catch {
    // Nothing written yet.
  }
  return { started, finished };
}

// One line per finished file (slowest first), then the totals. On stderr so the TAP on stdout
// stays exactly what the reporter wrote. Files cut off by a bound have no line.
let printed = false;
function printTiming() {
  if (printed) return;
  printed = true;
  const rows = [...progress().finished].map(([f, ms]) => ({ name: short(f), ms })).sort((a, b) => b.ms - a.ms);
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

let failed = false;
const controller = new AbortController();
const stream = run({
  files,
  concurrency,
  signal: controller.signal,
  execArgv: ["--import", pathToFileURL(join(dirname(fileURLToPath(import.meta.url)), "timing-hook.mjs")).href],
});
stream.on("test:fail", () => (failed = true));
const reporter = (process.env.WORKER_TEST_REPORTER ?? (process.stdout.isTTY ? "spec" : "tap")) === "spec" ? spec : tap;
const out = stream.compose(reporter);
out.pipe(process.stdout);
// Leave when the reporter has written its last byte (summary included); exiting on the test
// stream's own end would cut the output short.
out.on("end", () => {
  clearInterval(watch);
  printTiming();
  process.exitCode = failed ? 1 : 0;
  process.stdout.write("", () => process.exit());
});

function cut(why) {
  const { started, finished } = progress();
  const running = files.filter((f) => started.has(f) && !finished.has(f));
  const names = running.map((f) => `${short(f)} (running ${Math.round((Date.now() - started.get(f)) / 1000)} s)`);
  const unstarted = files.filter((f) => !started.has(f)).map(short);
  console.error(
    `\nworker-test: FAIL: ${why}; waiting for: ${names.join(", ") || "no running file"}` +
      (unstarted.length > 0 ? `; not started: ${unstarted.join(", ")}` : "") +
      `\nworker-test: the runner now stops these files itself: an AbortError ("This operation was aborted") below is that, not a failed request.`,
  );
  controller.abort();
  printTiming();
  // scripts/worker-test's exit trap kills any wrangler group the aborted files left behind.
  setTimeout(() => process.exit(1), 2_000);
}

let done = 0;
let progressedAt = startedAt;
const watch = setInterval(() => {
  const { size } = progress().finished;
  if (size > done) [done, progressedAt] = [size, Date.now()];
  const over = Date.now() - startedAt >= TOTAL_MS ? `run exceeded ${TOTAL_MS / 1000} s` : null;
  const stalled = done < files.length && Date.now() - progressedAt >= STALL_MS ? `no test file finished in ${STALL_MS / 1000} s` : null;
  if (!over && !stalled) return;
  clearInterval(watch);
  cut(over ?? stalled);
}, 500);
watch.unref();
