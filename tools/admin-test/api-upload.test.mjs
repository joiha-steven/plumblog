// A raw-body upload (`putBlob`, a theme zip) gets time for its bytes: the request bound (REQUEST_MS) covers sending the
// body, so a fixed 20 s aborted a 15 MB zip on a 5 Mbit/s uplink and said "no network" while online (#546 review).
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url);
const out = await build({ entryPoints: [new URL("web/admin/src/api/client.ts", root).pathname], bundle: true, write: false, format: "esm", logLevel: "silent" });
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

/** A fetch that answers after `after` ms, or fails as a real fetch does when its signal aborts first. */
function slowFetch(after, answer = () => new Response(JSON.stringify({ id: "a/b", version: "1.0.0" }), { status: 200 })) {
  globalThis.fetch = (_path, init) =>
    new Promise((ok, no) => {
      const timer = setTimeout(() => ok(answer()), after);
      init.signal.addEventListener("abort", () => (clearTimeout(timer), no(new DOMException("aborted", "AbortError"))));
    });
}
const quiet = (f) => async () => {
  const e = console.error;
  console.error = () => undefined;
  try {
    await f();
  } finally {
    console.error = e;
  }
};
const zip = (bytes) => new Blob([new Uint8Array(bytes)], { type: "application/zip" });

test("a large upload slower than the request bound still lands", quiet(async () => {
  // Bound 50 ms, the answer at 150 ms: 1 MB earns its own time to be sent.
  slowFetch(150);
  const r = await m.httpApi(50).putBlob("/api/v1/packages/zip", zip(1024 * 1024), "POST");
  assert.deepEqual(r, { ok: true, value: { id: "a/b", version: "1.0.0" } });
}));

test("a small body keeps the plain bound: no answer is still no network", quiet(async () => {
  slowFetch(400);
  const r = await m.httpApi(50).putBlob("/api/v1/site/icon/192", zip(100));
  assert.equal(r.ok, false);
  assert.equal(r.error.code, "network");
}));

test("a real failure is still told as such: a dropped connection is network, a refusal keeps its code", quiet(async () => {
  globalThis.fetch = async () => {
    throw new TypeError("Failed to fetch");
  };
  let r = await m.httpApi(50).putBlob("/api/v1/packages/zip", zip(1024 * 1024), "POST");
  assert.equal(r.error.code, "network");
  slowFetch(10, () => new Response(JSON.stringify({ error: "package.key_changed" }), { status: 409 }));
  r = await m.httpApi(50).putBlob("/api/v1/packages/zip", zip(1024 * 1024), "POST");
  assert.equal(r.error.code, "package.key_changed");
}));
