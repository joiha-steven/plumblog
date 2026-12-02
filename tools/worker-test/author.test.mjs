// Author pages and the byline, through the real Worker and local D1: `/author/<slug>` lists
// the author's translation groups in the default language, `/<lang>/author/<slug>` in another
// listed one (each group by its post in that language, else by its original); an author with
// no post in the language is a 404 and not in the sitemap; a disabled author's page still works; posts
// name their author (and JSON-LD does); a post stored with the slug `author` stays reachable.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { startWorker } from "./harness.mjs";

const T = Date.now();
const DAY = 86_400_000;
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const hash = createHash("sha256").update(TOKEN).digest("hex");
// Vietnamese with stacked diacritics, and a name far longer than a line.
const MAI = "\u0110\u1ed7 Th\u1ecb Mai";
const LONG = "Bartholomew-Maximilian ".repeat(8).trim();

let worker;
before(async () => {
  const post = (id, author, lang, slug, ago, status = "published") =>
    `(${id}, 'post', ${id}, '${lang}', '${slug}', '${status}', ${status === "published" ? T - ago * DAY : "NULL"}, ${author}, 'Title ${slug}', 'x', '<p>x</p>', ${T}, ${T})`;
  const posts = [
    post(11, 2, "en", "m-new", 1),
    post(12, 2, "en", "m-old", 3),
    post(13, 2, "vi", "m-vi-1", 2),
    post(14, 2, "vi", "m-vi-2", 4),
    post(15, 2, "vi", "m-vi-3", 5),
    post(16, 2, "vi", "m-vi-4", 6),
    post(17, 2, "vi", "m-vi-5", 7),
    post(18, 2, "vi", "m-vi-6", 8),
    post(19, 3, "en", "o-one", 9),
    post(20, 4, "en", "b-one", 1),
    post(21, 5, "vi", "c-one", 1),
    post(22, 7, "en", "g-draft", 1, "draft"),
  ];
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, bio, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', '', 'owner', NULL, NULL, ${T}, ${T}),
        (2, 'mai-login', 'mai', '${MAI}', 'a private bio', 'writer', NULL, NULL, ${T}, ${T}),
        (3, 'old-login', 'old', 'Old Hand', '', 'writer', NULL, ${T}, ${T}, ${T}),
        (4, 'bao-login', 'bao', '${LONG}', '', 'writer', NULL, NULL, ${T}, ${T}),
        (5, 'cuong-login', 'cuong', 'Cuong', '', 'writer', NULL, NULL, ${T}, ${T}),
        (6, 'dung-login', 'dung', 'Dung', '', 'writer', NULL, NULL, ${T}, ${T}),
        (7, 'ghost-login', 'ghost', 'Ghost', '', 'writer', NULL, NULL, ${T}, ${T});
      INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) VALUES ${posts.join(",\n")};
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T}), ('site_languages', '["en","vi"]', ${T}), ('site_per_page', '5', ${T});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '"by_lang"', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`,
  });
});
after(async () => {
  await worker?.stop();
});

const text = async (path) => {
  const res = await fetch(`${worker.url}${path}`, { redirect: "manual" });
  return { status: res.status, body: await res.text(), location: res.headers.get("location"), res };
};
/** Post links in a listing, in order. */
const hits = (html) => {
  const list = html.split('<ol class="posts">')[1]?.split("</ol>")[0] ?? "";
  return [...list.matchAll(/<a class="entry[^"]*" href="([^"]+)"/g)].map((m) => m[1]);
};
const esc = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

// Every post of mai is its own group, so both languages list all 8, each at its own URL.
const MAI_P1 = ["/m-new", "/vi/m-vi-1", "/m-old", "/vi/m-vi-2", "/vi/m-vi-3"];

test("an author page lists each group once, newest first, headed by the display name", async () => {
  const en = await text("/author/mai");
  assert.equal(en.status, 200, en.body);
  assert.deepEqual(hits(en.body), MAI_P1);
  assert.match(en.body, new RegExp(`<h1 class="list-title" dir="auto">${esc(MAI)}</h1>`));
  assert.match(en.body, /<link rel="canonical" href="https:\/\/blog\.test\/author\/mai">/);
  assert.match(en.body, /hreflang="vi" href="https:\/\/blog\.test\/vi\/author\/mai"/);
  assert.match(en.body, /hreflang="x-default" href="https:\/\/blog\.test\/author\/mai"/);
  const vi = await text("/vi/author/mai");
  assert.equal(vi.status, 200, vi.body);
  assert.match(vi.body, /<html lang="vi"/);
  assert.deepEqual(hits(vi.body), MAI_P1);
  assert.match(vi.body, /hreflang="en" href="https:\/\/blog\.test\/author\/mai"/);
});

test("only the display name and slug are public", async () => {
  for (const path of ["/author/mai", "/vi/author/mai", "/m-new", "/author/old"]) {
    const { body } = await text(path);
    for (const secret of ["mai-login", "old-login", "a private bio", "owner"]) {
      assert.ok(!body.includes(secret), `${path} leaks ${secret}`);
    }
  }
});

test("paging: page 2, page 1 redirects, past the end is a 404", async () => {
  const p2 = await text("/vi/author/mai/page/2");
  assert.equal(p2.status, 200, p2.body);
  assert.deepEqual(hits(p2.body), ["/vi/m-vi-4", "/vi/m-vi-5", "/vi/m-vi-6"]);
  assert.match(p2.body, /href="\/vi\/author\/mai" rel="prev"/);
  assert.doesNotMatch(p2.body, /rel="alternate" hreflang/);
  assert.match((await text("/vi/author/mai")).body, /href="\/vi\/author\/mai\/page\/2" rel="next"/);
  for (const [path, to] of [
    ["/vi/author/mai/page/1", "/vi/author/mai"],
    ["/author/mai/page/1", "/author/mai"],
    ["/en/author/mai", "/author/mai"],
    ["/en/author/mai/page/1", "/author/mai"],
    ["/author/mai/", "/author/mai"],
    ["/vi/author/mai/", "/vi/author/mai"],
  ]) {
    const r = await text(path);
    assert.equal(r.status, 301, path);
    assert.equal(new URL(r.location, worker.url).pathname, to, path);
  }
  assert.deepEqual(hits((await text("/author/mai/page/2")).body), ["/vi/m-vi-4", "/vi/m-vi-5", "/vi/m-vi-6"]);
  for (const path of ["/author/mai/page/3", "/vi/author/mai/page/3", "/author/mai/page/0", "/author/mai/page/x"]) {
    assert.equal((await text(path)).status, 404, path);
  }
});

test("no post in the language, an unlisted language or an unknown slug is a 404, never an empty page", async () => {
  for (const path of [
    "/author/dung", // no posts at all
    "/author/ghost", // a draft only
    "/author/cuong", // posts only in vi
    "/vi/author/bao", // posts only in en
    "/author/nobody",
    "/vi/author/nobody",
    "/de/author/mai", // not a listed language
    "/author/Mai",
  ]) {
    assert.equal((await text(path)).status, 404, path);
  }
  assert.equal((await text("/vi/author/cuong")).status, 200);
});

test("a disabled author's published posts stay listed", async () => {
  const page = await text("/author/old");
  assert.equal(page.status, 200, page.body);
  assert.deepEqual(hits(page.body), ["/o-one"]);
  assert.match(page.body, /Old Hand/);
  assert.match((await text("/o-one")).body, /<a href="\/author\/old" rel="author" dir="auto">Old Hand<\/a>/);
});

test("a post names its author and links the page in its own language", async () => {
  const en = (await text("/m-new")).body;
  assert.match(en, new RegExp(`<span class="byline">By <a href="/author/mai" rel="author" dir="auto">${esc(MAI)}</a></span>`));
  const vi = (await text("/vi/m-vi-1")).body;
  assert.match(vi, new RegExp(`<span class="byline">T\u00e1c\u00a0gi\u1ea3: <a href="/vi/author/mai" rel="author" dir="auto">${esc(MAI)}</a></span>`));
  const long = (await text("/b-one")).body;
  assert.ok(long.includes(`rel="author" dir="auto">${LONG}</a>`), "a long name is not cut");
  const page = (await text("/author/bao")).body;
  assert.ok(page.includes(`dir="auto">${LONG}</h1>`));
});

test("JSON-LD names the post's author with their page", async () => {
  const en = (await text("/m-new")).body;
  assert.ok(en.includes(`"author":{"@type":"Person","name":"${MAI}","url":"https://blog.test/author/mai"}`), en);
  const vi = (await text("/vi/m-vi-1")).body;
  assert.ok(vi.includes(`"author":{"@type":"Person","name":"${MAI}","url":"https://blog.test/vi/author/mai"}`));
});

test("the sitemap lists each author page that exists, per language, with hreflang", async () => {
  const map = (await text("/sitemap.xml")).body;
  for (const loc of ["/author/mai", "/vi/author/mai", "/author/old", "/author/bao", "/vi/author/cuong"]) {
    assert.ok(map.includes(`<loc>https://blog.test${loc}</loc>`), loc);
  }
  for (const loc of ["/author/cuong", "/vi/author/bao", "/author/dung", "/vi/author/dung", "/author/ghost", "/author/olga"]) {
    assert.ok(!map.includes(`<loc>https://blog.test${loc}</loc>`), loc);
  }
  const mai = map.slice(map.indexOf("<loc>https://blog.test/author/mai</loc>"));
  const entry = mai.slice(0, mai.indexOf("</url>"));
  assert.match(entry, /hreflang="vi" href="https:\/\/blog\.test\/vi\/author\/mai"/);
  assert.match(entry, /hreflang="x-default" href="https:\/\/blog\.test\/author\/mai"/);
});

test("the pages are cached like a tag page", async () => {
  const first = await text("/vi/author/mai");
  assert.match(first.res.headers.get("cache-control") ?? "", /s-maxage=31536000/);
  const etag = first.res.headers.get("etag");
  assert.ok(etag);
  const again = await fetch(`${worker.url}/vi/author/mai`, { headers: { "if-none-match": etag } });
  assert.equal(again.status, 304);
});

test("`author` is refused as a default-language slug, and a post stored with it stays reachable", async () => {
  const api = (body) =>
    fetch(`${worker.url}/api/v1/posts`, {
      method: "POST",
      headers: { authorization: `Bearer ${TOKEN}`, origin: worker.url, "content-type": "application/json" },
      body: JSON.stringify(body),
    }).then(async (r) => ({ status: r.status, json: await r.json() }));
  const en = await api({ lang: "en", slug: "author", title: "T", markdown: "x", status: "draft" });
  assert.deepEqual(en.json, { error: "input.invalid", field: "slug" });
  const vi = await api({ lang: "vi", slug: "author", title: "T", markdown: "x", status: "draft" });
  assert.equal(vi.status, 201, JSON.stringify(vi.json));

  // Stored before the author pages: written to the database directly.
  worker.exec(
    `INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) VALUES
     (901, 'post', 901, 'en', 'author', 'published', ${T - DAY}, 1, 'Old author post', 'x', '<p>old</p>', ${T}, ${T})`,
  );
  const old = await text("/author");
  assert.equal(old.status, 200, old.body);
  assert.match(old.body, /Old author post/);
  assert.equal((await text("/author/mai")).status, 200, "and /author/<slug> is still the listing");
  const slash = await text("/author/");
  assert.equal(slash.status, 301);
  assert.equal(new URL(slash.location, worker.url).pathname, "/author");
});
