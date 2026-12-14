// Requests that arrive while a fresh isolate is still loading the reader languages (a burst
// right after a deploy) are answered without waiting for the request that got there first:
// Cloudflare cancels a request that waits on another one's work as hung, and answers 500.
import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { startWorker } from "./harness.mjs";

let worker;
before(async () => {
  // PLUMBLOG_TEST_PAUSES: a request holds at the step named in the table test_pause.
  worker = await startWorker({ vars: { PLUMBLOG_TEST_PAUSES: "1" } });
});
after(async () => {
  await worker?.stop();
});

const page = async (path) => {
  const res = await fetch(`${worker.url}${path}`, { signal: AbortSignal.timeout(5000) }).catch((e) => ({ status: String(e.name), arrayBuffer: () => null }));
  await res.arrayBuffer();
  return res.status;
};

test("requests are answered while the first one is still loading the languages", async () => {
  worker.exec("CREATE TABLE test_pause (point TEXT PRIMARY KEY, holder TEXT, released INTEGER NOT NULL DEFAULT 0); INSERT INTO test_pause (point) VALUES ('locales:before_fetch');");
  const first = page("/");
  const claimed = () => worker.query("SELECT holder FROM test_pause")[0].holder !== null;
  for (let i = 0; i < 200 && !claimed(); i++) await new Promise((ok) => setTimeout(ok, 25));
  assert.ok(claimed(), "the first request holds mid-load");
  const others = await Promise.all(Array.from({ length: 20 }, (_, i) => page(i % 2 ? `/search?q=a${i}` : "/")));
  assert.deepEqual(others, others.map(() => 200));
  worker.exec("UPDATE test_pause SET released = 1");
  assert.equal(await first, 200);
});
