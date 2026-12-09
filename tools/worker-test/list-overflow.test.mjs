// A post list never scrolls sideways (the Spring writer list and both grids), even when a title or
// an excerpt holds one word longer than the screen: a pasted URL, a compound word. The list rows
// share one grid, so a `1fr` track sized itself to that word and every row, CJK ones too, ran
// 121px past a 375px phone (spring audit 2026-12-09, B1). Real Worker and Chrome: only a browser
// lays the grid out.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";

import { quietRoutes, startWorker } from "./harness.mjs";

const T = Date.now();
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const hash = createHash("sha256").update(TOKEN).digest("hex");
const URL_WORD = "https://example.com/a/very/long/path/that/never/breaks/because/it/has/no/spaces/at/all/index.html";

let worker, browser;
async function api(method, path, body) {
  const res = await fetch(`${worker.url}/api/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${TOKEN}`, origin: worker.url, "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  const text = await res.text();
  assert.ok(res.ok, `${method} ${path}: ${res.status} ${text}`);
  return text ? JSON.parse(text) : null;
}

before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);`,
  });
  for (const [k, v] of [["site_title", "Plum"], ["site_lang", "en"]]) await api("PUT", `/settings/${k}`, { value: v });
  const tag = await api("POST", "/tags", { slug: "links", name: "Links" });
  const posts = [
    { slug: "plain", title: "A plain title", excerpt: "A short excerpt." },
    { slug: "cjk", title: "\u53f0\u5317\u820a\u66f8\u5e97\u7684\u7d19\u5f35\u6c23\u5473", excerpt: "\u5728\u53f0\u5317\u8d70\u4e86\u4e00\u500b\u4e0b\u5348\u7684\u820a\u66f8\u5e97\uff0c\u4e00\u8def\u5f9e\u516c\u9928\u5230\u6eab\u5dde\u8857\uff0c\u8a18\u4e0b\u4e09\u9593\u5e97\u7684\u7d19\u5f35\u6c23\u5473\u3002" },
    { slug: "url-title", title: `Read ${URL_WORD}`, excerpt: "The title is the long one." },
    { slug: "url-excerpt", title: "The excerpt is the long one", excerpt: `See ${URL_WORD} for the rest.` },
  ];
  for (const [i, p] of posts.entries()) {
    await api("POST", "/posts", { lang: "en", status: "published", published_at: Date.UTC(2025, 0, 1 + i, 12), markdown: "Words about links.", tags: [tag.id], ...p });
  }
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await worker?.stop();
});

/** How far the page and the furthest row text reach past the screen, at `width`. */
async function reach(path, width) {
  const ctx = await browser.newContext({ viewport: { width, height: 900 }, ...(width < 768 ? { isMobile: true, hasTouch: true } : {}) });
  const page = await ctx.newPage();
  try {
    const res = await page.goto(worker.url + path, { waitUntil: "load" });
    assert.equal(res.status(), 200, path);
    return await page.evaluate(() => {
      const W = document.documentElement.clientWidth;
      const rows = [...document.querySelectorAll(".entry > .entry-title, .entry > .excerpt")];
      return {
        rows: rows.length,
        page: document.documentElement.scrollWidth - W,
        text: Math.max(...rows.map((e) => e.getBoundingClientRect().right)) - W,
      };
    });
  } finally {
    await ctx.close();
  }
}

for (const layout of ["list", "grid-large", "grid-small"]) {
  test(`${layout}: a word longer than the screen never widens the page`, async () => {
    await api("PUT", "/themes/spring/options/list_layout", { value: layout });
    for (const path of ["/", "/tag/links", "/archive/2025", "/search?q=links"]) {
      for (const width of [375, 768]) {
        const r = await reach(path, width);
        assert.ok(r.rows >= 4, `${path} ${width}: the posts are listed (${r.rows} rows)`);
        assert.equal(r.page, 0, `${layout} ${path} at ${width}px: the page scrolls sideways by ${r.page}px`);
        // The gutter is at least 16px: text that reaches past width - 16 sits on the screen edge.
        assert.ok(r.text <= -16, `${layout} ${path} at ${width}px: row text ends ${-r.text}px from the edge`);
      }
    }
  });
}
