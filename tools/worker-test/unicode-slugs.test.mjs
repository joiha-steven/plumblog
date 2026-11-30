// Slugs of any script (issue #245) through the real Worker and local D1: a Cyrillic tag and a
// CJK post are created over the API, served at their percent-encoded URLs (another hex case
// redirects there, keeping nothing in the Cache API or R2), linked encoded in the sitemap and
// feed, and a rename redirects to the encoded URL. The D1 statements that build paths in SQL
// (publish, restore, delete) clear the encoded rows.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { startWorker } from "./harness.mjs";
import { cacheKeys, contentVersion, pageKeys, seed, versionId } from "./r2.mjs";

const T = Date.now();
const DAY = 86_400_000;
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const hash = createHash("sha256").update(TOKEN).digest("hex");
const JANE_SECRET = randomBytes(32).toString("base64url");
const JANE = `__Host-plumblog_session=${JANE_SECRET}`;
/** Percent-encoded as every link the Worker emits: upper hex, ASCII as is. */
const enc = (s) => encodeURIComponent(s);

let worker;
before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);
      INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (2, 'jane', 'jane--doe', 'Jane', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${createHash("sha256").update(JANE_SECRET).digest("hex")}', 2, ${T}, ${T + 29 * DAY});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T}), ('site_languages', '["en","ja"]', ${T});`,
  });
});
after(async () => {
  await worker?.stop();
});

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
/** The answer's status, the path it points at (origin dropped, still encoded) and its body. */
const answer = async (path) => {
  const res = await fetch(`${worker.url}${path}`, { redirect: "manual" });
  const loc = res.headers.get("location");
  return { status: res.status, to: loc && new URL(loc, "https://blog.test").pathname, body: await res.text() };
};
const fromRows = async () => (await api("GET", "/redirects")).json.redirects.map((x) => x.from);

test("a Cyrillic tag and a CJK post are served at their encoded URLs, an ASCII post as before", async () => {
  const tag = await api("POST", "/tags", { slug: "\u{43f}\u{440}\u{438}\u{432}\u{435}\u{442}", name: "\u{41f}\u{440}\u{438}\u{432}\u{435}\u{442}" });
  assert.equal(tag.status, 201, tag.raw);
  assert.equal(tag.json.slug, "\u{43f}\u{440}\u{438}\u{432}\u{435}\u{442}", "stored decoded");
  await create({ lang: "ja", slug: "\u{65e5}\u{672c}\u{8a9e}", title: "\u{65e5}\u{672c}\u{8a9e}", tags: [tag.json.id] });
  const ascii = await create({ lang: "en", slug: "plain-ascii", title: "Plain" });
  const url = `/ja/${enc("\u{65e5}\u{672c}\u{8a9e}")}`;
  assert.equal(url, "/ja/%E6%97%A5%E6%9C%AC%E8%AA%9E");
  const r = await answer(url);
  assert.equal(r.status, 200, url);
  assert.ok(r.body.includes(`<link rel="canonical" href="https://blog.test${url}"`), "canonical");
  assert.deepEqual([(await answer(url.toLowerCase())).status, (await answer(url.toLowerCase())).to], [301, url], "lower hex");
  const t = await answer(`/ja/tag/${enc("\u{43f}\u{440}\u{438}\u{432}\u{435}\u{442}")}`);
  assert.equal(t.status, 200);
  assert.ok(t.body.includes(`href="${url}"`), "the tag page links the post encoded");
  assert.equal((await answer("/ja/%E6%97%A5%2F")).status, 404, "an encoded slash is no page");
  assert.equal((await answer("/ja/%E6%97")).status, 404, "malformed UTF-8 is no page");
  assert.equal((await answer("/plain-ascii")).status, 200);
  assert.equal(ascii.slug, "plain-ascii");
  const sitemap = (await answer("/sitemap.xml")).body;
  assert.ok(sitemap.includes(`<loc>https://blog.test${url}</loc>`), sitemap);
  assert.ok(sitemap.includes("<loc>https://blog.test/plain-ascii</loc>"), "ASCII URL byte-identical");
  assert.ok(!sitemap.includes("\u{65e5}\u{672c}\u{8a9e}</loc>"), "never a raw slug in a URL");
  assert.ok((await answer("/ja/feed.xml")).body.includes(`https://blog.test${url}`));
});

test("a second post with the same Unicode slug in the language is the slug conflict", async () => {
  await create({ lang: "ja", slug: "\u{91cd}\u{8907}", title: "One" });
  const r = await api("POST", "/posts", { lang: "ja", slug: "\u{91cd}\u{8907}", title: "Two", markdown: "x", status: "draft" });
  assert.equal(r.status, 409, r.raw);
  assert.deepEqual(r.json, { error: "store.conflict", field: "slug" });
  const nfd = await api("POST", "/posts", { lang: "ja", slug: "e\u{301}", title: "NFD", markdown: "x", status: "draft" });
  assert.equal(nfd.status, 400, nfd.raw);
  assert.deepEqual(nfd.json, { error: "input.invalid", field: "slug" });
});

test("a renamed Unicode post redirects to its encoded URL", async () => {
  const p = await create({ lang: "ja", slug: "\u{53e4}\u{3044}", title: "Old" });
  const r = await api("PATCH", `/posts/${p.id}`, { expected_version: p.version, slug: "\u{65b0}\u{3057}\u{3044}" });
  assert.equal(r.status, 200, r.raw);
  const old = `/ja/${enc("\u{53e4}\u{3044}")}`;
  const a = await answer(old);
  assert.deepEqual([a.status, a.to], [301, `/ja/${enc("\u{65b0}\u{3057}\u{3044}")}`]);
  // Another spelling first goes to the encoded one, without a store read.
  const lower = await answer(old.toLowerCase());
  assert.deepEqual([lower.status, lower.to], [301, old]);
  assert.equal((await answer(`/ja/${enc("\u{65b0}\u{3057}\u{3044}")}`)).status, 200);
});

test("an owner row cannot hide a live Unicode post, and SQL-built paths clear encoded rows", async () => {
  const cat = `/ja/${enc("\u{732b}")}`;
  const a = await create({ lang: "ja", slug: "\u{732b}", title: "Cat" });
  for (const from of ["/ja/\u{732b}", cat]) {
    const r = await api("PUT", "/redirects", { from, to: "/plain-ascii" });
    assert.equal(r.status, 400, `${from}: ${r.raw}`);
    assert.deepEqual(r.json, { error: "redirect.from_live", field: "from" });
  }
  // Rename away: a row from the old path. A new post there takes the path back.
  const moved = await api("PATCH", `/posts/${a.id}`, { expected_version: a.version, slug: "\u{72ac}" });
  assert.equal(moved.status, 200, moved.raw);
  assert.ok((await fromRows()).includes(cat));
  const b = await create({ lang: "ja", slug: "\u{732b}", title: "Cat again" });
  assert.ok(!(await fromRows()).includes(cat), "publishing takes the encoded path back");
  // Restore (SQL builds the path from the stored slug): the owner row made while it was trashed goes.
  assert.ok((await api("POST", `/posts/${b.id}/trash`)).status < 300);
  const put = await api("PUT", "/redirects", { from: cat, to: `/ja/${enc("\u{72ac}")}` });
  assert.equal(put.status, 204, put.raw);
  assert.ok((await api("POST", `/posts/${b.id}/restore`, {})).status < 300);
  assert.ok(!(await fromRows()).includes(cat), "restoring takes the encoded path back");
  assert.equal((await answer(cat)).status, 200);
  // Delete: rows pointing at its path go with it.
  const to = await api("PUT", "/redirects", { from: "/to-the-cat", to: cat });
  assert.equal(to.status, 204, to.raw);
  assert.ok((await api("POST", `/posts/${b.id}/trash`)).status < 300);
  const del = await api("DELETE", `/posts/${b.id}`);
  assert.ok(del.status < 300, del.raw);
  assert.ok(!(await fromRows()).includes("/to-the-cat"), "deleting drops rows to its encoded path");
});

/** Polls `f` until it holds, for writes that land after the response. */
async function eventually(f, what) {
  for (let i = 0; i < 50; i++) {
    if (f()) return;
    await new Promise((r) => setTimeout(r, 100));
  }
  assert.fail(what);
}
/** A random hex case of `path`'s escapes, never the upper one. */
const spell = (path) => {
  for (;;) {
    const s = path.replace(/%[0-9A-F]{2}/g, (m) => [...m].map((c) => (Math.random() < 0.5 ? c.toLowerCase() : c)).join(""));
    if (s !== path) return s;
  }
};

test("another hex case is one uncached 301 to the upper-hex URL; that URL is cached once", async () => {
  await create({ lang: "ja", slug: "\u{9ce5}\u{304c}\u{98db}\u{3076}", title: "Bird" });
  const url = `/ja/${enc("\u{9ce5}\u{304c}\u{98db}\u{3076}")}`;
  const before = { r2: pageKeys(worker), cache: cacheKeys(worker) };
  for (let i = 0; i < 8; i++) {
    const path = spell(url);
    const res = await fetch(`${worker.url}${path}?utm=x`, { redirect: "manual" });
    await res.text();
    assert.equal(res.status, 301, path);
    assert.equal(new URL(res.headers.get("location")).pathname, url, path);
    assert.equal(new URL(res.headers.get("location")).search, "?utm=x", "query kept");
    const head = await fetch(`${worker.url}${path}`, { method: "HEAD", redirect: "manual" });
    assert.equal(head.status, 301, `HEAD ${path}`);
  }
  // A canonical render that follows lands its writes; by then any write a spelling caused
  // (they are queued the same way) has landed too.
  const first = await fetch(`${worker.url}${url}`, { redirect: "manual" });
  await first.text();
  assert.equal(first.status, 200);
  const mine = (keys) => keys.filter((k) => k.toLowerCase().includes(url.toLowerCase()));
  await eventually(() => mine(pageKeys(worker)).length > 0 && mine(cacheKeys(worker)).length > 0, `${url} was never stored`);
  assert.deepEqual(mine(before.r2), [], "nothing for this post in R2 before");
  assert.deepEqual(mine(before.cache), [], "nothing for this post in the Cache API before");
  const r2 = mine(pageKeys(worker));
  const cache = mine(cacheKeys(worker));
  assert.equal(r2.length, 1, `one R2 object: ${r2.join(", ")}`);
  assert.ok(r2[0].endsWith(url), r2[0]);
  assert.equal(cache.length, 1, `one Cache API entry: ${cache.join(", ")}`);
  assert.ok(cache[0].endsWith(url), cache[0]);
  const again = await fetch(`${worker.url}${url}`, { redirect: "manual" });
  await again.text();
  assert.equal(again.status, 200);
  assert.equal(again.headers.get("x-plumblog-cache"), "hit", "the canonical URL is served from the cache");
  // The entry's fast path never looks a spelling up: an R2 object under one is not served.
  const lower = url.toLowerCase();
  seed(worker, `pages/${await versionId(worker)}/v${contentVersion(worker)}${lower}`);
  const planted = await fetch(`${worker.url}${lower}`, { redirect: "manual" });
  await planted.text();
  assert.equal(planted.status, 301, "a stored spelling is not served");
  assert.equal(planted.headers.get("x-plumblog-entry"), null, "the entry did not answer it");
  // An encoded ASCII byte stays no page, in either case, and is not redirected.
  for (const path of ["/%41", "/%61bc", "/ja/%e6%97%a5%2f"]) assert.equal((await answer(path)).status, 404, path);
});

// Slugs stored before the rule (`a--b` was allowed) must keep working: an unchanged slug is
// never re-checked, and a cursor or URL that holds one is still read.
test("a user with a legacy a--b slug can still edit their profile", async () => {
  const me = (body) =>
    fetch(`${worker.url}/api/auth/me`, {
      method: "PATCH",
      // A session request comes from the configured site origin (CSRF check).
      headers: { cookie: JANE, origin: "https://blog.test", "content-type": "application/json" },
      body: JSON.stringify(body),
    }).then(async (r) => ({ status: r.status, raw: await r.text() }));
  for (const body of [{ display_name: "Jane D" }, { slug: "jane--doe", display_name: "Jane E" }]) {
    const r = await me(body);
    assert.equal(r.status, 200, `${JSON.stringify(body)}: ${r.raw}`);
  }
  assert.equal((await me({ slug: "jane--d" })).status, 400, "a new slug follows the rule");
});

test("a tag, series or post with a legacy a--b slug can be edited with the slug resent", async () => {
  const tag = (await api("POST", "/tags", { slug: "old-tag", name: "Old" })).json;
  const ser = (await api("POST", "/series", { slug: "old-series", title: "Old" })).json;
  const post = await create({ lang: "en", slug: "legacy-post", title: "Legacy" });
  worker.exec(`UPDATE tags SET slug = 'old--tag' WHERE id = ${tag.id};
    UPDATE series SET slug = 'old--series' WHERE id = ${ser.id};
    UPDATE posts SET slug = 'legacy--post' WHERE id = ${post.id};`);
  for (const [path, body] of [
    [`/tags/${tag.id}`, { slug: "old--tag", name: "Renamed" }],
    [`/series/${ser.id}`, { slug: "old--series", title: "Renamed" }],
    [`/posts/${post.id}`, { expected_version: post.version, slug: "legacy--post", title: "Renamed" }],
  ]) {
    const r = await api("PATCH", path, body);
    assert.equal(r.status, 200, `${path}: ${r.raw}`);
  }
  assert.equal((await api("PATCH", `/tags/${tag.id}`, { slug: "new--tag" })).status, 400, "a new slug follows the rule");
  assert.equal((await answer("/legacy--post")).status, 200);
});

test("the series list pages past a legacy a--b slug", async () => {
  const a = (await api("POST", "/series", { slug: "aaa-b", title: "AB" })).json;
  worker.exec(`UPDATE series SET slug = 'aaa--b' WHERE id = ${a.id}`);
  await api("POST", "/series", { slug: "aaa-c", title: "AC" });
  const first = await api("GET", "/series?limit=1");
  assert.equal(first.json.series[0].slug, "aaa--b", first.raw);
  const next = await api("GET", `/series?limit=1&cursor=${first.json.next_cursor}`);
  assert.equal(next.status, 200, next.raw);
  assert.equal(next.json.series[0].slug, "aaa-c");
});
