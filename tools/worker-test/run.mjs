// Runs every tools/worker-test/*.test.mjs like `node --test` (one process per file, in
// parallel), with a bound on the whole run: when it is exceeded, the files that have not
// finished are named and the run fails, instead of sitting idle until CI cancels the job.
// A single stuck test is named sooner by the per-test timer in harness.mjs.
import { readdirSync } from "node:fs";
import { availableParallelism } from "node:os";
import { dirname, join } from "node:path";
import { run } from "node:test";
import { spec, tap } from "node:test/reporters";
import { fileURLToPath } from "node:url";

// A hang guard, not a speed gate: a hang is normally caught much sooner by the per-test timer,
// so this only backstops what that cannot see. 15 min since 2026-11-29: main's CI run took 564 s
// of the old 600 s and a PR's run hit the cap with nothing failing (speed-up: issue #168);
// lower it again once the suite is faster.
// WORKER_TEST_TOTAL_MS, WORKER_TEST_DIR and WORKER_TEST_REPORTER exist for run.test.mjs only.
const TOTAL_MS = Number(process.env.WORKER_TEST_TOTAL_MS ?? 900_000);

const dir = process.env.WORKER_TEST_DIR ?? dirname(fileURLToPath(import.meta.url));
const files = readdirSync(dir)
  .filter((f) => f.endsWith(".test.mjs"))
  .sort()
  .map((f) => join(dir, f));

const unfinished = new Set(files);
let failed = false;
const controller = new AbortController();
const stream = run({ files, concurrency: Math.max(1, availableParallelism() - 1), signal: controller.signal });
stream.on("test:summary", (d) => unfinished.delete(d.file));
stream.on("test:fail", () => (failed = true));
const reporter = (process.env.WORKER_TEST_REPORTER ?? (process.stdout.isTTY ? "spec" : "tap")) === "spec" ? spec : tap;
const out = stream.compose(reporter);
out.pipe(process.stdout);
// Leave when the reporter has written its last byte (summary included); exiting on the test
// stream's own end would cut the output short.
out.on("end", () => {
  process.exitCode = failed ? 1 : 0;
  process.stdout.write("", () => process.exit());
});

setTimeout(() => {
  const names = [...unfinished].map((f) => `  ${f.slice(dir.length + 1)}`).join("\n");
  console.error(`\nworker-test: FAIL: run exceeded ${TOTAL_MS / 1000} s; files not yet reported finished (reports arrive in file order, so a later file may be done):\n${names}`);
  controller.abort();
  // scripts/worker-test's exit trap kills any wrangler group the aborted files left behind.
  setTimeout(() => process.exit(1), 2_000);
}, TOTAL_MS).unref();
