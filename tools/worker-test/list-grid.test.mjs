// The spring option list_layout (list, grid-large, grid-small) against the real Worker and Chrome:
// the list stays exactly as it was; a grid lays every list page out as cards whose columns follow
// the room the list has, rows of equal height with their dates in line, a picture block on every
// card (the title's first letter without a cover, which requests no image), titles cut to three
// lines with the whole title still the link's name, 44px targets and no layout shift. The header,
// footer and lists are 75rem wide; a post keeps its text column (the width option).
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
const LONG = "A very long title that keeps going well past three lines on a narrow card, so the grid has to cut it short while the link keeps every word of it";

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
const option = (key, value) => api("PUT", `/themes/spring/options/${key}`, { value });

/** JPEG headers only, with a real WebP size: the card shows the WebP. */
async function cover(name) {
  const sof = Buffer.from([0xff, 0xc0, 0, 11, 8, 360 >> 8, 360 & 255, 480 >> 8, 480 & 255, 1, 1, 0x11, 0]);
  const jpeg = Buffer.concat([Buffer.from([0xff, 0xd8, 0xff, 0xe0, 0, 16, 0x4a, 0x46, 0x49, 0x46, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0]), sof, Buffer.from([0xff, 0xd9])]);
  const m = await api("POST", `/media?${new URLSearchParams({ name, mime: "image/jpeg", width: 480, height: 360 })}`, null, jpeg);
  await api("POST", `/media/${m.id}/variants?${new URLSearchParams({ mime: "image/webp", width: 480, height: 360, sha256: sha256hex(WEBP) })}`, null, WEBP);
  return m.id;
}

let n = 0;
/** Adds a post, newest first: every third without a cover, every fourth with a long title. */
async function add() {
  const i = n++;
  await api("POST", "/posts", {
    lang: "en", slug: `p${i}`, status: "published", published_at: Date.UTC(2025, 0, 1 + i, 12),
    title: i % 4 === 3 ? LONG : `Post number ${i}`, excerpt: i % 2 ? "A short excerpt." : "",
    markdown: "Words.", cover_media_id: i % 3 === 2 ? null : await cover(`c${i}.jpg`),
  });
}

before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);`,
  });
  for (const [k, v] of [["site_title", "Plum"], ["site_lang", "en"], ["site_languages", ["en"]]]) await api("PUT", `/settings/${k}`, { value: v });
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await worker?.stop();
});

const FONT_DELAY_MS = 500;

/** The page's cards, rows and frame at `width`, with layout shift and image requests. */
async function look(path, width) {
  const ctx = await browser.newContext({ viewport: { width, height: 900 }, reducedMotion: "reduce", ...(width < 768 ? { isMobile: true, hasTouch: true } : {}) });
  await ctx.addInitScript(() => {
    window.__cls = 0;
    new PerformanceObserver((l) => { for (const e of l.getEntries()) if (!e.hadRecentInput) window.__cls += e.value; }).observe({ type: "layout-shift", buffered: true });
  });
  const media = [];
  ctx.on("request", (r) => { if (r.url().includes("/media/")) media.push(r.url()); });
  const page = await ctx.newPage();
  try {
    // A cold first load with the fonts held back past the first paint, as a slow first visit
    // gets them (issue #317): a face that swapped in late moved the right-aligned footer links
    // (Inter's "RSS" is 4px narrower than its fallback's), so the shift is measured here, and
    // so are the image requests (a warm cache may fire none, hiding a wrongly eager cover).
    await page.route(/\.woff2$/, async (r) => { await new Promise((ok) => setTimeout(ok, FONT_DELAY_MS)); await r.continue(); });
    await page.goto(worker.url + path, { waitUntil: "networkidle" });
    await page.evaluate(() => document.fonts.ready);
    const m = await page.evaluate(() => {
      const rect = (el) => el.getBoundingClientRect();
      const cards = [...document.querySelectorAll(".posts.cards > li > .entry")].map((a) => {
        const r = rect(a), title = a.querySelector(".entry-title"), thumb = a.querySelector(".thumb");
        const lh = parseFloat(getComputedStyle(title).lineHeight);
        return {
          top: Math.round(r.top), h: Math.round(r.height), w: r.width,
          date: Math.round(rect(a.querySelector(".meta time")).top),
          thumb: thumb && [Math.round(rect(thumb).width), Math.round(rect(thumb).height)], empty: thumb?.classList.contains("is-empty"),
          letter: thumb?.classList.contains("is-empty") ? thumb.textContent : null, img: !!a.querySelector("img"),
          lines: Math.round(rect(title).height / lh), name: a.querySelector(".entry-title").textContent,
          loading: a.querySelector("img")?.getAttribute("loading"), priority: a.querySelector("img")?.getAttribute("fetchpriority"),
        };
      });
      const rows = {};
      for (const c of cards) (rows[c.top] ??= []).push(c);
      const head = rect(document.querySelector(".site-head")), foot = rect(document.querySelector(".site-foot"));
      return { cls: window.__cls, cards, rows: Object.values(rows), head: head.width, foot: foot.width, sw: document.documentElement.scrollWidth, prose: document.querySelector(".prose") && rect(document.querySelector(".prose")).width };
    });
    return { ...m, media };
  } finally {
    await ctx.close();
  }
}

// Byte identity with the build before the grid was a one-off diff (PR body); this pins that
// choosing the list explicitly is the default page and carries no grid markup or CSS.
test("the list layout is the default page: no card markup, no grid sheet", async () => {
  // No posts yet: a grid home prints no empty list.
  await option("list_layout", "grid-large");
  assert.ok(!(await (await fetch(`${worker.url}/`)).text()).includes('<ol class="posts'), "an empty grid home has no list");
  await option("list_layout", "list");
  await add();
  const before = await (await fetch(`${worker.url}/`)).text();
  await option("list_layout", "list");
  const html = await (await fetch(`${worker.url}/`)).text();
  assert.equal(html, before, "choosing list changes nothing");
  assert.ok(!html.includes("cards") && !html.includes("is-empty") && !html.includes("--list-max"), "no grid markup or CSS");
});

const COLS = { "grid-large": { 320: 1, 375: 1, 768: 2, 1024: 3, 1440: 3 }, "grid-small": { 320: 2, 375: 2, 768: 3, 1024: 4, 1440: 4 } };
// Eager: the first row at its widest (the server does not know the screen).
const EAGER = { "grid-large": 3, "grid-small": 4 };

test("grids at 1, 2, 5 and 7 posts: columns by room, equal rows, dates in line, a picture block on every card, no shift", async () => {
  const problems = [];
  for (const posts of [1, 2, 5, 7]) {
    while (n < posts) await add();
    for (const layout of ["grid-large", "grid-small"]) {
      await option("list_layout", layout);
      for (const width of [320, 375, 768, 1024, 1440]) {
        const at = `${layout} ${posts} posts ${width}`;
        const m = await look("/", width);
        if (m.cards.length !== Math.min(posts, 10)) problems.push(`${at}: ${m.cards.length} cards`);
        if (m.cls !== 0) problems.push(`${at}: layout shift ${m.cls}`);
        if (m.sw > width) problems.push(`${at}: scrolls sideways (${m.sw})`);
        const cols = COLS[layout][width];
        if (m.rows[0].length !== Math.min(cols, posts)) problems.push(`${at}: ${m.rows[0].length} in the first row, not ${Math.min(cols, posts)}`);
        for (const row of m.rows) {
          if (new Set(row.map((c) => c.h)).size > 1) problems.push(`${at}: card heights ${row.map((c) => c.h)}`);
          if (new Set(row.map((c) => c.date)).size > 1) problems.push(`${at}: dates start at ${row.map((c) => c.date)}`);
        }
        const thumbs = new Set(m.cards.map((c) => String(c.thumb)));
        if (thumbs.size > 1) problems.push(`${at}: picture blocks ${[...thumbs]}`);
        for (const [i, c] of m.cards.entries()) {
          if (!c.thumb) problems.push(`${at}: card ${i} has no picture block`);
          if (c.empty && (c.img || !/^[A-Z]$/.test(c.letter))) problems.push(`${at}: card ${i} without a cover shows ${c.letter}, img ${c.img}`);
          if (c.lines > 3) problems.push(`${at}: card ${i} title runs ${c.lines} lines`);
          if (c.h < 44 || c.w < 44) problems.push(`${at}: card ${i} is ${c.w}x${c.h}`);
          if (c.img && c.loading !== (i < EAGER[layout] ? "eager" : "lazy")) problems.push(`${at}: card ${i} loading ${c.loading}`);
          if (c.img && (c.priority === "high") !== (i === 0)) problems.push(`${at}: card ${i} fetchpriority ${c.priority}`);
        }
        if (m.cards.some((c) => c.name === LONG) === false && posts === 7) problems.push(`${at}: the long title is not the link's whole name`);
        // A card without a cover requests nothing; lazy ones below the fold may wait.
        if (m.media.length > m.cards.filter((c) => c.img).length) problems.push(`${at}: ${m.media.length} image requests for ${m.cards.filter((c) => c.img).length} covers`);
      }
    }
  }
  assert.deepEqual(problems, []);
});

// The frame follows a class the template prints on body, not :has(.posts.cards): a first paint
// before the parser reached the list (a slow CPU, a long head) drew the narrow text column
// and then widened it under the reader (a shift of 0.03 at 768, seen while chasing #317).
test("a grid page is framed at 75rem before its list arrives", async () => {
  while (n < 2) await add();
  await option("list_layout", "grid-large");
  const html = await (await fetch(`${worker.url}/`)).text();
  const cut = html.indexOf('<ol class="posts cards');
  assert.ok(cut > 0, "the home has cards");
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  try {
    const page = await ctx.newPage();
    await page.route(`${worker.url}/`, (r) => r.fulfill({ status: 200, contentType: "text/html; charset=utf-8", body: html.slice(0, cut) }));
    await page.goto(`${worker.url}/`);
    const widths = await page.evaluate(() => ["main", ".site-head"].map((s) => Math.round(document.querySelector(s).getBoundingClientRect().width)));
    assert.deepEqual(widths, [1264, 1264]);
  } finally {
    await ctx.close();
  }
});

test("a grid frames every page at 75rem; a post keeps its text column, a page 2 and an empty search work", async () => {
  await option("list_layout", "grid-large");
  await api("PUT", "/settings/site_per_page", { value: 5 });
  const problems = [];
  try {
    for (const width of [480, 1280]) {
      await option("width", width);
      for (const [path, kind] of [["/", "list"], ["/page/2", "list"], ["/p0", "post"], ["/search?q=nothingmatches", "search"]]) {
        const m = await look(path, 1440);
        const at = `width ${width} ${path}`;
        // List pages: 75rem + 2 x 2rem gutters at 1440. Elsewhere the wider of 75rem and the
        // text column, so a 1280 post never outgrows its header.
        const frame = kind === "list" ? 1264 : Math.max(1200, width) + 64;
        if (Math.round(m.head) !== frame || Math.round(m.foot) !== frame) problems.push(`${at}: header ${m.head}, footer ${m.foot}, not ${frame}`);
        if (kind === "list" && m.cards.length === 0) problems.push(`${at}: no cards`);
        if (kind === "post" && Math.round(m.prose) !== width) problems.push(`${at}: post column ${m.prose}, not ${width}`);
        if (kind === "search" && m.cards.length !== 0) problems.push(`${at}: search shows cards`);
      }
    }
    const page2 = await (await fetch(`${worker.url}/page/2`)).text();
    assert.match(page2, /<ol class="posts cards grid-large">/);
  } finally {
    await option("width", 608);
    await api("PUT", "/settings/site_per_page", { value: 10 });
  }
  assert.deepEqual(problems, []);
});

test("a card without a cover shows the title's first letter, past quotes, emoji and flags", async () => {
  await option("list_layout", "grid-large");
  const titles = { q: "\u201cWhy we wait\u201d", flag: "\u{1f1fb}\u{1f1f3} Trip notes", emoji: "\u{1f389}\u{1f389}", vi: "\u1edf \u0111\u00e2y" };
  for (const [i, [slug, title]] of Object.entries(titles).entries()) {
    await api("POST", "/posts", { lang: "en", slug: `l-${slug}`, status: "published", published_at: Date.UTC(2026, 0, 1 + i, 12), title, markdown: "Words." });
  }
  const html = await (await fetch(`${worker.url}/`)).text();
  const letter = (slug) => html.match(new RegExp(`href="/l-${slug}"[\\s\\S]*?<span class="thumb is-empty" aria-hidden="true">([^<]*)</span>`))?.[1];
  assert.deepEqual(
    Object.fromEntries(Object.keys(titles).map((k) => [k, letter(k)])),
    { q: "W", flag: "T", emoji: "", vi: "\u1ede" },
  );
});
