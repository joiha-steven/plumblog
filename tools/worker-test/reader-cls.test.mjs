// Cold-load layout shift of the reader pages: a first visit (no cache), with the fonts arriving
// after the first paint (FONT_DELAY) or not delayed at all, on the pages a visitor lands on, at
// the three widths. The threshold is 0: a late face must be skipped, never swapped in, and the
// frame must be known at the first paint (issue #317).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";

import { quietRoutes, startWorker } from "./harness.mjs";

const T = Date.now();
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const hash = createHash("sha256").update(TOKEN).digest("hex");
const sha256hex = (b) => createHash("sha256").update(b).digest("hex");
const WEBP = readFileSync(new URL("./fixtures/variant-480.webp", import.meta.url));

let worker, browser;
async function api(method, path, body, raw) {
  const res = await fetch(`${worker.url}/api/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${TOKEN}`, origin: worker.url, ...(raw ? {} : { "content-type": "application/json" }) },
    body: raw ?? JSON.stringify(body),
  });
  const text = await res.text();
  assert.ok(res.ok, `${method} ${path}: ${res.status} ${text}`);
  return text ? JSON.parse(text) : null;
}

async function cover(name) {
  const sof = Buffer.from([0xff, 0xc0, 0, 11, 8, 360 >> 8, 360 & 255, 480 >> 8, 480 & 255, 1, 1, 0x11, 0]);
  const jpeg = Buffer.concat([Buffer.from([0xff, 0xd8, 0xff, 0xe0, 0, 16, 0x4a, 0x46, 0x49, 0x46, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0]), sof, Buffer.from([0xff, 0xd9])]);
  const m = await api("POST", `/media?${new URLSearchParams({ name, mime: "image/jpeg", width: 480, height: 360 })}`, null, jpeg);
  await api("POST", `/media/${m.id}/variants?${new URLSearchParams({ mime: "image/webp", width: 480, height: 360, sha256: sha256hex(WEBP) })}`, null, WEBP);
  return m.id;
}

before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);`,
  });
  for (const [k, v] of [["site_title", "Plum"], ["site_lang", "en"], ["site_languages", ["en", "vi"]], ["multilang", "by_lang"]]) await api("PUT", `/settings/${k}`, { value: v });
  const tag = await api("POST", "/tags", { slug: "notes", name: "Notes" });
  for (let i = 0; i < 4; i++) {
    await api("POST", "/posts", {
      lang: i === 3 ? "vi" : "en", slug: `p${i}`, status: "published", published_at: Date.UTC(2025, 0, 1 + i, 12),
      title: i === 3 ? "B\u00e0i vi\u1ebft ti\u1ebfng Vi\u1ec7t c\u00f3 d\u1ea5u" : `Post number ${i}`, excerpt: i % 2 ? "A short excerpt that the owner wrote." : "",
      markdown: "Words and more words.\n\n## A heading\n\nMore text, with a [link](https://example.com).",
      cover_media_id: i === 2 ? null : await cover(`c${i}.jpg`), tags: [tag.id],
    });
  }
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await worker?.stop();
});

async function cold(path, width, delay) {
  const ctx = await browser.newContext({ viewport: { width, height: 900 }, reducedMotion: "reduce", ...(width < 768 ? { isMobile: true, hasTouch: true } : {}) });
  await ctx.addInitScript(() => {
    window.__cls = 0;
    window.__moved = [];
    new PerformanceObserver((l) => {
      for (const e of l.getEntries()) {
        if (e.hadRecentInput) continue;
        window.__cls += e.value;
        // What moved, so a failure names the element and its before/after box.
        const box = (r) => [r.x, r.y, r.width, r.height].map((n) => Math.round(n * 100) / 100).join(",");
        for (const s of e.sources) {
          const n = s.node, el = n?.nodeType === 1 ? n : n?.parentElement;
          window.__moved.push(`${n?.nodeName} in <${el?.tagName?.toLowerCase()} class="${el?.className}"> "${(n?.textContent || "").trim().slice(0, 24)}" ${box(s.previousRect)} -> ${box(s.currentRect)} at ${Math.round(e.startTime)} ms (value ${e.value}); fonts loaded ${[...document.fonts].filter((f) => f.status === "loaded").map((f) => f.family + ":" + f.unicodeRange.slice(0, 8)).join(" ")}`);
        }
      }
    }).observe({ type: "layout-shift", buffered: true });
  });
  const page = await ctx.newPage();
  try {
    if (delay) await page.route(/\.woff2$/, async (r) => { await new Promise((ok) => setTimeout(ok, delay)); await r.continue(); });
    const res = await page.goto(worker.url + path, { waitUntil: "networkidle" });
    assert.equal(res.status(), 200, `${path} must be a real page`);
    await page.evaluate(() => document.fonts.ready);
    return await page.evaluate(() => ({ cls: window.__cls, moved: window.__moved }));
  } finally {
    await ctx.close();
  }
}

test("cold load shifts nothing: home (list and grid), post, tag, at 375, 768 and 1440", async () => {
  const rows = [];
  for (const layout of ["list", "grid-large"]) {
    await api("PUT", "/themes/spring/options/list_layout", { value: layout });
    for (const [name, path] of [["home", "/"], ["post", "/en/p0/"], ["tag", "/en/tag/notes/"]]) {
      if (layout !== "list" && name === "post") continue;
      for (const width of [375, 768, 1440]) for (const delay of [0, 500, 2000]) {
        const { cls, moved } = await cold(path, width, delay);
        rows.push({ layout, name, width, delay, cls, moved: moved.join("; ") });
      }
    }
  }
  console.table(rows);
  // The one tolerance (owner-approved): a post page whose fonts arrive late. The preloaded faces
  // swap in over a metric-matched fallback that is right on average, not per word, so a text
  // node that follows an inline element moves with that element's width: here the "." after
  // the link in "More text, with a link." (measured 0.00028 on CI at 375, fonts 2000 ms late).
  // No layout can pin it. Everything else, and every post with fonts on time, stays exactly 0.
  const LATE_POST = 0.001;
  const over = rows.filter((r) => r.cls > (r.name === "post" && r.delay > 0 ? LATE_POST : 0));
  assert.deepEqual(over, [], "layout shift on a cold load");
});
