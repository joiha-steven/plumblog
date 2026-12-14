// Preloaded into every test file's process by run.mjs (--import). It appends to
// WORKER_TEST_TIMING_FILE "<file>\tstart\t<epoch ms>" at once and "<file>\t<wall ms>" on exit:
// node:test's own durations leave out top-level work (wrangler start, imports) and arrive in
// file order, not at the time, so run.mjs's bounds and table read these instead.
import { appendFileSync } from "node:fs";
import { performance } from "node:perf_hooks";

const out = process.env.WORKER_TEST_TIMING_FILE;
const note = (line) => {
  try {
    appendFileSync(out, `${process.argv[1]}\t${line}\n`);
  } catch {
    // Timing is a diagnostic; it must never fail a test run.
  }
};
if (out) {
  note(`start\t${Date.now()}`);
  process.on("exit", () => note(Math.round(performance.now())));
}
