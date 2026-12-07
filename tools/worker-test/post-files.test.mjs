// Files and videos in a post (issue #286, decision 2026-12-07-media-files) against the real Worker,
// local D1 and R2: a link to a file and a video written as an image count as the post's media, the
// reader draws a link and a <video preload="none">, a draft leaks nothing, and a file in use cannot
// be deleted. With MEDIA_POSTS_SHOTS set, also screenshots of such a post.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { mkdirSync, readFileSync } from "node:fs";
import { after, before, describe, test } from "node:test";
import { chromium } from "playwright-core";

import { quietRoutes, startWorker } from "./harness.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const session = randomBytes(32).toString("base64url");
const SHOTS = process.env.MEDIA_POSTS_SHOTS;

const PDF = Buffer.concat([Buffer.from("%PDF-1.7\n"), randomBytes(2100)]);
const MP4 = readFileSync(new URL("./fixtures/clip.mp4", import.meta.url));

let w, browser;
before(async () => {
  w = await startWorker({
    seedSql: [
      `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
      `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(sha(session))}, 1, ${T}, ${T + 29 * DAY});`,
    ].join("\n"),
  });
  if (SHOTS) {
    mkdirSync(SHOTS, { recursive: true });
    browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
  }
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

async function api(method, path, { body, raw } = {}) {
  const headers = { origin: w.url, cookie: `${COOKIE}=${session}` };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(w.url + path, { method, headers, body: body === undefined ? raw : JSON.stringify(body) });
  const text = await res.text();
  let json = null;
  try {
    json = JSON.parse(text);
  } catch {}
  return { status: res.status, text, json };
}
async function upload(name, mime, bytes, alt = "") {
  const r = await api("POST", `/api/v1/media?${new URLSearchParams({ name, mime, ...(alt ? { alt } : {}) })}`, { raw: bytes });
  assert.equal(r.status, 201, r.text);
  return r.json;
}
const used = (post) => w.query(`SELECT media_id FROM post_media WHERE post_id = ${post} ORDER BY media_id`).map((r) => r.media_id);
const page = async (slug) => {
  const res = await fetch(`${w.url}/${slug}`);
  assert.equal(res.status, 200, slug);
  const html = await res.text();
  return html.slice(html.indexOf('<div class="prose"'), html.indexOf("</article>"));
};

describe("a post with a file link and a video", () => {
  let pdf, mp4, post;
  before(async () => {
    pdf = await upload("Guide.pdf", "application/pdf", PDF, "Setup guide");
    mp4 = await upload("clip.mp4", "video/mp4", MP4, "How it works");
    const md = `Read the [Setup guide (PDF, 2.1 kB)](${pdf.src}) first.\n\n![How it works](${mp4.src})\n\nAnd a [plain link to the video](${mp4.src}).\n`;
    const r = await api("POST", "/api/v1/posts", { body: { lang: "en", slug: "files-and-video", title: "Files and video", markdown: md } });
    assert.equal(r.status, 201, r.text);
    post = r.json;
  });

  test("a link and a video written as an image both count as the post's media", () => {
    assert.deepEqual(used(post.id), [pdf.id, mp4.id].sort((a, b) => a - b));
  });

  test("a draft leaks nothing: the files answer 404 to a stranger", async () => {
    assert.equal((await fetch(w.url + pdf.src)).status, 404);
    assert.equal((await fetch(w.url + mp4.src)).status, 404);
  });

  test("published, the reader gets a link and a player that loads nothing until played; the files are public", async () => {
    const r = await api("PATCH", `/api/v1/posts/${post.id}`, { body: { expected_version: post.version, status: "published" } });
    assert.equal(r.status, 200, r.text);
    const html = await page("files-and-video");
    // The file is an ordinary link: no request beyond the click, no player, no picture.
    assert.ok(html.includes(`<a href="${pdf.src}">Setup guide (PDF, 2.1 kB)</a>`), html);
    // The video is a player named by its description, never a picture or sized as one.
    assert.ok(html.includes(`<video src="${mp4.src}" aria-label="How it works" controls preload="none">`), html);
    assert.ok(!html.includes("<img") && !html.includes("<picture") && !html.includes("width="), html);
    // A plain link to the video stays a link.
    assert.ok(html.includes(`<a href="${mp4.src}">plain link to the video</a>`), html);
    assert.equal(html.match(/<video /g).length, 1);
    const file = await fetch(w.url + pdf.src);
    assert.equal(file.status, 200);
    assert.match(file.headers.get("content-disposition"), /^attachment/);
    const video = await fetch(w.url + mp4.src, { headers: { range: "bytes=0-9" } });
    assert.equal(video.status, 206);
    assert.equal(video.headers.get("content-disposition"), null);
  });

  test("a file or video in use cannot be deleted; an unused one can", async () => {
    for (const m of [pdf, mp4]) {
      const r = await api("DELETE", `/api/v1/media/${m.id}`);
      assert.equal(r.status, 409, r.text);
    }
    const lone = await upload("lone.pdf", "application/pdf", PDF);
    assert.equal((await api("DELETE", `/api/v1/media/${lone.id}`)).status, 204);
  });

  test("dropping the link from the text frees the file", async () => {
    const got = await api("GET", `/api/v1/posts/${post.id}`);
    const md = got.json.markdown.replace(/\[Setup guide[^\n]*first\.\n\n/, "");
    const r = await api("PATCH", `/api/v1/posts/${post.id}`, { body: { expected_version: got.json.version, markdown: md } });
    assert.equal(r.status, 200, r.text);
    assert.deepEqual(used(post.id), [mp4.id]);
    assert.equal((await fetch(w.url + pdf.src)).status, 404, "an unused file is private again");
  });
});

describe("a file name with Markdown characters", () => {
  test("the escaped link text reads as the name, not as emphasis or code", async () => {
    const pdf = await upload("Plain.pdf", "application/pdf", PDF);
    // What the editor writes for a file called my_file_v2*draft*.pdf (md-text.ts mdAlt).
    const r = await api("POST", "/api/v1/posts", { body: { lang: "en", slug: "odd-name", title: "Odd name", markdown: `[my\\_file\\_v2\\*draft\\*.pdf (PDF, 2 kB)](${pdf.src})`, status: "published" } });
    assert.equal(r.status, 201, r.text);
    const html = await page("odd-name");
    assert.ok(html.includes(`<a href="${pdf.src}">my_file_v2*draft*.pdf (PDF, 2 kB)</a>`), html);
    assert.ok(!html.includes("<em>") && !html.includes("<strong>"), html);
  });
});

describe("a link to media that is gone", () => {
  test("saves, edits and publishes; the link stays in the body and holds nothing", async () => {
    const gone = await upload("Old.pdf", "application/pdf", PDF);
    const r = await api("POST", "/api/v1/posts", { body: { lang: "en", slug: "dead-link", title: "Dead link", markdown: `[old](${gone.src}) and [typo](/media/987654/never.pdf)\n`, status: "published" } });
    assert.equal(r.status, 201, r.text);
    assert.deepEqual(used(r.json.id), [gone.id], "only the item that exists is recorded");
    // Remove the unused-by-anyone item the way an owner could before links held media (the row is gone, the link stays).
    w.exec(`DELETE FROM post_media WHERE media_id = ${gone.id}`);
    assert.equal((await api("DELETE", `/api/v1/media/${gone.id}`)).status, 204);
    const again = await api("PATCH", `/api/v1/posts/${r.json.id}`, { body: { expected_version: r.json.version, title: "Dead link, edited" } });
    assert.equal(again.status, 200, again.text);
    assert.deepEqual(used(r.json.id), []);
    const html = await page("dead-link");
    assert.ok(html.includes(`<a href="${gone.src}">old</a>`) && html.includes('<a href="/media/987654/never.pdf">typo</a>'), html);
    // An image to media that does not exist keeps today's rule: the save is refused.
    const bad = await api("POST", "/api/v1/posts", { body: { lang: "en", slug: "dead-image", title: "Dead image", markdown: "![x](/media/987655/never.png)" } });
    assert.equal(bad.status, 400, bad.text);
  });
});

describe("a video written as a plain picture of the wrong kind", () => {
  test("an image tag to a file (not a video) stays a broken-but-harmless image, never a player", async () => {
    const pdf = await upload("Other.pdf", "application/pdf", PDF);
    const r = await api("POST", "/api/v1/posts", { body: { lang: "en", slug: "pdf-as-image", title: "PDF as image", markdown: `![x](${pdf.src})`, status: "published" } });
    assert.equal(r.status, 201, r.text);
    const html = await page("pdf-as-image");
    assert.ok(!html.includes("<video"), html);
    assert.ok(!html.includes(" width="), "a file is never sized as a picture: " + html);
  });
});

if (SHOTS)
  describe("screenshots", () => {
    test("a post with a PDF link and a video", async () => {
      const pdf = await upload("Annual-report.pdf", "application/pdf", PDF, "Annual report");
      const mp4 = await upload("demo.mp4", "video/mp4", MP4, "A short demo");
      const md = `Everything we shipped this year is in the [Annual report (PDF, 2.1 kB)](${pdf.src}).\n\nA short demo of the new editor:\n\n![A short demo](${mp4.src})\n\nThat is all for now.\n`;
      const r = await api("POST", "/api/v1/posts", { body: { lang: "en", slug: "shots", title: "Year in review", markdown: md, status: "published" } });
      assert.equal(r.status, 201, r.text);
      for (const width of [375, 768, 1440])
        for (const scheme of ["light", "dark"]) {
          const context = await browser.newContext({ viewport: { width, height: 900 }, colorScheme: scheme });
          const p = await context.newPage();
          try {
            await p.goto(`${w.url}/shots`);
            await p.locator("video").waitFor();
            await p.waitForFunction(() => document.querySelector("video")?.readyState >= 0);
            await p.waitForTimeout(2500);
            await p.screenshot({ path: `${SHOTS}/post-${width}-${scheme}.png` });
          } finally {
            await context.close();
          }
        }
    });
  });
