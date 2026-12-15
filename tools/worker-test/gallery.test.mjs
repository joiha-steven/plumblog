// The picture grid (#940) on a post page against the real Worker: pictures on consecutive lines
// become one list of linked tiles with their sizes known (no layout shift) and the small `sizes`,
// a blank line keeps them stacked, and the page carries the gallery sheet.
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

describe("a picture grid on a post page", () => {
  test("17 pictures on consecutive lines are one list of sized tiles that open the original", async () => {
    const ids = [];
    for (let i = 0; i < 17; i++) ids.push(await upload(`Pic${i}.jpg`, 1600, 1200));
    await addVariant(ids[0], AVIF480, "image/avif", 480, 360);
    const md = ids.map((id, i) => `![Picture ${i}](/media/${id}/pic${i}.jpg)`).join("\n");
    const html = body(await page(await publish(md)));
    assert.equal(html.match(/<ul class="gallery">/g).length, 1, html);
    assert.equal(html.match(/<li><a href="\/media\/\d+\/pic\d+\.jpg">/g).length, 17, html);
    assert.ok(!html.includes("<figure"), "no stacked figures");
    for (let i = 0; i < 17; i++) {
      assert.ok(html.includes(`<img src="/media/${ids[i]}/pic${i}.jpg" alt="Picture ${i}" width="1600" height="1200"`), `tile ${i}`);
    }
    // A tile is about a third of the column, so the browser never fetches the full-column size.
    assert.match(html, /<source type="image\/avif" srcset="[^"]+" sizes="\(min-width: 42rem\) 13rem, \(min-width: 32rem\) 33vw, 50vw">/);
    assert.ok(!html.includes("38rem"), "no column-wide sizes in a grid");
    // The original opens without script.
    assert.equal((await fetch(`${w.url}/media/${ids[3]}/pic3.jpg`)).status, 200);
    const css = await (await fetch(`${w.url}/`)).text();
    assert.ok(css.includes("ul.gallery[class]"), "the gallery sheet is inlined");
  });

  test("a blank line keeps pictures stacked", async () => {
    const a = await upload("A.jpg", 800, 600);
    const b = await upload("B.jpg", 800, 600);
    const html = body(await page(await publish(`![A](/media/${a}/a.jpg)\n\n![B](/media/${b}/b.jpg)`)));
    assert.equal(html.match(/<figure>/g).length, 2, html);
    assert.ok(!html.includes("gallery"));
  });
});
