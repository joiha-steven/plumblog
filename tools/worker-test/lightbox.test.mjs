// The lightbox plugin (plugins/lightbox) on the real Worker: a gallery post carries its marker and
// deferred script under the reader policy `script-src 'self'`, script and sheet are served as
// immutable assets, other pages get no marker; then in Chrome a click on a tile opens the viewer
// with no policy violation, at 320 px with 44 px buttons, and Esc hands focus back to the tile.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";

import { quietRoutes, startWorker } from "./harness.mjs";

const COOKIE = "__Host-plumblog_session";
const T = Date.now();
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const session = randomBytes(32).toString("base64url");

/** JPEG headers only: enough for the upload to know the picture's size. */
function jpeg(w, h) {
  const sof = Buffer.from([0xff, 0xc0, 0, 11, 8, h >> 8, h & 255, w >> 8, w & 255, 1, 1, 0x11, 0]);
  const app0 = Buffer.from([0xff, 0xe0, 0, 16, 0x4a, 0x46, 0x49, 0x46, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0]);
  return Buffer.concat([Buffer.from([0xff, 0xd8]), app0, sof, Buffer.from([0xff, 0xd9])]);
}

let w, browser, slug;
before(async () => {
  const seed = [
    `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
      (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
    `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES
      ('${sha256hex(session)}', 1, ${T}, ${T + 86_400_000});`,
  ].join("\n");
  w = await startWorker({ seedSql: seed });
  // On by default (migration 0055); switched on here too, so this file does not hang on that.
  assert.equal((await api("PUT", "/api/v1/plugins/lightbox", { body: { enabled: true } })).status, 204);
  const ids = [];
  for (let i = 0; i < 3; i++) {
    const q = new URLSearchParams({ name: `P${i}.jpg`, mime: "image/jpeg", width: 1600, height: 1200 });
    const r = await api("POST", `/api/v1/media?${q}`, { raw: jpeg(1600, 1200) });
    assert.equal(r.status, 201, r.text);
    ids.push(r.json.id);
  }
  const markdown = ids.map((id, i) => `![Picture ${i}](/media/${id}/p${i}.jpg)`).join("\n");
  const r = await api("POST", "/api/v1/posts", { body: { lang: "en", slug: "pictures", title: "Pictures", markdown, status: "published" } });
  assert.equal(r.status, 201, r.text);
  slug = "pictures";
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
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
  return { status: res.status, text, json: text ? JSON.parse(text) : null };
}

test("a gallery post carries the marker and the deferred script; the policy allows it", async () => {
  const res = await fetch(`${w.url}/${slug}`);
  assert.equal(res.status, 200);
  const csp = res.headers.get("content-security-policy");
  // The theme's own inline scripts are allowed by hash; nothing else is added for the plugin.
  const scripts = csp.match(/script-src ([^;]*)/)[1].split(" ");
  assert.deepEqual(scripts.filter((s) => !s.startsWith("'sha256-")), ["'self'", "'inline-speculation-rules'"], csp);
  const html = await res.text();
  assert.match(html, /<div hidden data-lightbox data-t-label="Picture viewer" data-t-close="Close"/);
  const src = html.match(/<script src="(\/plugin\/lightbox\/[0-9a-f]{16}\/lightbox\.js)" defer><\/script>/)?.[1];
  assert.ok(src, "the script loads deferred from this site");
  for (const path of [src, src.replace(/js$/, "css")]) {
    const a = await fetch(w.url + path);
    assert.equal(a.status, 200, path);
    assert.equal(a.headers.get("cache-control"), "public, max-age=31536000, immutable", path);
    assert.ok((await a.text()).includes(path.endsWith("css") ? "dialog.lb" : "showModal"), path);
  }
  const home = await (await fetch(`${w.url}/`)).text();
  assert.doesNotMatch(home, /data-lightbox/, "no marker off post pages");
  assert.doesNotMatch(home, /dialog\.lb/, "the viewer's sheet is never inlined");
});

test("in Chrome at 320 px a click on a tile opens the viewer, a missing file says so, and Esc returns focus", async () => {
  const context = await browser.newContext({ viewport: { width: 320, height: 640 }, hasTouch: true });
  await context.addInitScript(() => {
    window.__csp = [];
    document.addEventListener("securitypolicyviolation", (e) => window.__csp.push(`${e.violatedDirective} ${e.blockedURI}`));
  });
  const page = await context.newPage();
  // The third picture's file is gone (deleted from R2, say).
  await page.route("**/p2.jpg", (r) => r.fulfill({ status: 404, body: "" }));
  try {
    await page.goto(`${w.url}/${slug}`, { waitUntil: "load" });
    await page.locator(".gallery a").nth(1).click();
    await page.waitForSelector("dialog.lb[open]");
    const state = await page.evaluate(() => {
      const d = document.querySelector("dialog.lb");
      const r = d.getBoundingClientRect();
      const buttons = [...d.querySelectorAll("button:not([hidden])")].map((b) => b.getBoundingClientRect());
      return {
        box: [r.width, r.height],
        position: getComputedStyle(d).position,
        count: d.querySelector(".lb-count").textContent,
        focus: document.activeElement.className,
        small: buttons.filter((b) => b.width < 44 || b.height < 44).length,
        buttons: buttons.length,
        scroll: getComputedStyle(document.documentElement).overflow,
      };
    });
    // 320 wide on CI too, where Chrome draws a classic scrollbar: its gutter is kept, and the viewer covers it.
    assert.deepEqual(state, { box: [320, 640], position: "fixed", count: "2 / 3", focus: "lb-close", small: 0, buttons: 3, scroll: "hidden" });
    await page.keyboard.press("ArrowRight");
    assert.equal(await page.textContent(".lb-count"), "3 / 3");
    await page.waitForSelector("dialog.lb .lb-err:not([hidden])");
    const err = await page.evaluate(() => {
      const a = document.querySelector(".lb-err a");
      return { text: document.querySelector(".lb-err").textContent, href: a.getAttribute("href"), tall: a.getBoundingClientRect().height >= 44 };
    });
    assert.deepEqual(err, { text: "This picture didn't load. Open the picture file", href: `${w.url}${await page.locator(".gallery a").nth(2).getAttribute("href")}`, tall: true });
    await page.keyboard.press("Escape");
    await page.waitForSelector("dialog.lb:not([open])", { state: "attached" });
    // The dialog first gives focus back to the tile that opened it; the close event, a task
    // later, moves it to the picture last shown.
    const last = await page.locator(".gallery a").nth(2).getAttribute("href");
    await page.waitForFunction((h) => document.activeElement.getAttribute("href") === h, last, { timeout: 5000 });
    assert.deepEqual(await page.evaluate(() => window.__csp), [], "no policy violation");
  } finally {
    await context.close();
  }
});

test("in Chrome a tap before the viewer's sheet arrives opens the file; once it has, the viewer", async () => {
  const context = await browser.newContext({ viewport: { width: 375, height: 700 } });
  const page = await context.newPage();
  let release;
  const held = new Promise((r) => (release = r));
  await page.route("**/lightbox.css", async (r) => {
    await held;
    await r.continue();
  });
  try {
    // A slow network: the page is up, the sheet is still on its way.
    await page.goto(`${w.url}/${slug}`, { waitUntil: "domcontentloaded" });
    await page.waitForFunction(() => document.querySelector('link[href$="lightbox.css"]'));
    const file = await page.locator(".gallery a").first().getAttribute("href");
    await Promise.all([page.waitForURL((u) => u.pathname === file), page.locator(".gallery a").first().click()]);
    assert.equal(new URL(page.url()).pathname, file, "the tap opened the file, it was not swallowed");
    release();
    await page.goBack({ waitUntil: "load" });
    await page.waitForFunction(() => [...document.styleSheets].some((s) => s.href?.endsWith("lightbox.css")));
    await page.locator(".gallery a").first().click();
    await page.waitForSelector("dialog.lb[open]");
    assert.equal(await page.evaluate(() => getComputedStyle(document.querySelector("dialog.lb")).position), "fixed", "styled when shown");
  } finally {
    release();
    await context.close();
  }
});
