// The reader while `multilang` is off, over HTTP on the real Worker and D1: the main language's
// listing lists each translation group once (its main-language post, else the group's original),
// every such post is at `/<slug>`, `/<lang>/...` redirects without the prefix, and the other
// languages' rows (frozen: nothing reads them) change nothing. Fixture: 30 en posts, a vi
// translation of every 3rd and an fr one of every 5th, and `ban-goc`, written in vi only, with an
// fr translation of its own. The frozen-row check beside `multilang-switch.test.mjs` is for the
// pages and queries this file adds; that file holds the listings themselves.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { d1Exec, startWorker } from "./harness.mjs";

const T = Date.now();
const DAY = 86_400_000;
const OWNER = `plb_${randomBytes(32).toString("base64url")}`;
const sha = (s) => createHash("sha256").update(s).digest("hex");

let w;
before(async () => {
  w = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (1, 1, 'boss', '${sha(OWNER)}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('site_languages', '["en","vi","fr"]', ${T}), ('multilang', '"by_lang"', ${T}),
        ('origin', '"https://blog.test"', ${T}), ('site_per_page', '10', ${T}), ('turnstile_site_key', '"key"', ${T})
        ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`,
  });
  d1Exec(
    w.state,
    `INSERT INTO tags (id, slug, name) VALUES (1, 'g1', 'G 1'), (2, 'g2', 'G 2');
     INSERT INTO series (id, slug, title) VALUES (1, 'sr', 'S');
     WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < 30)
     INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at, series_id, series_position)
     SELECT i, 'post', i, 'en', 'm' || i, 'published', ${T - DAY} + i * 1000, 1, 'Post ' || i, 'Plum.', '<p>Plum.</p>', ${T}, ${T}, CASE WHEN i % 3 = 0 THEN 1 END, i FROM s;
     INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
     SELECT 100 + i, 'post', i, 'vi', 'm' || i || '-vi', 'published', ${T - DAY} + i * 1000 + 500, 1, 'Bai ' || i, 'Man.', '<p>Man.</p>', ${T}, ${T} FROM (SELECT i FROM (WITH RECURSIVE s(i) AS (SELECT 3 UNION ALL SELECT i + 3 FROM s WHERE i < 30) SELECT i FROM s));
     INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
     SELECT 200 + i, 'post', i, 'fr', 'm' || i || '-fr', 'published', ${T - DAY} + i * 1000 + 700, 1, 'Billet ' || i, 'Prune.', '<p>Prune.</p>', ${T}, ${T} FROM (SELECT i FROM (WITH RECURSIVE s(i) AS (SELECT 5 UNION ALL SELECT i + 5 FROM s WHERE i < 30) SELECT i FROM s));
     INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
       VALUES (900, 'post', 900, 'vi', 'ban-goc', 'published', ${T - DAY} + 15500, 1, 'Ban goc', 'Man.', '<p>Plum man.</p>', ${T}, ${T}),
       (901, 'post', 900, 'fr', 'ban-goc-fr', 'published', ${T - DAY} + 15600, 1, 'Billet du ban', 'Prune.', '<p>Prune.</p>', ${T}, ${T});
     INSERT INTO posts_fts (rowid, title, body) SELECT id, title, 'plum ' || slug || CASE WHEN slug LIKE 'ban-goc%' THEN ' man' ELSE '' END FROM posts;
     INSERT OR IGNORE INTO post_tags (post_id, tag_id) SELECT id, id % 2 + 1 FROM posts;
     INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
       (2, 'bob', 'bob', 'Bob', 'writer', NULL, NULL, ${T}, ${T});
     INSERT INTO tags (id, slug, name) VALUES (3, 'solo-tag', 'Solo tag');
     INSERT INTO series (id, slug, title) VALUES (2, 'solo-series', 'Solo series');
     UPDATE posts SET author_id = 2, series_id = 2, series_position = 1 WHERE id = 900;
     INSERT OR IGNORE INTO post_tags (post_id, tag_id) VALUES (900, 3);
     INSERT INTO comments (post_id, author_name, body, body_html, status, created_at)
       VALUES (4, 'Reader', 'Nice', '<p>Nice</p>', 'approved', ${T}), (900, 'Reader', 'Nice', '<p>Nice</p>', 'approved', ${T});`,
  );
});
after(async () => {
  await w?.stop();
});

async function put(key, value) {
  const res = await fetch(`${w.url}/api/v1/settings/${key}`, {
    method: "PUT",
    headers: { authorization: `Bearer ${OWNER}`, origin: w.url, "content-type": "application/json" },
    body: JSON.stringify({ value }),
  });
  assert.equal(res.status, 204, `PUT ${key}: ${await res.text()}`);
}
const get = async (path) => {
  const r = await fetch(`${w.url}${path}`, { redirect: "manual" });
  return { status: r.status, to: r.headers.get("location"), body: await r.text() };
};
const where = (r) => (r.to ? new URL(r.to, w.url).pathname + new URL(r.to, w.url).search : null);

const TRANSLATIONS = ["m3-vi", "m6-vi", "m5-fr", "m10-fr", "ban-goc-fr"];
const PAGES = ["/", "/page/2", "/page/3", "/tag/g1", "/series/sr", "/author/olga", "/tag", "/series", "/tag/solo-tag", "/series/solo-series", "/author/bob", "/archive", "/archive/YEAR", "/archive/YEAR/page/2", "/archive/YEAR/page/4", "/m3", "/m4", "/ban-goc", "/search?q=plum", "/feed.xml", "/rss.xml", "/feed.json", "/sitemap.xml", "/llms.txt", "/nope", "/vi/nope", "/page/9"];

/** The year of the fixture's posts, read off the archive index. */
const yearOf = async () => /href="\/archive\/(\d{4})"/.exec((await get("/archive")).body)?.[1];

/** Every page's status and body, the footer's version bump aside. */
async function snapshot() {
  await put("site_footer", "same");
  const year = await yearOf();
  const out = {};
  for (const p0 of PAGES) {
    const p = p0.replace("YEAR", year);
    const r = await get(p);
    out[p0] = `${r.status} ${r.to ?? ""} ${r.body}`;
  }
  return out;
}

// The language chips after a list row (themes/spring entry.html `lang_chips`): the one place a
// list links a translation.
const CHIPS = /<p class="lang-chips">[\s\S]*?<\/p>/g;

test("the original is at /slug, its translations at /<lang>/<slug>, and lists link them only from chips", async () => {
  await put("multilang", "off");
  const original = await get("/ban-goc");
  assert.equal(original.status, 200);
  assert.match(original.body, /<html lang="en"/);
  assert.match(original.body, /<article lang="vi">/);
  assert.match(original.body, /<link rel="canonical" href="https:\/\/blog\.test\/ban-goc">/);
  for (const bad of ["noindex", 'class="untranslated"', 'class="langs"']) assert.ok(!original.body.includes(bad), bad);
  // The original names its translation; the translation is its own indexable page.
  assert.match(original.body, /hreflang="fr" href="https:\/\/blog\.test\/fr\/ban-goc-fr"/);
  assert.equal((await get("/m3")).status, 200);
  for (const slug of TRANSLATIONS) assert.equal((await get(`/${slug}`)).status, 404, slug);
  const tr = await get("/fr/ban-goc-fr");
  assert.equal(tr.status, 200);
  assert.match(tr.body, /<link rel="canonical" href="https:\/\/blog\.test\/fr\/ban-goc-fr">/);
  assert.match(tr.body, /<html lang="en"/);
  assert.match(tr.body, /<article lang="fr">/);
  assert.ok(!tr.body.includes("noindex"));
  // Lists, feeds, the sitemap and llms.txt: plain URLs, each group once, nothing else (a list's
  // chips aside).
  for (const p of ["/", "/page/2", "/page/3", "/tag/g1", "/feed.xml", "/rss.xml", "/feed.json", "/llms.txt", "/search?q=plum"]) {
    const res = await get(p);
    const { status } = res, body = res.body.replace(CHIPS, "");
    assert.equal(status, 200, p);
    for (const bad of [...TRANSLATIONS, "/vi/", "/fr/", 'class="lang-badge"', "hreflang", "xhtml:link"]) assert.ok(!body.includes(bad), `${p}: ${bad}`);
  }
  const all = (await Promise.all(["/", "/page/2", "/page/3"].map(get))).map((r) => r.body).join("");
  assert.equal(all.split('href="/ban-goc"').length - 1, 1, "the original is listed once");
  assert.match(all, /<h3 class="entry-title" lang="vi">Ban goc<\/h3>/);
  // The sitemap lists the translations too, with hreflang among each group.
  const map0 = (await get("/sitemap.xml")).body;
  assert.ok(map0.includes("https://blog.test/fr/ban-goc-fr</loc>") && map0.includes("https://blog.test/vi/m3-vi</loc>"));
  assert.ok(map0.includes("xhtml:link"));
  for (const p of ["/feed.xml", "/sitemap.xml", "/llms.txt", "/search?q=man"]) assert.ok((await get(p)).body.includes("https://blog.test/ban-goc") || p.startsWith("/search"), p);
  assert.ok((await get("/search?q=man")).body.includes('href="/ban-goc"'));
});

test("/<lang>/... redirects to the same path without the prefix; a representative goes to its plain URL", async () => {
  for (const [from, to] of [
    ["/vi/ban-goc", "/ban-goc"],
    ["/vi/", "/"],
    ["/vi/page/2", "/page/2"],
    ["/vi/tag/g1", "/tag/g1"],
    ["/fr/series/sr", "/series/sr"],
    ["/vi/author/olga", "/author/olga"],
    ["/vi/tag", "/tag"],
    ["/vi/series", "/series"],
    ["/vi/feed.xml", "/feed.xml"],
    ["/vi/rss.xml", "/rss.xml"],
    ["/vi/feed.json", "/feed.json"],
    ["/vi/search?q=plum", "/search?q=plum"],
  ]) {
    const r = await get(from);
    assert.equal(r.status, 301, from);
    assert.equal(where(r), to, from);
  }
  assert.equal((await get("/vi/nope")).status, 404);
  assert.equal((await get("/xx/m3-vi")).status, 404);
  // A translation is read at its own prefixed address.
  for (const p of ["/vi/m3-vi", "/fr/m10-fr", "/fr/ban-goc-fr"]) assert.equal((await get(p)).status, 200, p);
  // Not at another language's prefix.
  assert.equal((await get("/fr/m3-vi")).status, 404);
  assert.equal((await get("/vi/m3")).status, 404, "an en post has no vi version");
  const rows = w.query("SELECT COUNT(*) AS n FROM redirects")[0].n;
  assert.equal(rows, 0, "the redirects are computed, never stored");
});

test("the archive lists each group once; neighbours and related posts are representatives", async () => {
  const year = await yearOf();
  assert.ok(year, "the archive index lists the year");
  const index = (await get("/archive")).body;
  // 30 main posts and the original: every translation is left out of the count.
  assert.match(index, /31/);
  const pages = (await Promise.all([1, 2, 3, 4].map((n) => get(n === 1 ? `/archive/${year}` : `/archive/${year}/page/${n}`)))).filter((r) => r.status === 200);
  assert.equal(pages.length, 4, "31 posts at 10 a page");
  const all = pages.map((r) => r.body.replace(CHIPS, "")).join("");
  assert.equal(all.split('href="/ban-goc"').length - 1, 1, "the original is listed once, at its plain URL");
  for (const bad of [...TRANSLATIONS, "/vi/", "/fr/", 'class="lang-badge"']) assert.ok(!all.includes(bad), bad);
  assert.equal((await get(`/archive/${year}/page/5`)).status, 404);
  // ban-goc lies between m15 and m16: it has them as neighbours, and they have it.
  const original = (await get("/ban-goc")).body;
  assert.match(original, /class="prev" href="\/m15"/);
  assert.match(original, /class="next" href="\/m16"/);
  assert.match(original.split('class="related"')[1] ?? "", /href="\/m\d+"/, "related posts of an original");
  assert.match((await get("/m16")).body, /class="prev" href="\/ban-goc"/);
  assert.match((await get("/m15")).body, /class="next" href="\/ban-goc"/);
});

test("the comment form posts to /<slug>/comments, and the route finds the representative there", async () => {
  for (const slug of ["m4", "ban-goc"]) {
    const html = (await get(`/${slug}`)).body;
    assert.ok(html.includes(`action="/${slug}/comments"`), `${slug}: form action`);
    assert.ok(html.includes("<p>Nice</p>"), `${slug}: approved comment shown`);
  }
  const post = async (path) => {
    const res = await fetch(`${w.url}${path}`, {
      method: "POST",
      redirect: "manual",
      headers: { "content-type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({ "cf-turnstile-response": "token", name: "A", body: "hi" }).toString(),
    });
    await res.arrayBuffer();
    return { status: res.status, to: res.headers.get("location") };
  };
  // Found (this Worker has no Turnstile secret, so the post is then refused, back to the page).
  for (const slug of ["ban-goc", "m4"]) {
    const r = await post(`/${slug}/comments`);
    assert.equal(r.status, 303, slug);
    assert.ok(r.to.includes(`/${slug}?comment=error`), r.to);
  }
  // Not a page of the site: a translation, or a prefixed address.
  for (const path of ["/m3-vi/comments", "/ban-goc-fr/comments", "/vi/ban-goc/comments", "/nope/comments"]) assert.equal((await post(path)).status, 404, path);
});

test("a language-shaped word is a post or a listed language; the taxa of an original have pages; a rename redirects", async () => {
  assert.equal(where(await get("/ban-goc/")), "/ban-goc");
  assert.equal((await get("/ban-goc/")).status, 301);
  assert.equal(where(await get("/vi/")), "/");
  for (const p of ["/zz/", "/zz/page/3", "/zz/tag/g1"]) assert.equal((await get(p)).status, 404, p);
  // Used by ban-goc alone: its page links them, and each page, index and the sitemap has them.
  const page = (await get("/ban-goc")).body;
  for (const l of ["/tag/solo-tag", "/series/solo-series", "/author/bob"]) {
    assert.ok(page.includes(`href="${l}"`), l);
    const r = await get(l);
    assert.equal(r.status, 200, l);
    assert.ok(r.body.includes('href="/ban-goc"') && !r.body.includes("/vi/"), l);
  }
  assert.ok((await get("/tag")).body.includes('href="/tag/solo-tag"'));
  assert.ok((await get("/series")).body.includes('href="/series/solo-series"'));
  const map = (await get("/sitemap.xml")).body;
  for (const l of ["/tag/solo-tag", "/series/solo-series", "/author/bob"]) assert.ok(map.includes(`https://blog.test${l}</loc>`), l);
  // A post renamed in another language left `/vi/<old>`: the plain old address is one hop.
  w.exec(`INSERT INTO redirects (from_path, to_path, created_at) VALUES ('/vi/old-name', '/vi/ban-goc', ${T})`);
  const old = await get("/old-name");
  assert.equal(old.status, 301);
  assert.equal(where(old), "/ban-goc");
  w.exec("DELETE FROM redirects");
});

test("translations leave no trace: every reader page is the page of the site without them", async () => {
  // The pages of a group with translations name them (hreflang) and the sitemap lists them.
  const GROUPED = ["/m3", "/ban-goc", "/sitemap.xml"];
  const withThem = await snapshot();
  // Each page answers what it is meant to: one that 404s on both sides would pass vacuously.
  for (const p of PAGES) assert.ok(withThem[p].startsWith(["/nope", "/vi/nope", "/page/9"].includes(p) ? "404" : "200"), `${p}: ${withThem[p].slice(0, 12)}`);
  d1Exec(w.state, `DELETE FROM posts WHERE slug IN (${TRANSLATIONS.map((s) => `'${s}'`).join(",")}) OR slug LIKE 'm%-vi' OR slug LIKE 'm%-fr'`);
  const without = await snapshot();
  // The chips after a row are the one thing translations add to a list: only they are stripped.
  const label = CHIPS;
  for (const p of PAGES.filter((x) => !GROUPED.includes(x))) assert.ok(withThem[p].replace(label, "") === without[p].replace(label, ""), `${p} differs once the translations are gone`);
});

test("nothing reads the frozen rows: corrupted, every output stays the same", async () => {
  const clean = await snapshot();
  w.exec(`UPDATE listing SET published_at = 0, post_id = 2 WHERE lang <> 'en';
    UPDATE tag_listing SET published_at = 0 WHERE lang <> 'en';
    UPDATE listing_counts SET entries = entries + 50, native = native + 50 WHERE lang <> 'en';`);
  const dirty = await snapshot();
  for (const p of PAGES) assert.ok(clean[p] === dirty[p], `${p} changed with the frozen rows`);
  assert.equal((await get("/vi/ban-goc")).status, 301);
  assert.equal((await get("/ban-goc")).status, 200);
});

test("the footer links Tags and Series from the main language's listing, even when only an original in another language has them", async () => {
  await put("multilang", "off");
  // Only ban-goc (vi, id 900) keeps a tag and a series.
  w.exec("DELETE FROM post_tags WHERE post_id <> 900; UPDATE posts SET series_id = NULL WHERE id <> 900;");
  await put("site_footer", "bare 1");
  const home = (await get("/")).body;
  assert.ok(home.includes('href="/tag"') && home.includes('href="/series"'), "footer links");
  w.exec("DELETE FROM post_tags WHERE post_id = 900; UPDATE posts SET series_id = NULL WHERE id = 900;");
  await put("site_footer", "bare 2");
  const none = (await get("/")).body;
  assert.ok(!none.includes('href="/tag"') && !none.includes('href="/series"'), "no footer links");
});
