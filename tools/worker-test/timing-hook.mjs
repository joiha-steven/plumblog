// Preloaded into every test file's process by run.mjs (--import). On exit it appends
// "<file>\t<wall ms>" to WORKER_TEST_TIMING_FILE: node:test's own durations leave out
// top-level work (wrangler start, imports) and arrive in file order, not at the time.
import { appendFileSync } from "node:fs";
import { performance } from "node:perf_hooks";

const out = process.env.WORKER_TEST_TIMING_FILE;
if (out) {
  process.on("exit", () => {
    try {
      appendFileSync(out, `${process.argv[1]}\t${Math.round(performance.now())}\n`);
    } catch {
      // Timing is a diagnostic; it must never fail a test run.
    }
  });
}
