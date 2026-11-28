// Body images and the cover on a post page (issues #13, #133) against the real Worker with local D1 and R2:
// every image is sized, and one whose item has stored sizes is a <picture> whose srcset URLs all
// answer 200. The rewrite is made when the page is rendered, so sizes added after publishing
// show up (they bump the content version).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { after, before, describe, test } from "node:test";

import { startWorker } from "./harness.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const session = randomBytes(32).toString("base64url");

const fixture = (name) => readFileSync(new URL(`./fixtures/${name}`, import.meta.url));
const AVIF480 = fixture("variant-480.avif");
const WEBP480 = fixture("variant-480.webp");
const AVIF960 = fixture("variant-960.avif");

/** JPEG headers only: the original the sizes are made from. */
function jpeg(w, h) {
  const sof = Buffer.from([0xff, 0xc0, 0, 11, 8, h >> 8, h & 255, w >> 8, w & 255, 1, 1, 0x11, 0]);
  const app0 = Buffer.from([0xff, 0xe0, 0, 16, 0x4a, 0x46, 0x49, 0x46, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0]);
  return Buffer.concat([Buffer.from([0xff, 0xd8]), app0, sof, Buffer.from([0xff, 0xd9])]);
}

let w;
before(async () => {
  const seed = [
    `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
      (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
    `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES
      (${sq(sha256hex(session))}, 1, ${T}, ${T + 29 * DAY});`,
  ].join("\n");
  w = await startWorker({ seedSql: seed });
});

after(async () => {
  await w?.stop();
});

async function api(method, path, { body, raw } = {}) {
  const headers = { origin: w.url, cookie: `${COOKIE}=${session}` };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(w.url + path, { method, headers, body: body === undefined ? raw : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, text, json: text ? JSON.parse(text) : null };
}

let n = 0;
async function upload(name, width, height) {
  const q = new URLSearchParams({ name, mime: "image/jpeg", width, height });
  const r = await api("POST", `/api/v1/media?${q}`, { raw: jpeg(width, height) });
  assert.equal(r.status, 201, r.text);
  return r.json.id;
}
const addVariant = async (id, bytes, mime, width, height) => {
  const q = new URLSearchParams({ mime, width, height, sha256: sha256hex(bytes) });
  const r = await api("POST", `/api/v1/media/${id}/variants?${q}`, { raw: bytes });
  assert.equal(r.status, 201, r.text);
};
const publish = async (markdown, cover_media_id) => {
  const slug = `pictures-${++n}`;
  const r = await api("POST", "/api/v1/posts", { body: { lang: "en", slug, title: "Pictures", markdown, status: "published", cover_media_id } });
  assert.equal(r.status, 201, r.text);
  return slug;
};
const page = async (slug) => {
  const res = await fetch(`${w.url}/${slug}`);
  assert.equal(res.status, 200);
  return res.text();
};
const body = (html) => html.slice(html.indexOf('<div class="prose"'), html.indexOf("</article>"));

describe("body images on a post page", () => {
  test("an item with sizes is a picture, its srcset URLs answer 200, and the img is sized", async () => {
    const id = await upload("Heron.jpg", 1600, 1200);
    await addVariant(id, AVIF480, "image/avif", 480, 360);
    await addVariant(id, AVIF960, "image/avif", 960, 720);
    await addVariant(id, WEBP480, "image/webp", 480, 360);
    const slug = await publish(`![A heron](/media/${id}/heron.jpg "Waiting")`);
    const html = body(await page(slug));
    assert.match(html, /<figure><picture><source type="image\/avif" srcset="[^"]+" sizes="\(min-width: 42rem\) 38rem, calc\(100vw - 2rem\)">/);
    assert.match(html, /<source type="image\/webp" srcset="[^"]+" sizes="/);
    assert.ok(html.includes(`<img src="/media/${id}/heron.jpg" alt="A heron" width="1600" height="1200" decoding="async"></picture><figcaption>Waiting</figcaption>`), html);
    const urls = [...html.matchAll(/srcset="([^"]+)"/g)].flatMap((m) => m[1].split(", ").map((c) => c.split(" ")[0]));
    assert.equal(urls.length, 3);
    assert.ok(html.includes("480w, ") && html.includes("960w"), html);
    for (const u of urls) {
      const res = await fetch(w.url + u);
      assert.equal(res.status, 200, u);
      assert.match(res.headers.get("content-type"), /^image\/(avif|webp)$/);
    }
  });

  test("an item without sizes is a sized img and no picture; later images are lazy, the first is not", async () => {
    const a = await upload("Plain.jpg", 800, 600);
    const b = await upload("Other.jpg", 640, 480);
    const slug = await publish(`![One](/media/${a}/plain.jpg)\n\ntext\n\n![Two](/media/${b}/other.jpg)`);
    const html = body(await page(slug));
    assert.ok(!html.includes("<picture"), html);
    assert.ok(html.includes(`<img src="/media/${a}/plain.jpg" alt="One" width="800" height="600" decoding="async">`), html);
    assert.ok(html.includes(`<img src="/media/${b}/other.jpg" alt="Two" width="640" height="480" loading="lazy" decoding="async">`), html);
  });

  test("sizes added after publishing show on the next view; a foreign image is left alone", async () => {
    const id = await upload("Late.jpg", 1200, 900);
    const slug = await publish(`![Late](/media/${id}/late.jpg)\n\n![Far](https://example.com/far.jpg)`);
    assert.ok(!(await page(slug)).includes("<picture"));
    await addVariant(id, AVIF480, "image/avif", 480, 360);
    const html = body(await page(slug));
    assert.match(html, /<picture><source type="image\/avif" srcset="\/media\/\d+\/late-480-[0-9a-f]{64}\.avif 480w"/);
    assert.ok(html.includes('<img src="https://example.com/far.jpg" alt="Far" loading="lazy" decoding="async">'), html);
  });
});

describe("the cover of a post page", () => {
  test("a cover with sizes is a picture with a preload, every URL answers 200", async () => {
    const id = await upload("Cover.jpg", 1600, 1200);
    await addVariant(id, AVIF480, "image/avif", 480, 360);
    await addVariant(id, AVIF960, "image/avif", 960, 720);
    await addVariant(id, WEBP480, "image/webp", 480, 360);
    const slug = await publish("Text only.", id);
    const html = await page(slug);
    const fig = html.slice(html.indexOf('<figure class="cover">'), html.indexOf("</figure>"));
    assert.match(fig, /<picture><source type="image\/avif" srcset="[^"]+" sizes="[^"]+"><source type="image\/webp" srcset="[^"]+" sizes="[^"]+">/);
    // The img is the card file: the widest WebP up to 1600 px, here the 480 one, sized as stored.
    assert.match(fig, /<img src="\/media\/\d+\/cover-480-[0-9a-f]{64}\.webp" width="480" height="360"/);
    const link = html.match(/<link rel="preload" as="image" type="image\/avif" imagesrcset="([^"]+)"/);
    assert.ok(link, "preload link with imagesrcset");
    const urls = [...fig.matchAll(/srcset="([^"]+)"/g)].flatMap((m) => m[1].split(", ").map((c) => c.split(" ")[0]));
    assert.equal(urls.length, 3);
    assert.equal(link[1].split(", ").length, 2);
    for (const u of urls) assert.equal((await fetch(w.url + u)).status, 200, u);
  });

  test("a cover without sizes is a plain img", async () => {
    const id = await upload("Bare.jpg", 800, 600);
    const html = await page(await publish("Text only.", id));
    assert.ok(!html.includes("<picture"), "no picture");
    assert.ok(html.includes(`<link rel="preload" as="image" href="/media/${id}/bare.jpg"`), html);
  });
});
