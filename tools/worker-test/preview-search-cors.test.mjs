// The admin preview frame has an opaque origin, so its live search sends `Origin: null` and the
// browser hides a search answer without a CORS header (issue #635). Only that request gets
// `Access-Control-Allow-Origin: *`; reader answers and the stored copies stay as they were.
import assert from "node:assert/strict";
import { after, before, test } from "node:test";

import { cacheFile, d1Exec, seedSample, startWorker } from "./harness.mjs";
import { DatabaseSync } from "node:sqlite";

// Each request from its own IPv6 /64: more searches a minute than the per-address limit allows.
let client = 0;
const get = async (w, path, headers = {}) => {
  const res = await fetch(`${w.url}${path}`, { headers: { "cf-connecting-ip": `2001:db8:5f:${(++client).toString(16)}::1`, ...headers } });
  return { res, body: await res.text() };
};
const ACAO = "access-control-allow-origin";
const hits = (html) => {
  const list = html.split('<ol class="posts">')[1]?.split("</ol>")[0] ?? "";
  return [...list.matchAll(/href="([^"]+)"/g)].map((m) => m[1]).filter((h) => !h.startsWith("/tag/"));
};

let w;
before(async () => {
  w = await startWorker();
  await seedSample(w);
});
after(async () => {
  await w?.stop();
});

test("a null-origin search is readable, on the miss and on the cache hit", async () => {
  const miss = await get(w, "/search?q=duong", { origin: "null" });
  assert.equal(miss.res.headers.get(ACAO), "*");
  for (let i = 0; i < 30; i++) {
    const h = await get(w, "/search?q=duong", { origin: "null" });
    if (h.res.headers.get("x-plumblog-cache") === "hit") {
      assert.equal(h.res.headers.get(ACAO), "*");
      assert.equal(h.body, miss.body);
      return;
    }
    await new Promise((r) => setTimeout(r, 100));
  }
  assert.fail("never a cache hit");
});

test("a reader's search answer is unchanged: no CORS header, same body", async () => {
  const preview = await get(w, "/search?q=duong", { origin: "null" });
  for (const headers of [{}, { origin: "https://example.com" }]) {
    const r = await get(w, "/search?q=duong", headers);
    assert.equal(r.res.headers.get(ACAO), null, JSON.stringify(headers));
    assert.equal(r.body, preview.body);
    assert.equal(r.res.headers.get("cache-control"), preview.res.headers.get("cache-control"));
  }
  const lang = await get(w, "/vi/search?q=duong", { origin: "null" });
  assert.equal(lang.res.headers.get(ACAO), "*");
});

test("the stored copy carries no CORS header", async () => {
  await get(w, "/search?q=duong", { origin: "null" });
  await new Promise((r) => setTimeout(r, 500));
  const db = new DatabaseSync(cacheFile(w.state));
  try {
    const rows = db.prepare("SELECT key, metadata FROM _mf_entries WHERE key LIKE ?").all("%search?q=duong%");
    assert.ok(rows.length > 0, "a stored copy exists");
    for (const r of rows) {
      assert.ok(!/access-control-allow-origin/i.test(String(r.metadata)), r.key);
    }
  } finally {
    db.close();
  }
});

test("only GET and HEAD of the search pages get it", async () => {
  const send = (path, method = "GET") =>
    fetch(`${w.url}${path}`, { method, headers: { origin: "null", "cf-connecting-ip": `2001:db8:5f:${(++client).toString(16)}::1` }, redirect: "manual" });
  assert.equal((await send("/search?q=duong", "HEAD")).headers.get(ACAO), "*");
  for (const [path, method] of [["/search?q=duong", "POST"], ["/admin/search?q=duong"], ["/tag/search"], ["/api/v1/search?q=duong"]]) {
    const r = await send(path, method);
    assert.equal(r.headers.get(ACAO), null, `${method ?? "GET"} ${path} (${r.status})`);
  }
});

test("a draft is never a search result", async () => {
  d1Exec(w.state, "UPDATE posts SET status = 'draft', published_at = NULL WHERE slug = 'notes-from-da-lat'");
  const r = await get(w, "/search?q=Da%20Lat", { origin: "null" });
  assert.equal(r.res.headers.get(ACAO), "*");
  assert.ok(!hits(r.body).includes("/notes-from-da-lat"));
});
