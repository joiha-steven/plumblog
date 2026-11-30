// A rate-limited write waits for Retry-After (at most 60 s) and is sent once more (web/admin/src/api/client.ts
// `retrying`, the wait in retry.ts). GET is never retried, a daily-cap refusal never is, and the error carries the cap's numbers.
// `pause.sleep` is replaced, so nothing here waits.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url);
// The retry wait is its own lazily loaded module; one bundle holds both so the test can replace its `pause`.
const out = await build({
  stdin: { contents: 'export * from "./client"; export { pause } from "./retry";', resolveDir: new URL("web/admin/src/api/", root).pathname, loader: "ts" },
  bundle: true, write: false, format: "esm", logLevel: "silent",
});
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const reply = (status, body, headers = {}) => new Response(body === undefined ? "" : JSON.stringify(body), { status, headers });
const limited = (secs = "60") => reply(429, { error: "api.rate_limited" }, { "retry-after": secs });

/** Answers each fetch from `answers` in order and records the calls and the waits. */
function setup(answers) {
  const calls = [];
  const waits = [];
  globalThis.fetch = async (path, init) => {
    calls.push({ path, method: init?.method, body: init?.body });
    const next = answers.shift();
    if (!next) throw new Error("unexpected extra request");
    return next();
  };
  m.pause.sleep = async (ms) => (waits.push(ms), true);
  return { calls, waits, api: m.httpApi(1000) };
}
const quiet = (f) => async () => {
  const w = console.warn;
  const e = console.error;
  console.warn = console.error = () => undefined;
  try {
    await f();
  } finally {
    console.warn = w;
    console.error = e;
  }
};

test("a write answered 429 waits for Retry-After and is sent once more", quiet(async () => {
  const { api, calls, waits } = setup([() => limited("7"), () => reply(200, { id: 1 })]);
  const r = await api.call("PATCH", "/api/v1/posts/1", { title: "x" });
  assert.equal(r.ok, true);
  assert.deepEqual(waits, [7000]);
  assert.equal(calls.length, 2);
  assert.equal(calls[1].body, calls[0].body, "the same body goes again");
  assert.equal(calls[1].body, JSON.stringify({ title: "x" }));
}));

test("the wait is capped at 60 s, and 60 s when the header is missing", quiet(async () => {
  let s = setup([() => limited("600"), () => reply(200, {})]);
  await s.api.call("POST", "/api/v1/tags", {});
  assert.deepEqual(s.waits, [60_000]);
  s = setup([() => reply(429, { error: "api.rate_limited" }), () => reply(200, {})]);
  await s.api.call("POST", "/api/v1/tags", {});
  assert.deepEqual(s.waits, [60_000]);
}));

test("rate limited twice: the second answer is the error, after one retry only", quiet(async () => {
  const { api, calls } = setup([() => limited(), () => limited("30")]);
  const r = await api.call("POST", "/api/v1/tags", {});
  assert.equal(r.ok, false);
  assert.equal(r.error.code, "api.rate_limited");
  assert.equal(r.error.status, 429);
  assert.equal(r.error.retry_after, 30);
  assert.equal(calls.length, 2);
}));

test("a GET is never retried", quiet(async () => {
  const { api, calls, waits } = setup([() => limited()]);
  const r = await api.call("GET", "/api/v1/settings");
  assert.equal(r.error.code, "api.rate_limited");
  assert.equal(calls.length, 1);
  assert.deepEqual(waits, []);
}));

test("the daily cap is never retried, and its numbers reach the error", quiet(async () => {
  const body = { error: "media.daily_quota", limit_bytes: 2147483648, left_bytes: 100, resets_at: 1764547200000 };
  const { api, calls } = setup([() => reply(429, body)]);
  const r = await api.call("POST", "/api/v1/media/1/variants", {});
  assert.equal(calls.length, 1);
  assert.deepEqual(r.error, { code: "media.daily_quota", status: 429, limit_bytes: 2147483648, left_bytes: 100, resets_at: 1764547200000 });
}));

test("other errors are not retried", quiet(async () => {
  const { api, calls } = setup([() => reply(500, { error: "internal" })]);
  assert.equal((await api.call("POST", "/api/v1/tags", {})).error.code, "internal");
  assert.equal(calls.length, 1);
}));

test("a size sent to a rate-limited API is sent again whole", quiet(async () => {
  const { api, calls } = setup([() => limited("1"), () => reply(201, { id: 5, src: "/media/5/a.avif" })]);
  const v = { mime: "image/avif", width: 480, height: 320, bytes: new Uint8Array([1, 2, 3]), sha256: "0".repeat(64) };
  const r = await api.addVariant(5, v);
  assert.equal(r.ok, true);
  assert.equal(calls.length, 2);
  for (const c of calls) assert.equal(c.body.size, 3);
  assert.notEqual(calls[0].body, calls[1].body, "a new Blob each time");
}));
