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
  const res = await fetch(`${worker.url}${path}`, { signal: AbortSignal.timeout(15000) }).catch((e) => ({ status: String(e.name), arrayBuffer: () => null }));
  await res.arrayBuffer();
  return res.status;
};

// The burst is the isolate's first work (the harness waits on /healthz, which loads no wasm), so
// it also covers the entry's one shared `import("./index.js")`.
test("a burst on a cold isolate is answered while one request is still loading the languages", async () => {
  worker.exec("CREATE TABLE test_pause (point TEXT PRIMARY KEY, holder TEXT, released INTEGER NOT NULL DEFAULT 0); INSERT INTO test_pause (point) VALUES ('locales:before_fetch');");
  const answered = [];
  const all = Array.from({ length: 21 }, (_, i) => page(i % 2 ? `/search?q=a${i}` : "/").then((status) => (answered.push(status), status)));
  // One of them holds mid-load; the other 20 must not wait for it.
  for (let i = 0; i < 200 && answered.length < 20; i++) await new Promise((ok) => setTimeout(ok, 25));
  assert.deepEqual(answered, Array(20).fill(200));
  assert.notEqual(worker.query("SELECT holder FROM test_pause")[0].holder, null, "one request holds mid-load");
  worker.exec("UPDATE test_pause SET released = 1");
  assert.deepEqual(await Promise.all(all), Array(21).fill(200));
});
