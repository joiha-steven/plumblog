// A rate-limited write waits for Retry-After (at most 60 s) and is sent once more (web/admin/src/api/client.ts
// `retrying`, the wait in retry.ts). GET is never retried, a daily-cap refusal never is, and the error carries the cap's numbers.
// `pause.sleep` is replaced, so nothing here waits.
import assert from "node:assert/strict";
import { test } from "node:test";
import { mkdtempSync, readFileSync, readdirSync, renameSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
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
  assert.equal(r.error.retry_after, "30");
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

/** client.ts built as the admin builds it (code splitting): the retry wait is its own chunk, loaded by import("./retry"). */
async function splitClient() {
  const d = mkdtempSync(join(tmpdir(), "retry-split-"));
  await build({ entryPoints: [new URL("web/admin/src/api/client.ts", root).pathname], bundle: true, splitting: true, outdir: d, chunkNames: "[name]-[hash]", format: "esm", logLevel: "silent" });
  const chunk = readdirSync(d).find((f) => f !== "client.js" && readFileSync(join(d, f), "utf8").includes("one retry in"));
  assert.ok(chunk, "the retry wait is a chunk of its own");
  assert.ok(!readFileSync(join(d, "client.js"), "utf8").includes("one retry in"), "and not in the client every page loads");
  return { mod: await import(join(d, "client.js")), gone: () => renameSync(join(d, chunk), join(d, `${chunk}.gone`)) };
}

test("split build: the first 429 loads the retry chunk, which waits and sends once more", quiet(async () => {
  const { mod } = await splitClient();
  const sent = [];
  globalThis.fetch = async (path, init) => (sent.push(init?.method), sent.length === 1 ? limited("0") : reply(200, { ok: 1 }));
  const r = await mod.httpApi(1000).call("PUT", "/api/v1/settings/site_title", { value: "x" });
  assert.deepEqual([r.ok, sent], [true, ["PUT", "PUT"]]);
}));

test("split build: a retry chunk that is gone logs it and returns the first 429, sending nothing more", async () => {
  const { mod, gone } = await splitClient();
  gone();
  const sent = [];
  globalThis.fetch = async (path, init) => (sent.push(init?.method), limited("0"));
  const logged = [];
  const [w, e] = [console.warn, console.error];
  console.warn = () => undefined;
  console.error = (...a) => logged.push(a.join(" "));
  try {
    const r = await mod.httpApi(1000).call("PUT", "/api/v1/settings/site_title", { value: "x" });
    assert.deepEqual([r.ok, r.error.code, r.error.status], [false, "api.rate_limited", 429]);
  } finally {
    console.warn = w;
    console.error = e;
  }
  assert.deepEqual(sent, ["PUT"], "no second request");
  assert.ok(logged.some((l) => /loading the retry code failed/.test(l)), "logged for the next agent");
});

/** client.ts split as the admin builds it; `gone`/`back` hide and restore the picture-calls chunk. */
async function splitMedia() {
  const d = mkdtempSync(join(tmpdir(), "media-split-"));
  await build({ entryPoints: [new URL("web/admin/src/api/client.ts", root).pathname], bundle: true, splitting: true, outdir: d, chunkNames: "[name]-[hash]", format: "esm", logLevel: "silent" });
  // The chunk itself, not a shared one it imports (the admin's real build loads those with the shell).
  const chunk = readdirSync(d).find((f) => f.startsWith("media-client-") && readFileSync(join(d, f), "utf8").includes("/api/v1/media/"));
  assert.ok(chunk, "upload, sizes and originals are a chunk of their own");
  assert.ok(!readFileSync(join(d, "client.js"), "utf8").includes("/original"), "and not in the client every page loads");
  return {
    mod: await import(join(d, "client.js")),
    gone: () => renameSync(join(d, chunk), join(d, `${chunk}.gone`)),
    back: () => renameSync(join(d, `${chunk}.gone`), join(d, chunk)),
  };
}

/** Runs `f` with navigator.onLine set to `online`, console.error collected; restores both. */
async function asIf(online, f) {
  const nav = Object.getOwnPropertyDescriptor(globalThis, "navigator");
  Object.defineProperty(globalThis, "navigator", { value: { onLine: online }, configurable: true, writable: true });
  const logged = [];
  const e = console.error;
  console.error = (...a) => logged.push(a.join(" "));
  try {
    return { r: await f(), logged };
  } finally {
    console.error = e;
    if (nav) Object.defineProperty(globalThis, "navigator", nav);
    else delete globalThis.navigator;
  }
}

test("split build: online, a picture chunk that is gone means a deploy renamed it: outdated (reload), nothing sent, logged", async () => {
  const { mod, gone } = await splitMedia();
  gone();
  const sent = [];
  globalThis.fetch = async (path) => (sent.push(path), reply(200, {}));
  const { r, logged } = await asIf(true, () => mod.httpApi(1000).original(7));
  assert.deepEqual([r.ok, r.error.code, r.error.status], [false, "outdated", 0]);
  assert.deepEqual(sent, [], "nothing was sent");
  assert.ok(logged.some((l) => /loading the media client failed/.test(l)), "logged for the next agent");
});

test("split build: offline it answers network, and a retry once back online loads the chunk (a failed import is not cached)", async () => {
  const { mod, gone, back } = await splitMedia();
  gone();
  const api = mod.httpApi(1000);
  const { r } = await asIf(false, () => api.upload(new Blob([new Uint8Array([1])], { type: "image/png" }), () => undefined));
  assert.deepEqual([r.ok, r.error.code], [false, "network"]);
  back();
  globalThis.fetch = async () => reply(200, {});
  const again = await asIf(true, () => api.original(7));
  assert.equal(again.r.ok, true, "the retry recovers without a reload");
});

test("split build: a call cancelled while its chunk failed to load answers cancelled, not an error", async () => {
  const { mod, gone } = await splitMedia();
  gone();
  const ctl = new AbortController();
  ctl.abort();
  const api = mod.httpApi(1000);
  for (const call of [() => api.original(7, ctl.signal), () => api.addVariant(7, { mime: "image/avif", width: 1, height: 1, bytes: new Uint8Array([1]), sha256: "0".repeat(64) }, ctl.signal)]) {
    const { r } = await asIf(true, call);
    assert.deepEqual([r.ok, r.error.code], [false, "cancelled"]);
  }
});

test("Retry-After: one reading for the retry wait and the settings message (at most 60, 60 when absent or unreadable)", () => {
  const cases = [["30", 30], ["0", 0], ["1.5", 1.5], ["60", 60], ["120", 60], ["-1", 60], ["soon", 60], ["", 60], [undefined, 60]];
  for (const [raw, secs] of cases) assert.equal(m.waitSecs(raw), secs, String(raw));
});
