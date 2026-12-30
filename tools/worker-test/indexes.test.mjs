// Tag, series and archive index pages, their footer links and the related posts of a post page,
// through the real Worker and local D1. The same rules run over the in-memory store in
// crates/worker/src/pages/index_tests.rs.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";
import { quietRoutes, startWorker } from "./harness.mjs";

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
      INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '"by_lang"', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`,
  });
});
after(async () => {
  await worker?.stop();
});

const text = async (path, headers) => {
  const res = await fetch(`${worker.url}${path}`, { redirect: "manual", headers });
  return { status: res.status, body: await res.text(), location: res.headers.get("location"), res };
};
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
/** `[href, name, count]` of each row of an index page. */
const rows = (html) =>
  [...html.matchAll(/<li><a href="([^"]+)"[^>]*>([^<]*)<\/a><span class="count">([^<]*)<\/span>/g)].map((m) => [m[1], m[2], m[3]]);
/** `[href, text]` of the footer's index links. */
const footer = (html) => {
  const nav = html.split('<nav class="foot-links"')[1]?.split("</nav>")[0] ?? "";
  return [...nav.matchAll(/<a href="([^"]+)">([^<]*)<\/a>/g)].map((m) => [m[1], m[2]]).filter((l) => !l[0].endsWith("feed.xml"));
};
/** The links of the related-posts section, `null` without one. */
const related = (html) => {
  const section = html.split('<section class="related"')[1]?.split("</section>")[0];
  return section === undefined ? null : [...section.matchAll(/<a href="([^"]+)"/g)].map((m) => m[1]);
};

test("a fresh site has no index pages and shows no footer links", async () => {
  for (const path of ["/tag", "/series", "/archive", "/vi/tag", "/vi/series"]) {
    assert.equal((await text(path)).status, 404, path);
  }
  const home = await text("/");
  assert.equal(home.status, 200);
  assert.deepEqual(footer(home.body), []);
  const map = (await text("/sitemap.xml")).body;
  for (const loc of ["/tag", "/series", "/archive"]) assert.ok(!map.includes(`<loc>https://blog.test${loc}</loc>`), loc);
  await seed();
});

async function seed() {
  const tag = async (slug, name) => (await api("POST", "/tags", { slug, name })).json.id;
  const [daLat, anUong, zebra, an] = [
    await tag("da-lat", "\u0110\u00E0 L\u1EA1t"),
    await tag("an-uong", "\u0103n u\u1ED1ng"),
    await tag("zebra", "Zebra"),
    await tag("an", "an"),
  ];
  const journey = (await api("POST", "/series", { slug: "journey", title: "Rust Journey", description: "A long way." })).json.id;
  const chuyen = (await api("POST", "/series", { slug: "chuyen", title: "\u0110\u01B0\u1EDDng \u0111i", description: "" })).json.id;
  const long = "A series name so long that it has to wrap on a phone and never push the page sideways";
  const wide = (await api("POST", "/series", { slug: "wide", title: long, description: "" })).json.id;
  await create({ lang: "en", slug: "e1", title: "E1", tags: [zebra, an], series_id: journey, published_at: T - 2 * DAY });
  await create({ lang: "en", slug: "e2", title: "E2", tags: [zebra], series_id: journey, published_at: T - 3 * DAY });
  await create({ lang: "en", slug: "e3", title: "E3", series_id: wide, published_at: T - 400 * DAY });
  await create({ lang: "vi", slug: "v1", title: "V1", tags: [daLat, anUong, zebra], series_id: chuyen });
  await create({ lang: "vi", slug: "v2", title: "V2", tags: [daLat] });
  await create({ lang: "en", slug: "e-draft", title: "Draft", tags: [an], status: "draft", published_at: null });
  await create({ lang: "en", slug: "e-page", title: "Page", kind: "page", tags: [an], published_at: T - 5 * DAY });
}

test("a static page shows no publish date, on its page or in a search row", async () => {
  assert.doesNotMatch((await text("/e-page")).body, /<time /);
  assert.match((await text("/e1")).body, /<time /);
  const found = (await text("/search?q=words")).body.split('<ol class="posts">')[1].split("</ol>")[0];
  const items = found.split("</li>");
  assert.doesNotMatch(items.find((i) => i.includes('href="/e-page"')), /<time /);
  assert.match(items.find((i) => i.includes('href="/e1"')), /<time /);

  // The admin preview: a saved page has no date either. A document the admin has not saved yet
  // is always a post there (it creates no pages), so it keeps one.
  const preview = async (form) => {
    const res = await fetch(`${worker.url}/api/preview`, {
      method: "POST",
      headers: { authorization: `Bearer ${TOKEN}`, origin: worker.url, "content-type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({ title: "T", body: "Words.", lang: "en", ...form }).toString(),
    });
    assert.equal(res.status, 200, await res.clone().text());
    return res.text();
  };
  const saved = (await api("GET", "/posts?kind=page")).json.posts.find((p) => p.slug === "e-page");
  assert.doesNotMatch(await preview({ id: String(saved.id) }), /<time /);
  assert.match(await preview({}), /<time /);
});

test("the tag index is alphabetical per language, accents folded, with counts", async () => {
  const en = await text("/tag");
  assert.equal(en.status, 200, en.body);
  assert.match(en.body, /<h1 class="list-title">Tags<\/h1>/);
  assert.deepEqual(
    rows(en.body),
    [
      ["/tag/an", "an", "1 post"],
      ["/tag/zebra", "Zebra", "2 posts"],
    ],
    "a draft and a page do not count; zebra counts e1 and e2 (v1 is vi): by_lang is strict",
  );
  const vi = await text("/vi/tag");
  assert.equal(vi.status, 200, vi.body);
  assert.match(vi.body, /<html lang="vi"/);
  assert.match(vi.body, /<h1 class="list-title">Th\u1EBB<\/h1>/);
  assert.deepEqual(rows(vi.body), [
    ["/vi/tag/an-uong", "\u0103n u\u1ED1ng", "1 b\u00E0i"],
    ["/vi/tag/da-lat", "\u0110\u00E0 L\u1EA1t", "2 b\u00E0i"],
    ["/vi/tag/zebra", "Zebra", "1 b\u00E0i"],
  ]);
  for (const html of [en.body, vi.body]) {
    assert.match(html, /hreflang="en" href="https:\/\/blog\.test\/tag"/);
    assert.match(html, /hreflang="vi" href="https:\/\/blog\.test\/vi\/tag"/);
    assert.match(html, /hreflang="x-default" href="https:\/\/blog\.test\/tag"/);
  }
});

test("the series index shows descriptions and counts, one language at a time", async () => {
  const en = await text("/series");
  assert.equal(en.status, 200, en.body);
  const long = "A series name so long that it has to wrap on a phone and never push the page sideways";
  assert.deepEqual(rows(en.body), [
    ["/series/wide", long, "1 post"],
    ["/series/journey", "Rust Journey", "2 posts"],
  ]);
  assert.match(en.body, /<p class="index-desc" dir="auto">A long way\.<\/p>/);
  const vi = await text("/vi/series");
  assert.equal(vi.status, 200, vi.body);
  assert.deepEqual(rows(vi.body), [["/vi/series/chuyen", "\u0110\u01B0\u1EDDng \u0111i", "1 b\u00E0i"]]);
  assert.match(vi.body, /hreflang="en" href="https:\/\/blog\.test\/series"/, "both languages have a series index");
});

test("the archive index lists a language's years, newest first, with its own posts only", async () => {
  const r = await text("/archive");
  assert.equal(r.status, 200, r.body);
  const found = rows(r.body);
  const years = found.map((x) => Number(x[1]));
  assert.deepEqual(years, [...years].sort((a, b) => b - a), "newest first");
  assert.equal(found.reduce((n, x) => n + Number(x[2].split(" ")[0]), 0), 3, "the 3 en posts");
  assert.ok(found.every((x) => x[0] === `/archive/${x[1]}`));
  const vi = await text("/vi/archive");
  assert.equal(vi.status, 200, vi.body);
  const viRows = rows(vi.body);
  assert.equal(viRows.reduce((n, x) => n + Number(x[2].split(" ")[0]), 0), 2, "the 2 vi posts");
  assert.ok(viRows.every((x) => x[0] === `/vi/archive/${x[1]}`));
  assert.match(r.body, /hreflang="vi" href="https:\/\/blog\.test\/vi\/archive"/);
  assert.match(vi.body, /hreflang="x-default" href="https:\/\/blog\.test\/archive"/);
});

test("one URL per page, unlisted languages and wrong input", async () => {
  const moved = async (path, to) => {
    const r = await text(path);
    assert.equal(r.status, 301, path);
    assert.equal(new URL(r.location).pathname, to, path);
  };
  await moved("/en/tag", "/tag");
  await moved("/en/series", "/series");
  await moved("/tag/", "/tag");
  await moved("/series/", "/series");
  await moved("/archive/", "/archive");
  await moved("/vi/tag/", "/vi/tag");
  for (const path of ["/de/tag", "/de/series", "/tag/page/2", "/Tag", "/archive/page/2x"]) {
    assert.equal((await text(path)).status, 404, path);
  }
});

test("the footer links to an index only where it has something to list", async () => {
  assert.deepEqual(footer((await text("/")).body), [
    ["/tag", "Tags"],
    ["/series", "Series"],
    ["/archive", "Archive"],
  ]);
  assert.deepEqual(footer((await text("/vi/")).body), [
    ["/vi/tag", "Th\u1EBB"],
    ["/vi/series", "Lo\u1EA1t b\u00E0i"],
    ["/vi/archive", "L\u01B0u tr\u1EEF"],
  ]);
  assert.deepEqual(footer((await text("/e1")).body), footer((await text("/")).body), "on post pages too");
});

test("the sitemap lists each non-empty index with its language versions", async () => {
  const map = (await text("/sitemap.xml")).body;
  for (const loc of ["/tag", "/vi/tag", "/series", "/vi/series", "/archive"]) {
    assert.ok(map.includes(`<loc>https://blog.test${loc}</loc>`), loc);
  }
  assert.ok(map.includes("<loc>https://blog.test/vi/archive</loc>"));
  const tags = map.slice(map.indexOf("<loc>https://blog.test/tag</loc>"));
  assert.match(tags.slice(0, tags.indexOf("</url>")), /hreflang="vi" href="https:\/\/blog\.test\/vi\/tag"/);
});

test("index pages are cached and revalidate like other listings", async () => {
  for (const path of ["/tag", "/vi/series", "/archive"]) {
    const first = await text(path);
    assert.match(first.res.headers.get("cache-control") ?? "", /s-maxage=31536000/, path);
    const etag = first.res.headers.get("etag");
    assert.ok(etag, path);
    const again = await fetch(`${worker.url}${path}`, { headers: { "if-none-match": etag } });
    assert.equal(again.status, 304, path);
  }
});

test("related posts: most shared tags first, then newest; own language only; none for pages", async () => {
  const tag = async (slug, name) => (await api("POST", "/tags", { slug, name })).json.id;
  const [a, b, c] = [await tag("rel-a", "Rel A"), await tag("rel-b", "Rel B"), await tag("rel-c", "Rel C")];
  const make = (slug, tags, days, extra = {}) =>
    create({ lang: "en", slug, title: `T ${slug}`, tags, published_at: T - days * DAY - 10 * DAY, ...extra });
  const me = await make("rel-me", [a, b], 9);
  await make("rel-old", [a], 8);
  await make("rel-both", [a, b], 7);
  await make("rel-bnew", [b], 5);
  await make("rel-anew", [a, c], 4);
  await make("rel-conly", [c], 3);
  await make("rel-draft", [a], 2, { status: "draft", published_at: null });
  await make("rel-page", [a], 2, { kind: "page" });
  await create({ lang: "vi", slug: "rel-me-vi", title: "B\u1EA3n Vi\u1EC7t", tags: [a, b], translation_of: me.id });
  await create({ lang: "vi", slug: "rel-vi-other", title: "B\u00E0i li\u00EAn quan r\u1EA5t d\u00E0i ".repeat(6), tags: [a] });
  const en = await text("/rel-me");
  assert.equal(en.status, 200, en.body);
  assert.deepEqual(related(en.body), ["/rel-both", "/rel-anew", "/rel-bnew"], "two shared first, then newest; three at most");
  assert.match(en.body, /<h2 id="related_title">Related posts<\/h2>/);
  assert.ok(en.body.indexOf("</article>") < en.body.indexOf('class="related"'), "after the article");
  const vi = await text("/vi/rel-me-vi");
  assert.deepEqual(related(vi.body), ["/vi/rel-vi-other"], "its own language, never its translation");
  assert.match(vi.body, /<h2 id="related_title">B\u00E0i li\u00EAn quan<\/h2>/);
  assert.match(vi.body, /B\u00E0i li\u00EAn quan r\u1EA5t d\u00E0i B\u00E0i li\u00EAn quan r\u1EA5t d\u00E0i/, "a long title is listed whole");
  assert.equal(related((await text("/rel-conly")).body)?.length, 1, "shares C with rel-anew only");
  assert.equal(related((await text("/e3")).body), null, "no tags, no section");
  assert.equal(related((await text("/rel-page")).body), null, "a static page has none");
});

test("a post stored at an index address wins: no footer link, no second sitemap entry", async () => {
  await create({ lang: "vi", slug: "tag", title: "Legacy tag post" });
  assert.match((await text("/vi/tag")).body, /Legacy tag post/);
  assert.deepEqual(footer((await text("/vi/")).body).map((l) => l[0]), ["/vi/series", "/vi/archive"]);
  assert.deepEqual(footer((await text("/")).body).map((l) => l[0]), ["/tag", "/series", "/archive"], "the default language is unaffected");
  const map = (await text("/sitemap.xml")).body;
  assert.equal(map.split("<loc>https://blog.test/vi/tag</loc>").length - 1, 1, "the post only");
  assert.doesNotMatch((await text("/tag")).body, /<link rel="alternate" hreflang="vi"/, "the shadowed index is not an alternate");
});

test("the cloud layout: every index as words, each a finger-sized target that never collides", async () => {
  const layout = async (value) => assert.equal((await api("PUT", "/themes/spring/options/index_layout", { value })).status, 204);
  const browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
  try {
    await layout("cloud");
    const paths = ["/tag", "/series", "/archive"];
    for (const path of paths) {
      const first = (await text(path)).body;
      assert.match(first, /<ul class="cloud">/, path);
      assert.equal((await text(path)).body, first, `${path}: the same order every time`);
    }
    // One context per width, not per page: this shard runs close to its time cap.
    for (const width of [320, 1440]) {
      const ctx = await browser.newContext({ viewport: { width, height: 900 }, ...(width < 768 ? { isMobile: true, hasTouch: true } : {}) });
      const page = await ctx.newPage();
      for (const path of paths) {
        await page.goto(worker.url + path);
        await page.evaluate(() => document.fonts.ready);
        const m = await page.evaluate(() => {
          const r = [...document.querySelectorAll(".cloud a")].map((a) => a.getBoundingClientRect());
          const overlaps = r.flatMap((x, i) => r.slice(i + 1).filter((y) => x.left < y.right - 0.5 && y.left < x.right - 0.5 && x.top < y.bottom - 0.5 && y.top < x.bottom - 0.5));
          return { n: r.length, small: r.filter((x) => x.width < 43.5 || x.height < 43.5).length, overlaps: overlaps.length, over: document.documentElement.scrollWidth - document.documentElement.clientWidth };
        });
        assert.ok(m.n > 0, `${path} ${width}: no words`);
        assert.deepEqual([m.small, m.overlaps, m.over], [0, 0, 0], `${path} ${width}: small targets, overlaps, overflow`);
      }
      await ctx.close();
    }
  } finally {
    await browser.close();
    await layout("list");
  }
});

test("tag and series indexes render once per content version, not per request", async () => {
  const cache = async (path) => (await text(path)).res.headers.get("x-plumblog-cache");
  const tagId = (await api("POST", "/tags", { slug: "cached", name: "Cached" })).json.id;
  // A write bumps the site-wide content version: the next read of each index is a miss.
  await create({ lang: "en", slug: "cache-1", title: "Cache 1", tags: [tagId] });
  for (const path of ["/tag", "/series"]) {
    assert.equal(await cache(path), "miss", `${path} after a write`);
    for (let i = 0; i < 3; i++) assert.equal(await cache(path), "hit", `${path} read again, no content change`);
  }
  // Reading other pages is not a content change.
  await text("/archive");
  await text("/");
  assert.equal(await cache("/tag"), "hit", "other reads leave the index cached");
  // Publishing another tagged post is.
  await create({ lang: "en", slug: "cache-2", title: "Cache 2", tags: [tagId] });
  const fresh = await text("/tag");
  assert.equal(fresh.res.headers.get("x-plumblog-cache"), "miss", "/tag after a publish");
  assert.ok(rows(fresh.body).some((r) => r[0] === "/tag/cached" && r[2] === "2 posts"), "the new count shows");
  assert.equal(await cache("/tag"), "hit");
  assert.equal(await cache("/series"), "miss", "/series also rebuilds once after any write");
  assert.equal(await cache("/series"), "hit");
});

// Last: it adds rows the tests above count. The body is what the admin's "translate" sends: no kind.
test("a translation takes the kind of what it translates", async () => {
  const id = async (kind, slug) => (await api("GET", `/posts?kind=${kind}`)).json.posts.find((p) => p.slug === slug).id;
  const page = await id("page", "e-page");
  const copy = { title: "Trang", markdown: "Some words here.", lang: "vi", translation_of: page, slug: "trang" };
  const made = await api("POST", "/posts", { ...copy, status: "published", published_at: T - DAY });
  assert.equal(made.status, 201, made.raw);
  assert.equal(made.json.kind, "page");
  assert.equal((await text("/vi/trang")).status, 200);
  assert.ok(!(await text("/vi/")).body.includes('href="/vi/trang"'), "a page is in no list");
  assert.ok(!(await text("/vi/feed.xml")).body.includes("/vi/trang"), "nor in the feed");

  const post = await api("POST", "/posts", { ...copy, translation_of: await id("post", "e1"), slug: "e-mot" });
  assert.equal(post.json.kind, "post", post.raw);

  // A group left mixed by a version before #911 (the API can no longer make one, so it is written
  // here): the member wrongly made a post must not spread it, the group's first row decides.
  worker.exec(`UPDATE posts SET kind = 'post' WHERE id = ${made.json.id}`);
  assert.equal((await api("GET", `/posts/${page}`)).json.kind, "page", "the first row is still a page");
  const third = await api("POST", "/posts", { ...copy, lang: "fr", slug: "page-fr", translation_of: made.json.id });
  assert.equal(third.json.kind, "page", third.raw);

  // Asking for the other kind is refused, not quietly overridden.
  const other = await api("POST", "/posts", { ...copy, kind: "post", slug: "khac" });
  assert.equal(other.status, 400, other.raw);
  assert.equal(other.json.field, "kind", other.raw);
});
