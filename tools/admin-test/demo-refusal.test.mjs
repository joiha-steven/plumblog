// On the demo site every write answers 403 `demo.read_only`; the client says so through `session.demo`
// (one hook, whichever screen sent the write), and never retries or signs the visitor out.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url);
const out = await build({
  entryPoints: [new URL("web/admin/src/api/client.ts", root).pathname],
  bundle: true, write: false, format: "esm", logLevel: "silent",
});
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const refused = () => new Response(JSON.stringify({ error: "demo.read_only" }), { status: 403 });
const quiet = async (f) => {
  const w = console.warn;
  console.warn = () => undefined;
  try {
    await f();
  } finally {
    console.warn = w;
  }
};

test("a refused write is returned with its code, tells the hook once per request, and is not retried", async () => {
  let told = 0;
  let expired = 0;
  m.session.demo = () => told++;
  m.session.expired = () => expired++;
  let calls = 0;
  globalThis.fetch = async () => (calls++, refused());
  await quiet(async () => {
    const api = m.httpApi(1000);
    const r = await api.call("PATCH", "/api/v1/posts/1", { title: "x" });
    assert.equal(r.ok, false);
    assert.equal(r.error.code, "demo.read_only");
    assert.equal(r.error.status, 403);
    const p = await api.updatePost(1, { title: "y" });
    assert.equal(p.error.code, "demo.read_only");
  });
  assert.equal(calls, 2, "one request per call");
  assert.equal(told, 2, "the hook runs per refused call; its toast throttles itself");
  assert.equal(expired, 0, "a refusal is not a sign-out");
});

test("a read never calls the hook", async () => {
  let told = 0;
  m.session.demo = () => told++;
  globalThis.fetch = async () => new Response(JSON.stringify({ posts: [], next_cursor: null }), { status: 200 });
  await m.httpApi(1000).posts({});
  assert.equal(told, 0);
});
