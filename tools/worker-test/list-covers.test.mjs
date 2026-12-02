// List images (spring option list_images) against the real Worker with local D1 and R2: every
// list page (home, page 2, tag, series, archive year) shows each post's cover in the same sizes
// and formats as the post page, sized, eager only on the page's first row; a changed, removed or
// resized cover shows on every cached list page on the next view (each bumps the content
// version); a cover in use cannot be deleted. In a browser, a list mixing posts with and
// without covers keeps its rows in line and shifts nothing (CLS 0).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";

import { quietRoutes, startWorker } from "./harness.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const session = randomBytes(32).toString("base64url");
const fixture = (name) => readFileSync(new URL(`./fixtures/${name}`, import.meta.url));

/** JPEG headers only: the original the sizes are made from. */
function jpeg(w, h) {
  const sof = Buffer.from([0xff, 0xc0, 0, 11, 8, h >> 8, h & 255, w >> 8, w & 255, 1, 1, 0x11, 0]);
  const app0 = Buffer.from([0xff, 0xe0, 0, 16, 0x4a, 0x46, 0x49, 0x46, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0]);
  return Buffer.concat([Buffer.from([0xff, 0xd8]), app0, sof, Buffer.from([0xff, 0xd9])]);
}

let w, browser;
const posts = {};
let sized, bare;

async function api(method, path, { body, raw } = {}) {
  const headers = { origin: w.url, cookie: `${COOKIE}=${session}` };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(w.url + path, { method, headers, body: body === undefined ? raw : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, text, json: text ? JSON.parse(text) : null };
}
async function upload(name, width, height) {
  const q = new URLSearchParams({ name, mime: "image/jpeg", width, height });
  const r = await api("POST", `/api/v1/media?${q}`, { raw: jpeg(width, height) });
  assert.equal(r.status, 201, r.text);
  return r.json.id;
}
async function addVariant(id, bytes, mime, width, height) {
  const q = new URLSearchParams({ mime, width, height, sha256: sha256hex(bytes) });
  const r = await api("POST", `/api/v1/media/${id}/variants?${q}`, { raw: bytes });
  assert.equal(r.status, 201, r.text);
}
async function setCover(slug, cover_media_id) {
  const p = posts[slug];
  const r = await api("PATCH", `/api/v1/posts/${p.id}`, { body: { expected_version: p.version, cover_media_id } });
  assert.equal(r.status, 200, r.text);
  p.version = r.json.version;
}

// Newest first: c (a cover with sizes), b (none), a (a cover without sizes). Two per page, so
// page 2 holds a; the tag, series and year pages hold all three.
const PAGES = ["/", "/page/2", "/tag/fruit", "/series/orchard", "/archive/2025"];

before(async () => {
  w = await startWorker({
    seedSql: [
      `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
      `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES
        (${sq(sha256hex(session))}, 1, ${T}, ${T + 29 * DAY});`,
    ].join("\n"),
  });
  const put = async (path, value) => {
    const r = await api("PUT", path, { body: { value } });
    assert.ok(r.status < 300, `${path}: ${r.status} ${r.text}`);
  };
  await put("/api/v1/themes/spring/options/list_images", true);
  await put("/api/v1/settings/site_per_page", 2);
  sized = await upload("Cover.jpg", 1600, 1200);
  await addVariant(sized, fixture("variant-480.avif"), "image/avif", 480, 360);
  await addVariant(sized, fixture("variant-480.webp"), "image/webp", 480, 360);
  bare = await upload("Bare.jpg", 800, 600);
  const tag = (await api("POST", "/api/v1/tags", { body: { slug: "fruit", name: "Fruit" } })).json;
  const series = (await api("POST", "/api/v1/series", { body: { slug: "orchard", title: "Orchard", description: "" } })).json;
  for (const [i, [slug, cover]] of [["a", bare], ["b", null], ["c", sized]].entries()) {
    const r = await api("POST", "/api/v1/posts", {
      body: {
        lang: "en", slug, title: `Post ${slug}`, markdown: "Words.", status: "published",
        published_at: Date.UTC(2025, 2, 1 + i, 12), tags: [tag.id], series_id: series.id, series_position: i + 1,
        cover_media_id: cover,
      },
    });
    assert.equal(r.status, 201, r.text);
    posts[slug] = { id: r.json.id, version: r.json.version };
  }
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

/** The last `x-plumblog-cache` answer (hit or miss) per list page `rows` read. */
const served = {};

/** Each row of a list page: its slug and the markup of its picture ("" without one). */
async function rows(path) {
  const res = await fetch(w.url + path);
  assert.equal(res.status, 200, path);
  served[path] = res.headers.get("x-plumblog-cache");
  const html = await res.text();
  return [...html.matchAll(/<a class="entry[^"]*" href="\/([a-z]+)"[\s\S]*?<\/a>/g)].map((m) => ({
    slug: m[1],
    thumb: m[0].match(/<span class="thumb">[\s\S]*?<\/span>/)?.[0] ?? "",
  }));
}

test("every list page shows each post's cover, sized like the post page's, eager only first", async () => {
  for (const path of PAGES) {
    const list = await rows(path);
    assert.ok(list.length > 0, path);
    for (const [i, { slug, thumb }] of list.entries()) {
      const where = `${path} ${slug}`;
      if (slug === "b") {
        assert.equal(thumb, "", `${where}: no cover, no picture`);
        continue;
      }
      assert.match(thumb, /<img src="\/media\/\d+\/[^"]+"[^>]* width="\d+" height="\d+" alt="" /, where);
      assert.match(thumb, new RegExp(`loading="${i === 0 ? "eager" : "lazy"}"`), `${where}: row ${i}`);
      if (slug === "c") {
        assert.match(thumb, /<picture><source type="image\/avif" srcset="\/media\/\d+\/[^"]+ 480w" sizes="\(max-width: 34rem\) 4\.5rem, 6rem">/, where);
        assert.match(thumb, /<source type="image\/webp" srcset="[^"]+ 480w" sizes="[^"]+">/, where);
      } else {
        assert.ok(!thumb.includes("<picture"), `${where}: no sizes, a plain img`);
        assert.ok(thumb.includes(`src="/media/${bare}/bare.jpg" width="800" height="600"`), `${where}: ${thumb}`);
      }
    }
  }
  assert.deepEqual((await rows("/")).map((r) => r.slug), ["c", "b"]);
  assert.deepEqual((await rows("/page/2")).map((r) => r.slug), ["a"]);
});

test("a changed, resized or removed cover shows on every cached list page; one in use is not deleted", async () => {
  // The cover id each post shows, the same on every list page that holds it.
  const covers = async () => {
    const seen = {};
    for (const path of PAGES) {
      for (const r of await rows(path)) (seen[r.slug] ??= new Set()).add(r.thumb.match(/\/media\/(\d+)\//)?.[1] ?? "none");
    }
    return Object.fromEntries(Object.entries(seen).map(([k, v]) => [k, [...v].join(",")]));
  };
  assert.deepEqual(await covers(), { a: String(bare), b: "none", c: String(sized) });
  // Every page comes from the cache now (the write runs after the response, so poll), and
  // after a cover change the next view of each is a miss showing the new cover: invalidation,
  // not a first render.
  for (const path of PAGES) {
    for (let i = 0; i < 30 && served[path] !== "hit"; i++) {
      await new Promise((r) => setTimeout(r, 100));
      await rows(path);
    }
    assert.equal(served[path], "hit", `${path} never came from cache`);
  }
  await setCover("a", sized);
  assert.deepEqual(await covers(), { a: String(sized), b: "none", c: String(sized) });
  for (const path of PAGES) assert.equal(served[path], "miss", `${path}: the first view after a cover change`);
  await setCover("b", bare);
  assert.deepEqual(await covers(), { a: String(sized), b: String(bare), c: String(sized) });
  // New sizes for a cover in use bump the content version: b's image becomes a picture.
  await addVariant(bare, fixture("variant-480.webp"), "image/webp", 480, 360);
  for (const path of PAGES) {
    const b = (await rows(path)).find((r) => r.slug === "b");
    if (b) assert.match(b.thumb, /<picture><source type="image\/webp"/, path);
  }
  const refused = await api("DELETE", `/api/v1/media/${bare}`);
  assert.equal(refused.status, 409, refused.text);
  assert.equal(refused.json.error, "store.conflict", refused.text);
  // The in-use refusal names the posts that use it: here b alone.
  assert.deepEqual(refused.json.posts, [posts.b.id], refused.text);
  await setCover("b", null);
  assert.deepEqual(await covers(), { a: String(sized), b: "none", c: String(sized) });
  assert.equal((await api("DELETE", `/api/v1/media/${bare}`)).status, 204);
  assert.deepEqual(await covers(), { a: String(sized), b: "none", c: String(sized) });
});

test("a list mixing posts with and without covers keeps rows in line and shifts nothing", async () => {
  // One page holds all three: a and c with a cover, b without.
  assert.equal((await api("PUT", "/api/v1/settings/site_per_page", { body: { value: 10 } })).status < 300, true);
  for (const [width, touch] of [[375, true], [1440, false]]) {
    const ctx = await browser.newContext({ viewport: { width, height: 900 }, ...(touch ? { isMobile: true, hasTouch: true } : {}) });
    await ctx.addInitScript(() => {
      window.__cls = 0;
      new PerformanceObserver((l) => {
        for (const e of l.getEntries()) if (!e.hadRecentInput) window.__cls += e.value;
      }).observe({ type: "layout-shift", buffered: true });
    });
    const page = await ctx.newPage();
    try {
      await page.goto(`${w.url}/tag/fruit`, { waitUntil: "networkidle" });
      await page.evaluate(() => document.fonts.ready);
      const m = await page.evaluate(() => {
        const box = (el) => { const r = el.getBoundingClientRect(); return [Math.round(r.width), Math.round(r.height)]; };
        return {
          cls: window.__cls,
          rows: [...document.querySelectorAll(".entry")].map((e) => {
            const t = e.querySelector(".thumb");
            return { title: e.querySelector(".entry-title").getBoundingClientRect().left, thumb: t && box(t), img: t && box(t.querySelector("img")) };
          }),
        };
      });
      assert.equal(m.rows.length, 3, `${width}`);
      assert.equal(m.cls, 0, `${width}: layout shift ${m.cls}`);
      const pics = m.rows.filter((r) => r.thumb);
      assert.equal(pics.length, 2, `${width}: two rows with a cover`);
      for (const r of pics) {
        assert.deepEqual(r.thumb, pics[0].thumb, `${width}: every picture box the same`);
        assert.deepEqual(r.img, r.thumb, `${width}: the image fills its box`);
      }
      for (const r of m.rows) assert.equal(r.title, m.rows[0].title, `${width}: titles start on one line`);
    } finally {
      await ctx.close();
    }
  }
});
