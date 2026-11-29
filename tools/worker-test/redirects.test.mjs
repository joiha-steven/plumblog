// Stored redirects answer reader 404s through the real Worker and local D1: a renamed post keeps
// its old URL (root and another language), owner-made redirects work, chains answer in one hop,
// loops never form, unknown paths stay 404, and nothing stale survives a rename in the cache.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { startWorker } from "./harness.mjs";

const T = Date.now();
const DAY = 86_400_000;
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const hash = createHash("sha256").update(TOKEN).digest("hex");

let worker;
before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T}), ('site_languages', '["en","vi"]', ${T});
      INSERT INTO redirects (from_path, to_path, created_at) VALUES ('/en/legacy', '/en/legacy-new', ${T}),
        ('/loopa', '/loopb', ${T}), ('/en/loopb', '/en/loopa', ${T}),
        ('/ch1', '/ch2', ${T}), ('/ch2', '/ch3', ${T}),
        ('/h1', '/h2', ${T}), ('/h2', '/h3', ${T}), ('/h3', '/h4', ${T}), ('/h4', '/h5', ${T}), ('/h5', '/h6', ${T}),
        ('/g1', '/g2', ${T}), ('/g2', '/g3', ${T}), ('/g3', '/g4', ${T}), ('/g4', '/g5', ${T}), ('/g5', '/g6', ${T}), ('/g6', '/g7', ${T});`,
  });
});
after(async () => {
  await worker?.stop();
});

const get = (path) => fetch(`${worker.url}${path}`, { redirect: "manual" });
async function api(method, path, body) {
  const res = await fetch(`${worker.url}/api/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${TOKEN}`, origin: worker.url, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const raw = await res.text();
  return { status: res.status, raw, json: raw ? JSON.parse(raw) : null };
}
const create = async (post) => {
  const r = await api("POST", "/posts", { markdown: "Some words here.", status: "published", published_at: T - DAY, ...post });
  assert.equal(r.status, 201, r.raw);
  return r.json;
};
const rename = async (post, slug) => {
  const r = await api("PATCH", `/posts/${post.id}`, { expected_version: post.version, slug });
  assert.equal(r.status, 200, r.raw);
  return r.json;
};
const redirect = async (from, to) => {
  const r = await api("PUT", "/redirects", { from, to });
  assert.equal(r.status, 204, r.raw);
};
/** The answer's status and the path it points at (origin dropped). */
const answer = async (path) => {
  const res = await get(path);
  const loc = res.headers.get("location");
  await res.arrayBuffer();
  return { status: res.status, to: loc && new URL(loc).pathname, res };
};

test("a renamed post keeps its old URL, at the root and in another language", async () => {
  const en = await create({ lang: "en", slug: "plum-old", title: "Plum" });
  const vi = await create({ lang: "vi", slug: "man-cu", title: "Man" });
  assert.equal((await answer("/plum-old")).status, 200);
  await rename(en, "plum-new");
  await rename(vi, "man-moi");
  assert.deepEqual(await answer("/plum-old").then(({ status, to }) => ({ status, to })), { status: 301, to: "/plum-new" });
  assert.deepEqual(await answer("/en/plum-old").then(({ status, to }) => ({ status, to })), { status: 301, to: "/plum-old" });
  assert.deepEqual(await answer("/vi/man-cu").then(({ status, to }) => ({ status, to })), { status: 301, to: "/vi/man-moi" });
  assert.equal((await answer("/plum-new")).status, 200);
  assert.equal((await answer("/vi/man-moi")).status, 200);
});

test("a cached page for the old URL cannot outlive the rename", async () => {
  const p = await create({ lang: "en", slug: "cache-old", title: "Cached" });
  const first = await get("/cache-old");
  assert.equal(first.status, 200);
  await first.arrayBuffer();
  const v1 = first.headers.get("etag");
  await rename(p, "cache-new");
  const after = await answer("/cache-old");
  assert.equal(after.status, 301, "the new content version is part of every cache key");
  assert.equal(after.to, "/cache-new");
  const page = await get("/cache-new");
  assert.notEqual(page.headers.get("etag"), v1, "the ETag moved with the version");
  await page.arrayBuffer();
});

test("owner-made redirects work for any site path, in any language", async () => {
  await create({ lang: "en", slug: "target", title: "Target" });
  await create({ lang: "vi", slug: "dich", title: "Dich" });
  await redirect("/2019/05/imported-post", "/target");
  await redirect("/vi/2019/cu", "/vi/dich");
  await redirect("/old-root", "/vi/dich");
  const a = await answer("/2019/05/imported-post");
  assert.deepEqual([a.status, a.to], [301, "/target"]);
  const b = await answer("/vi/2019/cu");
  assert.deepEqual([b.status, b.to], [301, "/vi/dich"]);
  const c = await answer("/old-root");
  assert.deepEqual([c.status, c.to], [301, "/vi/dich"]);
  // Not cached: a changed row is seen at once.
  await redirect("/old-root", "/target");
  assert.equal((await answer("/old-root")).to, "/target");
  const del = await api("DELETE", "/redirects?from=%2Fold-root");
  assert.equal(del.status, 204, del.raw);
  assert.equal((await answer("/old-root")).status, 404);
});

test("a chain a -> b -> c answers straight to c", async () => {
  const p = await create({ lang: "en", slug: "chain-a", title: "Chain" });
  const b = await rename(p, "chain-b");
  await rename(b, "chain-c");
  assert.equal((await answer("/chain-a")).to, "/chain-c");
  assert.equal((await answer("/chain-b")).to, "/chain-c");
});

test("a loop a -> b -> a never forms", async () => {
  await redirect("/loop-a", "/loop-b");
  await redirect("/loop-b", "/loop-a");
  const a = await answer("/loop-a");
  const b = await answer("/loop-b");
  assert.deepEqual([a.status, b.status, b.to], [404, 301, "/loop-a"], "only the later row is kept");
  // `/self` and `/en/self` are one URL: a row between them is refused.
  const r = await api("PUT", "/redirects", { from: "/en/self", to: "/self" });
  assert.equal(r.status, 400, r.raw);
});

test("an owner row, a rename and a trash never leave two URLs pointing at each other", async () => {
  const b = await create({ lang: "en", slug: "tb", title: "TB" });
  await redirect("/ta", "/tb");
  assert.equal((await answer("/ta")).to, "/tb");
  await rename(b, "ta");
  assert.equal((await answer("/ta")).status, 200, "the live path takes over the owner row");
  assert.equal((await answer("/tb")).to, "/ta");
  const t = await api("POST", `/posts/${b.id}/trash`);
  assert.ok(t.status < 300, t.raw);
  assert.equal((await answer("/ta")).status, 404);
  assert.deepEqual([(await answer("/tb")).status, (await answer("/tb")).to], [301, "/ta"]);
});

test("rows written in the old spelling still work, and paths are stored as requests arrive", async () => {
  const legacy = await answer("/legacy");
  assert.deepEqual([legacy.status, legacy.to], [301, "/legacy-new"]);
  await redirect("/2019/05/slash/", "/target");
  await redirect("/b\u00e0i", "/target");
  assert.equal((await answer("/2019/05/slash")).to, "/target");
  assert.equal((await answer("/b%C3%A0i")).to, "/target");
  const rows = (await api("GET", "/redirects")).json.redirects.map((x) => x.from);
  assert.ok(rows.includes("/2019/05/slash") && rows.includes("/b%C3%A0i"), rows.join());
});

test("a query or fragment in the old address is a clear 400", async () => {
  for (const from of ["/old?p=1", "/old#top"]) {
    const r = await api("PUT", "/redirects", { from, to: "/target" });
    assert.equal(r.status, 400, r.raw);
    assert.deepEqual(r.json, { error: "redirect.from_invalid", field: "from" });
  }
});

test("unknown paths are still the theme's 404, uncached", async () => {
  for (const path of ["/no-such-post", "/vi/no-such-post", "/a/b/c"]) {
    const res = await get(path);
    assert.equal(res.status, 404, path);
    assert.equal(res.headers.get("cache-control"), "no-store", path);
    assert.match(await res.text(), /<html/, path);
  }
});

test("targets that leave the site are refused", async () => {
  for (const to of ["//evil.test/x", "https://evil.test/x", "javascript:alert(1)", "/a b"]) {
    const r = await api("PUT", "/redirects", { from: "/open", to });
    assert.equal(r.status, 400, `${to}: ${r.raw}`);
  }
  assert.equal((await answer("/open")).status, 404);
});

test("rows from before collapsing on write are followed up to 5 hops, never around a cycle", async () => {
  // Old owner row /loopa -> /loopb plus automatic /en/loopb -> /en/loopa: a cycle, 404.
  assert.equal((await answer("/loopa")).status, 404);
  assert.equal((await answer("/loopb")).status, 404);
  // A 2-step owner chain answers the last target.
  assert.deepEqual([(await answer("/ch1")).status, (await answer("/ch1")).to], [301, "/ch3"]);
  assert.equal((await answer("/ch2")).to, "/ch3");
  // 5 hops are followed, 6 are refused (and the second row of that chain, 5 hops, is fine).
  assert.deepEqual([(await answer("/h1")).status, (await answer("/h1")).to], [301, "/h6"]);
  assert.equal((await answer("/g1")).status, 404);
  assert.equal((await answer("/g2")).to, "/g7");
});

test("targets keep their trailing slash and query", async () => {
  await redirect("/to-vi/", "/vi/");
  await redirect("/to-search", "/search?q=a/");
  assert.equal((await answer("/to-vi")).to, "/vi/");
  const res = await get("/to-search");
  assert.equal(new URL(res.headers.get("location")).pathname + new URL(res.headers.get("location")).search, "/search?q=a/");
});
