// The public site reads the store (issue #76): what the owner saves through /api/v1 shows up
// on the reader pages, drafts and scheduled posts do not, languages live under their own
// prefix, and an empty site renders with defaults. Runs against an empty database: no seed.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { deflateSync } from "node:zlib";
import { after, before, test } from "node:test";
import { startWorker } from "./harness.mjs";

const T = Date.now();
const COVER_VARIANTS = JSON.stringify([
  { key: "media/1/cover-480.webp", width: 480, height: 240, bytes: 1, mime: "image/webp" },
  { key: "media/1/cover-960.webp", width: 960, height: 480, bytes: 1, mime: "image/webp" },
  { key: "media/1/cover-1600.webp", width: 1600, height: 800, bytes: 1, mime: "image/webp" },
  { key: "media/1/cover-960.avif", width: 960, height: 480, bytes: 1, mime: "image/avif" },
]);
const DAY = 86_400_000;
/** A list row's language chips: links to the post's translations, outside the row itself. */
const CHIPS = /<p class="lang-chips">[\s\S]*?<\/p>/g;
/** A page's body without its language chips, for "this list has no such post" checks. */
const rows = async (path) => (await text(path)).body.replace(CHIPS, "");
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const hash = createHash("sha256").update(TOKEN).digest("hex");

let worker;
let hello;
before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T});
      INSERT INTO media (id, r2_key, mime, bytes, width, height, alt, variants_json, uploaded_by, created_at) VALUES (1, 'media/1/cover.png', 'image/png', 100, 3000, 1500, 'A "plum" tree', '${COVER_VARIANTS}', 1, ${T});`,
  });
});
after(async () => {
  await worker?.stop();
});

const get = (path) => fetch(`${worker.url}${path}`, { redirect: "manual" });
const text = async (path) => {
  const res = await get(path);
  return { status: res.status, body: await res.text(), location: res.headers.get("location") };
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
  const r = await api("POST", "/posts", { markdown: "Some **words** here.", ...post });
  assert.equal(r.status, 201, r.raw);
  return r.json;
};

test("an empty site renders with defaults, never a 500", async () => {
  const home = await text("/");
  assert.equal(home.status, 200, home.body);
  assert.match(home.body, /<title>Untitled site<\/title>/);
  for (const path of ["/feed.xml", "/rss.xml", "/feed.json", "/sitemap.xml", "/llms.txt", "/robots.txt"]) {
    assert.equal((await text(path)).status, 200, path);
  }
  assert.doesNotMatch((await text("/feed.xml")).body, /<entry>/);
  // The site's own setting writes date the feeds; the sitemap states no date it does not have.
  for (const path of ["/feed.xml", "/rss.xml", "/feed.json", "/sitemap.xml"]) {
    assert.doesNotMatch((await text(path)).body, /1970/, path);
  }
  assert.doesNotMatch((await text("/sitemap.xml")).body, /<lastmod>/);
  for (const path of ["/nothing", "/page/2", "/tag/none", "/archive/2025", "/vi/nothing"]) {
    assert.equal((await text(path)).status, 404, path);
  }
});

test("site settings go through the settings API and show on the pages", async () => {
  for (const [key, value] of [
    ["site_title", "My Blog"],
    ["site_description", "Notes."],
    ["site_lang", "en"],
    ["site_languages", ["en", "vi"]],
    ["multilang", "by_lang"],
    ["site_per_page", 10],
  ]) {
    const r = await api("PUT", `/settings/${key}`, { value });
    assert.equal(r.status, 204, `${key}: ${r.raw}`);
  }
  const home = await text("/");
  assert.match(home.body, /<title>My Blog<\/title>/);
});

test("published posts appear everywhere; drafts and scheduled posts do not", async () => {
  hello = await create({ lang: "en", slug: "hello-world", title: "Hello world", status: "published" });
  await create({ lang: "en", slug: "just-a-draft", title: "Just a draft", status: "draft", published_at: null });
  await create({ lang: "en", slug: "later-on", title: "Later on", status: "scheduled", published_at: T + DAY });

  const home = await text("/");
  assert.match(home.body, /href="\/hello-world"/);
  assert.equal((await text("/hello-world")).status, 200);
  assert.match((await text("/feed.xml")).body, /hello-world/);
  assert.match((await text("/sitemap.xml")).body, /<loc>https:\/\/blog\.test\/hello-world<\/loc>/);

  for (const slug of ["just-a-draft", "later-on"]) {
    assert.equal((await text(`/${slug}`)).status, 404, slug);
    assert.doesNotMatch(home.body, new RegExp(slug));
    for (const path of ["/feed.xml", "/sitemap.xml", "/llms.txt"]) {
      assert.doesNotMatch((await text(path)).body, new RegExp(slug), `${slug} in ${path}`);
    }
  }
});

test("published with a future date is refused, and reserved slugs are not for the default language", async () => {
  const future = await api("POST", "/posts", { lang: "en", slug: "too-early", title: "T", markdown: "x", status: "published", published_at: T + DAY });
  assert.equal(future.status, 400, future.raw);
  assert.deepEqual(future.json, { error: "post.published_in_future", field: "published_at" });
  for (const slug of ["page", "tag", "series", "author", "archive", "search", "theme", "plugin", "media", "admin", "api", "healthz"]) {
    const r = await api("POST", "/posts", { lang: "en", slug, title: "T", markdown: "x", status: "draft" });
    assert.deepEqual(r.json, { error: "input.invalid", field: "slug" }, slug);
  }
  // `search` is refused in every language: /<lang>/search is that language's search page.
  const viSearch = await api("POST", "/posts", { lang: "vi", slug: "search", title: "T", markdown: "x", status: "draft" });
  assert.equal(viSearch.status, 400, viSearch.raw);
  assert.deepEqual(viSearch.json, { error: "input.invalid", field: "slug" });
  // Another language lives under /<lang>/, where the other words are free.
  const vi = await api("POST", "/posts", { lang: "vi", slug: "page", title: "T", markdown: "x", status: "draft" });
  assert.equal(vi.status, 201, vi.raw);
});

test("another language lives under /<lang>/, with alternates both ways", async () => {
  const en = hello;
  await create({ lang: "vi", slug: "chao-the-gioi", title: "Chao the gioi", status: "published", translation_of: en.id });

  assert.equal((await text("/chao-the-gioi")).status, 404, "not at the root");
  const vi = await text("/vi/chao-the-gioi");
  assert.equal(vi.status, 200, vi.body);
  assert.match(vi.body, /<html lang="vi"/);
  assert.match(vi.body, /hreflang="en" href="https:\/\/blog\.test\/hello-world"/);
  const page = await text("/hello-world");
  assert.match(page.body, /hreflang="vi" href="https:\/\/blog\.test\/vi\/chao-the-gioi"/);
  assert.match(page.body, /hreflang="x-default" href="https:\/\/blog\.test\/hello-world"/);

  // The default language has one URL: its prefixed form redirects.
  const moved = await text("/en/hello-world");
  assert.equal(moved.status, 301);
  assert.match(moved.location, /^https?:\/\/[^/]+\/hello-world$/);
  // The original under another language's prefix is a 404, even when that language has a
  // translation (no not-translated page, no redirect).
  assert.equal((await text("/vi/hello-world")).status, 404);

  // The home page and /page/N list the default language only, like the feed; a row links its
  // translation only from its chips.
  assert.match((await text("/")).body, /<p class="lang-chips"><a href="\/vi\/chao-the-gioi" hreflang="vi">/);
  assert.doesNotMatch(await rows("/"), /chao-the-gioi/);
  assert.doesNotMatch(await rows("/nothing"), /chao-the-gioi/);
  assert.match((await text("/vi/feed.xml")).body, /chao-the-gioi/);
  assert.doesNotMatch((await text("/feed.xml")).body, /chao-the-gioi/);
  const map = (await text("/sitemap.xml")).body;
  assert.match(map, /<loc>https:\/\/blog\.test\/vi\/chao-the-gioi<\/loc>/);
  assert.match(map, /hreflang="vi"/);
});

test("each language has its own home, with its own feed links and hreflang", async () => {
  const vi = await text("/vi/");
  assert.equal(vi.status, 200, vi.body);
  assert.match(vi.body, /<html lang="vi"/);
  assert.match(vi.body, /href="\/vi\/chao-the-gioi"/);
  assert.doesNotMatch(vi.body.replace(CHIPS, ""), /hello-world/, "only vi posts (the original only from a chip)");
  assert.match(vi.body, /<link rel="canonical" href="https:\/\/blog\.test\/vi\/">/);
  assert.match(vi.body, /href="\/vi\/feed\.xml"/);
  assert.doesNotMatch(vi.body, /href="\/feed\.xml"/);
  assert.match(vi.body, /hreflang="en" href="https:\/\/blog\.test\/"/);
  assert.match(vi.body, /hreflang="vi" href="https:\/\/blog\.test\/vi\/"/);
  assert.match(vi.body, /hreflang="x-default" href="https:\/\/blog\.test\/"/);
  assert.match((await text("/")).body, /hreflang="vi" href="https:\/\/blog\.test\/vi\/"/);

  // One URL per page; unknown languages and pages past the end are 404.
  assert.equal((await text("/vi/page/1")).status, 301);
  assert.equal((await text("/vi/page/2")).status, 404);
  const en = await text("/en/");
  assert.equal(en.status, 301);
  assert.match(en.location, /^https?:\/\/[^/]+\/$/);
  assert.equal((await text("/xx/")).status, 404);
  assert.equal((await text("/fr/page/1")).status, 404, "not a language: no redirect into a 404");
  assert.match(vi.body, /class="site-name" href="\/vi\/"/);
  assert.match((await text("/sitemap.xml")).body, /<loc>https:\/\/blog\.test\/vi\/<\/loc>/);
});

test("pages past the end are 404 from the count, not errors", async () => {
  assert.equal((await text("/page/1")).status, 301);
  for (const path of ["/page/2", "/page/1001", "/page/999999", "/tag/none/page/2", "/archive/2026/page/1001"]) {
    assert.equal((await text(path)).status, 404, path);
  }
});

test("unpublishing makes the post a 404 and removes it from every listing", async () => {
  const en = hello;
  const r = await api("PATCH", `/posts/${en.id}`, { expected_version: en.version, status: "draft", published_at: null });
  assert.equal(r.status, 200, r.raw);
  assert.equal((await text("/hello-world")).status, 404);
  assert.doesNotMatch((await text("/")).body, /hello-world/);
  assert.doesNotMatch((await text("/feed.xml")).body, /hello-world/);
  assert.doesNotMatch((await text("/sitemap.xml")).body, /hello-world/);
});

test("a cover is the social card: absolute og:image and twitter:image with real size and alt", async () => {
  await create({ lang: "en", slug: "with-cover", title: "With cover", status: "published", cover_media_id: 1 });
  await create({ lang: "en", slug: "without-cover", title: "Without cover", status: "published" });
  // Widest WebP up to 1600 px.
  const img = "https://blog.test/media/1/cover-1600.webp";
  const { body } = await text("/with-cover");
  for (const tag of [
    `<meta property="og:image" content="${img}">`,
    '<meta property="og:image:width" content="1600">',
    '<meta property="og:image:height" content="800">',
    '<meta property="og:image:alt" content="A &quot;plum&quot; tree">',
    '<meta name="twitter:card" content="summary_large_image">',
    `<meta name="twitter:image" content="${img}">`,
    '<meta name="twitter:image:alt" content="A &quot;plum&quot; tree">',
    `"image":["${img}"]`,
  ]) {
    assert.ok(body.includes(tag), `missing ${tag}`);
  }
  const plain = (await text("/without-cover")).body;
  assert.doesNotMatch(plain, /og:image|twitter:image/);
  assert.match(plain, /<meta name="twitter:card" content="summary">/);
});

// A PNG header of 1600x1200 (the fixture size's aspect) over a tiny body; no binary fixture is added.
const crcTable = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});
const crc32 = (buf) => {
  let c = 0xffffffff;
  for (const b of buf) c = crcTable[(c ^ b) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
};
const be32 = (n) => Buffer.from([n >>> 24, (n >>> 16) & 255, (n >>> 8) & 255, n & 255]);
const pngChunk = (type, data) => {
  const td = Buffer.concat([Buffer.from(type), data]);
  return Buffer.concat([be32(data.length), td, be32(crc32(td))]);
};
const PNG = Buffer.concat([
  Buffer.from("\x89PNG\r\n\x1a\n", "latin1"),
  pngChunk("IHDR", Buffer.concat([be32(1600), be32(1200), Buffer.from([8, 6, 0, 0, 0])])),
  pngChunk("IDAT", deflateSync(Buffer.from([0, 1, 2, 3, 255]))),
  pngChunk("IEND", Buffer.alloc(0)),
]);

test("the og:image URL of an uploaded cover is served: 200, image/webp, the stored bytes", async () => {
  const headers = { authorization: `Bearer ${TOKEN}`, origin: worker.url, "content-type": "application/octet-stream" };
  const up = await fetch(`${worker.url}/api/v1/media?${new URLSearchParams({ name: "real.png", mime: "image/png", width: 1600, height: 1200 })}`, {
    method: "POST",
    headers,
    body: PNG,
  });
  assert.equal(up.status, 201, await up.clone().text());
  const { id } = await up.json();
  const webp = readFileSync(new URL("./fixtures/variant-480.webp", import.meta.url));
  const q = new URLSearchParams({ mime: "image/webp", width: 480, height: 360, sha256: createHash("sha256").update(webp).digest("hex") });
  const v = await fetch(`${worker.url}/api/v1/media/${id}/variants?${q}`, { method: "POST", headers, body: webp });
  assert.equal(v.status, 201, await v.clone().text());
  await create({ lang: "en", slug: "real-cover", title: "Real cover", status: "published", cover_media_id: id });

  const { body } = await text("/real-cover");
  const url = body.match(/<meta property="og:image" content="([^"]+)">/)?.[1];
  assert.ok(url?.startsWith(`https://blog.test/media/${id}/`), url);
  assert.match(body, /<meta property="og:image:width" content="480">/);
  assert.match(body, /<meta property="og:image:height" content="360">/);
  // The origin is a made-up host; the path is what this Worker serves.
  const res = await get(new URL(url).pathname);
  assert.equal(res.status, 200);
  assert.equal(res.headers.get("content-type"), "image/webp");
  assert.deepEqual(Buffer.from(await res.arrayBuffer()), webp);
});
