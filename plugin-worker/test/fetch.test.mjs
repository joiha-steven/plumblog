import { test } from "node:test";
import assert from "node:assert/strict";
import { createRuntime } from "../runtime.mjs";
import { fakeD1 } from "./fake-d1.mjs";

const ev = { v: 1, id: "e1", plugin: "a", at: 0, site: { url: "https://b.example", lang: "en" }, kind: "daily" };
const api = { call: async () => ({ result: "done" }) };

/** Runs `body(ctx)` as plugin `a` over a stand-in fetch; returns what it saw and the report. */
async function withFetch(answer, body, hosts = ["api.example.com", "cdn.example.com"]) {
  const seen = [];
  const fetch = async (input, init) => {
    seen.push({ url: String(input instanceof Request ? input.url : input), init });
    return answer(String(input instanceof Request ? input.url : input), init);
  };
  const r = createRuntime([{ name: "a", version: "1.0.0", hosts, handle: async (_e, ctx) => body(ctx) }], { fetch });
  const report = await r.dispatch(fakeD1(), ev, api);
  return { seen, report };
}

const redirect = (status, location, onCancel) =>
  new Response(new ReadableStream({ cancel: onCancel }), { status, headers: { location } });

test("a followed redirect keeps the plugin's headers on one origin and drops credentials off it", async () => {
  const hops = {
    "https://api.example.com/a": "https://api.example.com/b",
    "https://api.example.com/b": "https://cdn.example.com/c",
  };
  const { seen } = await withFetch(
    (url) => (hops[url] ? redirect(302, hops[url]) : new Response("end")),
    (ctx) => ctx.fetch("https://api.example.com/a", { headers: { authorization: "Bearer t", cookie: "k=v", "x-app": "1" } }),
  );
  const h = seen.map((s) => new Headers(s.init.headers));
  assert.deepEqual(h.map((x) => [x.get("authorization"), x.get("cookie"), x.get("x-app")]), [
    ["Bearer t", "k=v", "1"],
    ["Bearer t", "k=v", "1"],
    [null, null, "1"],
  ]);
});

test("redirect: manual gives the plugin the 3xx itself; redirect: error throws on one", async () => {
  const got = [];
  const { seen, report } = await withFetch(
    () => redirect(301, "https://api.example.com/b"),
    async (ctx) => {
      got.push((await ctx.fetch("https://api.example.com/a", { redirect: "manual" })).status);
      await ctx.fetch("https://api.example.com/a", { redirect: "error" }).catch((e) => got.push(e.name));
    },
  );
  assert.deepEqual(got, [301, "TypeError"]);
  assert.deepEqual(seen.map((s) => [s.url, s.init.redirect]), [
    ["https://api.example.com/a", "manual"],
    ["https://api.example.com/a", "manual"],
  ]);
  assert.equal(report.fetches, 2);
});

test("each redirect's body is cancelled before the next hop", async () => {
  const cancelled = [];
  const hops = { "https://api.example.com/a": "/b", "https://api.example.com/b": "/c" };
  await withFetch(
    (url) => {
      if (!hops[url]) return new Response("end");
      // The next hop must not start while this one's body is still open.
      assert.equal(cancelled.length, Object.keys(hops).indexOf(url));
      return redirect(302, hops[url], () => cancelled.push(url));
    },
    (ctx) => ctx.fetch("https://api.example.com/a"),
  );
  assert.deepEqual(cancelled, ["https://api.example.com/a", "https://api.example.com/b"]);
});
