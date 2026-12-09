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
const MAI_SECRET = randomBytes(32).toString("base64url");
const MAI = { cookie: `__Host-plumblog_session=${MAI_SECRET}` };

let worker;
before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);
      INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (2, 'mai', 'mai', 'Mai', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${createHash("sha256").update(MAI_SECRET).digest("hex")}', 2, ${T}, ${T + 29 * DAY});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T}), ('site_languages', '["en","vi"]', ${T});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '"by_lang"', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;
      INSERT INTO redirects (from_path, to_path, created_at) VALUES ('/en/legacy', '/en/legacy-new', ${T}),
        ('/loopa', '/loopb', ${T}), ('/en/loopb', '/en/loopa', ${T}),
        ('/ch1', '/ch2', ${T}), ('/ch2', '/ch3', ${T}),
        ('/h1', '/h2', ${T}), ('/h2', '/h3', ${T}), ('/h3', '/h4', ${T}), ('/h4', '/h5', ${T}), ('/h5', '/h6', ${T}),
        ('/g1', '/g2', ${T}), ('/g2', '/g3', ${T}), ('/g3', '/g4', ${T}), ('/g4', '/g5', ${T}), ('/g5', '/g6', ${T}), ('/g6', '/g7', ${T}),
        ('/stale/', '/target', ${T}), ('/stale-edit/', '/target', ${T}), ('/keep', '/target', ${T}), ('/keep/', '/target', ${T}),
        ('/gone', '/target', ${T}), ('/en/gone', '/target', ${T}), ('/moved', '/target', ${T});`,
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
  assert.deepEqual(await answer("/en/plum-old").then(({ status, to }) => ({ status, to })), { status: 301, to: "/plum-new" });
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

// Before every trailing slash was dropped on write, `/stale//` was stored as `/stale/`: no request
// reaches that row (`/stale/` is a 301 to `/stale` first), and a delete of it as listed removed nothing.
test("a row stored with a trailing slash by an older build can be deleted and edited as listed", async () => {
  const listed = async () => (await api("GET", "/redirects?limit=100")).json.redirects.map((r) => r.from);
  assert.ok((await listed()).includes("/stale/"), "the old row is listed");
  const del = await api("DELETE", "/redirects?from=%2Fstale%2F");
  assert.equal(del.status, 204, del.raw);
  assert.ok(!(await listed()).includes("/stale/"), "deleted as listed");
  // A live /keep beside a stale /keep/: deleting the stale row leaves the live one.
  assert.equal((await api("DELETE", "/redirects?from=%2Fkeep%2F")).status, 204);
  const kept = await listed();
  assert.ok(kept.includes("/keep") && !kept.includes("/keep/"), JSON.stringify(kept));
  assert.equal((await answer("/keep")).to, "/target", "the live redirect still answers");
  const edit = await api("PUT", "/redirects", { from: "/stale-edit", to: "/target", replaces: "/stale-edit/" });
  assert.ok(edit.status < 300, edit.raw);
  const after = await listed();
  assert.ok(!after.includes("/stale-edit/") && after.includes("/stale-edit"), JSON.stringify(after));
});

test("without a stale row, a trailing slash typed in a delete or an edit means the live row", async () => {
  const listed = async () => (await api("GET", "/redirects?limit=100")).json.redirects.map((r) => r.from);
  assert.equal((await api("DELETE", "/redirects?from=%2Fgone%2F")).status, 204);
  const rows = await listed();
  assert.ok(!rows.includes("/gone") && !rows.includes("/en/gone"), JSON.stringify(rows));
  const edit = await api("PUT", "/redirects", { from: "/moved-on", to: "/target", replaces: "/moved/" });
  assert.ok(edit.status < 300, edit.raw);
  const after = await listed();
  assert.ok(!after.includes("/moved") && after.includes("/moved-on"), JSON.stringify(after));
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
  // The owner is told, and the first row stays (the store used to drop it silently).
  const loop = await api("PUT", "/redirects", { from: "/loop-b", to: "/loop-a" });
  assert.equal(loop.status, 400, loop.raw);
  assert.deepEqual(loop.json, { error: "redirect.loop", field: "to" });
  const a = await answer("/loop-a");
  const b = await answer("/loop-b");
  assert.deepEqual([a.status, a.to, b.status], [301, "/loop-b", 404], "the first row is kept");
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
  const rows = (await api("GET", "/redirects?limit=100")).json.redirects.map((x) => x.from);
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

test("a renamed author's old author URLs answer 301 to the last page, in every language", async () => {
  const as = async (method, path, body) => {
    const res = await fetch(`${worker.url}${path}`, {
      method,
      headers: { origin: "https://blog.test", "content-type": "application/json", ...MAI },
      body: JSON.stringify(body),
    });
    return { status: res.status, raw: await res.text() };
  };
  for (const [lang, slug] of [["en", "mai-en"], ["vi", "mai-vi"]]) {
    const r = await as("POST", "/api/v1/posts", { lang, slug, title: slug, markdown: "Words.", status: "published", published_at: T - DAY });
    assert.equal(r.status, 201, r.raw);
  }
  assert.equal((await as("PATCH", "/api/auth/me", { slug: "mai-b" })).status, 200);
  assert.equal((await as("PATCH", "/api/auth/me", { slug: "mai-c" })).status, 200);
  // a -> b -> c: every old URL goes straight to the last page (the default language at the root).
  for (const old of ["mai", "mai-b"]) {
    const root = await answer(`/author/${old}`);
    assert.deepEqual([root.status, root.to], [301, "/author/mai-c"], old);
    const prefixed = await answer(`/en/author/${old}`);
    assert.deepEqual([prefixed.status, prefixed.to], [301, "/author/mai-c"], `/en/author/${old} is one hop`);
    const vi = await answer(`/vi/author/${old}`);
    assert.deepEqual([vi.status, vi.to], [301, "/vi/author/mai-c"], `/vi/author/${old}`);
  }
  assert.equal((await answer("/author/mai-c")).status, 200);
  assert.equal((await answer("/vi/author/mai-c")).status, 200);
});

test("an author renamed back, and a post and an author sharing a slug under different prefixes", async () => {
  const as = async (method, path, body) => {
    const res = await fetch(`${worker.url}${path}`, {
      method,
      headers: { origin: "https://blog.test", "content-type": "application/json", ...MAI },
      body: JSON.stringify(body),
    });
    const raw = await res.text();
    return { status: res.status, raw, json: raw ? JSON.parse(raw) : null };
  };
  // A post /vi/mai (same slug as the author) renamed: /vi/mai -> /vi/mai-post, nothing else moves.
  const p = await as("POST", "/api/v1/posts", { lang: "vi", slug: "mai", title: "Mai", markdown: "Words.", status: "published", published_at: T - DAY });
  assert.equal(p.status, 201, p.raw);
  const r = await as("PATCH", `/api/v1/posts/${p.json.id}`, { expected_version: p.json.version, slug: "mai-post" });
  assert.equal(r.status, 200, r.raw);
  assert.equal((await answer("/vi/mai")).to, "/vi/mai-post");
  assert.equal((await answer("/vi/author/mai-b")).to, "/vi/author/mai-c", "the author's rows are untouched");
  // The author goes back to the slug it had at first (a -> b -> c -> a): no row from a, no loop.
  assert.equal((await as("PATCH", "/api/auth/me", { slug: "mai" })).status, 200);
  assert.equal((await answer("/author/mai")).status, 200, "the page is served at its slug again");
  for (const old of ["mai-b", "mai-c"]) {
    const root = await answer(`/author/${old}`);
    assert.deepEqual([root.status, root.to], [301, "/author/mai"], old);
    const vi = await answer(`/vi/author/${old}`);
    assert.deepEqual([vi.status, vi.to], [301, "/vi/author/mai"], old);
  }
  assert.equal((await answer("/vi/mai")).to, "/vi/mai-post", "the post's row is still its own");
});

test("stored redirects are kept an hour by browsers and never by the edge", async () => {
  await create({ lang: "en", slug: "hdr-old", title: "Hdr" }).then((p) => rename(p, "hdr-new"));
  const first = await get("/hdr-old");
  assert.equal(first.status, 301);
  assert.equal(first.headers.get("cache-control"), "public, max-age=3600");
  await first.arrayBuffer();
  await new Promise((r) => setTimeout(r, 300));
  const again = await get("/hdr-old");
  assert.notEqual(again.headers.get("x-plumblog-cache"), "hit", "a stored row is read each time");
  assert.equal(again.headers.get("x-plumblog-entry"), null, "wasm answered");
  await again.arrayBuffer();
});

test("the default language's prefixed URL is cached at the edge under the content version", async () => {
  await create({ lang: "en", slug: "edge-live", title: "Edge" });
  const miss = await get("/en/edge-live");
  assert.equal(miss.status, 301);
  assert.equal(new URL(miss.headers.get("location")).pathname, "/edge-live");
  assert.equal(miss.headers.get("x-plumblog-cache"), "miss");
  await miss.arrayBuffer();
  let hit;
  for (let i = 0; i < 20 && !hit; i++) {
    const res = await get("/en/edge-live");
    await res.arrayBuffer();
    if (res.headers.get("x-plumblog-cache") === "hit") hit = res;
    else await new Promise((r) => setTimeout(r, 100));
  }
  assert.ok(hit, "never came from the cache");
  assert.equal(hit.status, 301);
  assert.equal(hit.headers.get("x-plumblog-entry"), "js", "answered by the JS entry, no wasm");
  assert.equal(new URL(hit.headers.get("location")).pathname, "/edge-live");
  // Any content change moves the version: the next request runs wasm again.
  await redirect("/edge-bump", "/edge-live");
  const after = await get("/en/edge-live");
  assert.equal(after.headers.get("x-plumblog-cache"), "miss");
  await after.arrayBuffer();
});

test("a redirect from a published page's address is refused, in either spelling", async () => {
  await create({ lang: "en", slug: "live-here", title: "Live" });
  for (const from of ["/live-here", "/en/live-here"]) {
    const r = await api("PUT", "/redirects", { from, to: "/target" });
    assert.equal(r.status, 400, r.raw);
    assert.deepEqual(r.json, { error: "redirect.from_live", field: "from" });
  }
  assert.equal((await answer("/live-here")).status, 200, "the page is still served");
});

test("two author renames fired together leave every old URL serving or redirecting", async () => {
  const as = (method, path, body) =>
    fetch(`${worker.url}${path}`, {
      method,
      headers: { origin: "https://blog.test", "content-type": "application/json", ...MAI },
      body: JSON.stringify(body),
    }).then(async (r) => ({ status: r.status, raw: await r.text() }));
  const before = (await as("GET", "/api/auth/me")).raw;
  const start = JSON.parse(before).user.slug;
  const [x, y] = await Promise.all([as("PATCH", "/api/auth/me", { slug: "race-x" }), as("PATCH", "/api/auth/me", { slug: "race-y" })]);
  assert.ok([x.status, y.status].every((s) => s === 200 || s === 409), `${x.raw} ${y.raw}`);
  const live = JSON.parse((await as("GET", "/api/auth/me")).raw).user.slug;
  for (const old of [start, "race-x", "race-y"].filter((s) => s !== live)) {
    for (const prefix of ["", "/vi"]) {
      const r = await answer(`${prefix}/author/${old}`);
      assert.deepEqual([r.status, r.to], [301, `${prefix}/author/${live}`], `${prefix}/author/${old} -> ${live}`);
    }
  }
  assert.equal((await answer(`/author/${live}`)).status, 200);
});

test("a redirect keeps the query string, and a request with one neither reads nor fills the edge cache", async () => {
  await create({ lang: "en", slug: "q-live", title: "Q" });
  const where = (res) => {
    const u = new URL(res.headers.get("location"));
    return u.pathname + u.search;
  };
  // Fill the cache with the plain redirect first; a query request must not be served from it.
  const plain = await get("/en/q-live");
  assert.equal(where(plain), "/q-live");
  await plain.arrayBuffer();
  for (let i = 0; i < 20; i++) {
    const r = await get("/en/q-live");
    await r.arrayBuffer();
    if (r.headers.get("x-plumblog-cache") === "hit") break;
    await new Promise((x) => setTimeout(x, 100));
  }
  for (const [path, want] of [
    ["/en/q-live?utm=1", "/q-live?utm=1"],
    ["/page/1?utm=1", "/?utm=1"],
    ["/q-live/?utm=1&a=b", "/q-live?utm=1&a=b"],
  ]) {
    const r = await get(path);
    assert.equal(r.status, 301, path);
    assert.equal(where(r), want, path);
    assert.notEqual(r.headers.get("x-plumblog-cache"), "hit", `${path} is not read from the cache`);
    assert.equal(r.headers.get("x-plumblog-entry"), null, `${path} is answered by wasm`);
    await r.arrayBuffer();
  }
  // A stored row keeps the query too.
  await rename(await create({ lang: "en", slug: "q-old", title: "Q old" }), "q-new");
  const stored = await get("/q-old?utm=1");
  assert.equal(where(stored), "/q-new?utm=1");
  await stored.arrayBuffer();
  // A query request fills nothing: a path only ever asked with a query is still a miss.
  await create({ lang: "en", slug: "q-fill", title: "Fill" });
  for (let i = 0; i < 3; i++) {
    const r = await get("/en/q-fill?utm=1");
    await r.arrayBuffer();
    assert.notEqual(r.headers.get("x-plumblog-cache"), "hit");
    await new Promise((x) => setTimeout(x, 100));
  }
  const first = await get("/en/q-fill");
  assert.equal(first.headers.get("x-plumblog-cache"), "miss", "the query requests stored nothing");
  await first.arrayBuffer();
});
