// Spring's Magazine style, measured in the system Chrome on the real Worker with the sample site:
// the lead story is about 60% of the frame with a 4:3 picture and its language chips beside the
// meta line; a post without a cover is a text card; the list option for grids (list_layout) does
// not touch Magazine's own layout; and no text on a Magazine page is under 13 px.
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
const option = (key, value) => api("PUT", `/themes/spring/options/${key}`, { value });

/** JPEG headers only, with a real WebP size: the card shows the WebP. */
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
  // Newest first: p4 (the lead) has a cover and a Vietnamese version; p2 has no cover (a text card).
  for (let i = 0; i < 5; i++) {
    await api("POST", "/posts", {
      lang: "en", slug: `p${i}`, status: "published", published_at: Date.UTC(2025, 0, 1 + i, 12),
      title: `Post number ${i}`, excerpt: "A short excerpt that says what the post is about.", markdown: "Words.",
      cover_media_id: i === 2 ? null : await cover(`c${i}.jpg`),
    });
  }
  // Small type lives in footnotes, code, tables and captions: one post with each.
  await api("POST", "/posts", {
    lang: "en", slug: "rich", status: "published", published_at: Date.UTC(2024, 11, 1, 12), title: "A post with small print",
    markdown: "Intro with a note[^1] and `inline code` in the line.\n\n## One\n\nText.\n\n## Two\n\nText.\n\n## Three\n\nText.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n![A harbour](/media/1/harbour.png \"A caption under the figure\")\n\n> A quote.\n\n[^1]: The note, with `code` inside.\n",
  });
  await api("POST", "/posts", { lang: "vi", slug: "bai-4", status: "published", published_at: Date.UTC(2025, 0, 5, 11), title: "Bai 4", markdown: "Chu." });
  worker.exec(`UPDATE posts SET translation_group = (SELECT translation_group FROM posts WHERE slug = 'p4') WHERE slug = 'bai-4'; UPDATE site SET content_version = content_version + 1;`);
  await option("style", "magazine");
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await worker?.stop();
});

async function open(path, width) {
  const page = await browser.newPage({ viewport: { width, height: 900 } });
  await page.goto(`${worker.url}${path}`, { waitUntil: "networkidle" });
  if (path === "/") assert.ok(await page.$("ol.posts"), `no post list: ${(await page.content()).slice(0, 300)}`);
  await page.evaluate(() => document.fonts.ready);
  return page;
}

// The lead's headline is its own size (about 2 to 3 rem), not a card's: grid.css must not load
// its card rules for it, whatever the list option says.
for (const layout of ["list", "grid-large", "grid-small"]) {
  test(`the lead keeps its size and look with list_layout ${layout}`, async () => {
    await option("list_layout", layout);
    const page = await open("/", 1440);
    try {
      const got = await page.evaluate(() => {
        const ol = document.querySelector("ol.posts");
        const lead = ol.querySelector(":scope > li:first-child");
        const title = parseFloat(getComputedStyle(lead.querySelector(".entry-title")).fontSize);
        const card = ol.querySelector(":scope > li:nth-child(2) .entry-title");
        const deck = getComputedStyle(lead.querySelector(".excerpt"));
        return { cards: ol.classList.contains("cards"), title, cardTitle: parseFloat(getComputedStyle(card).fontSize), deckItalic: deck.fontStyle };
      });
      assert.equal(got.cards, false, "Magazine's list carries no grid `cards` class");
      assert.ok(got.title >= 40, `lead headline ${got.title}px`);
      assert.ok(got.title > got.cardTitle * 1.4, `lead ${got.title}px vs card ${got.cardTitle}px`);
      assert.equal(got.deckItalic, "italic", "the lead's deck is italic");
    } finally {
      await page.close();
    }
  });
}

test("the lead: about 60% wide, a 4:3 picture, language chips under the meta line; a card without a picture is a text card", async () => {
  await option("list_layout", "list");
  const page = await open("/", 1440);
  try {
    const got = await page.evaluate(() => {
      const lead = document.querySelector("ol.posts > li:first-child");
      const r = (el) => el?.getBoundingClientRect();
      const thumb = r(lead.querySelector(".thumb")), li = r(lead);
      const meta = r(lead.querySelector(".entry > .meta")), chips = r(lead.querySelector(".lang-chips"));
      const empty = document.querySelector("ol.posts .entry:has(> .thumb.is-empty)");
      return {
        share: thumb.width / li.width, ratio: thumb.width / thumb.height,
        chips: chips && { left: chips.left, top: chips.top, metaLeft: meta.left, metaBottom: meta.bottom },
        emptyThumb: empty ? getComputedStyle(empty.querySelector(".thumb")).display : null,
        emptyPanel: empty ? getComputedStyle(empty).backgroundColor : null,
      };
    });
    assert.ok(got.share > 0.56 && got.share < 0.62, `the picture is ${(got.share * 100).toFixed(1)}% of the lead`);
    assert.ok(Math.abs(got.ratio - 4 / 3) < 0.03, `the picture is ${got.ratio.toFixed(3)}:1`);
    assert.ok(got.chips, "the lead shows its language chips");
    {
      assert.ok(Math.abs(got.chips.left - got.chips.metaLeft) < 2, "the chips share the meta line's left edge");
      assert.ok(got.chips.top >= got.chips.metaBottom - 1 && got.chips.top - got.chips.metaBottom < 40, `the chips sit right under the meta (${got.chips.top - got.chips.metaBottom}px)`);
    }
    assert.equal(got.emptyThumb, "none", "a card without a cover shows no picture box");
    assert.notEqual(got.emptyPanel, "rgba(0, 0, 0, 0)", "it is a tinted panel");
  } finally {
    await page.close();
  }
});

// The 13 px floor: every rendered text node, home and a post with footnotes, code and a table.
for (const [name, path] of [["home", "/"], ["post", "/rich"]]) {
  for (const width of [320, 375, 1440]) {
    test(`no text under 13px: ${name} at ${width}`, async () => {
      await option("list_layout", "list");
      const page = await open(path, width);
      try {
        if (path === "/rich") assert.ok(await page.$("figure > figcaption"), "the post renders a figure with a caption");
        const small = await page.evaluate(() => {
          const out = new Set();
          const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
          for (let n = walker.nextNode(); n; n = walker.nextNode()) {
            if (!n.textContent.trim()) continue;
            const el = n.parentElement;
            if (!el || el.closest("script, style, .vh, [hidden], svg")) continue;
            const cs = getComputedStyle(el);
            if (cs.display === "none" || cs.visibility === "hidden") continue;
            const px = parseFloat(cs.fontSize);
            if (px < 12.99) out.add(`${el.parentElement.className}>${el.tagName.toLowerCase()}.${el.className} ${px.toFixed(2)}px "${n.textContent.trim().slice(0, 20)}"`);
          }
          return [...out];
        });
        assert.deepEqual(small, [], "text under the 13px floor");
      } finally {
        await page.close();
      }
    });
  }
}

// The section row on a phone and a tablet: whatever the number of links and however long a name, the
// page never scrolls sideways, the links split into rows that differ by at most one link, and no row
// ends with a lone link. The row also holds the index pages (Tags, Archive), so the totals differ from
// the number of sections made here.
// Vietnamese, as escapes: source files stay ASCII.
const LONG = "Ghi ch\u00e9p du l\u1ecbch v\u00e0 nhi\u1ebfp \u1ea3nh \u1edf mi\u1ec1n B\u1eafc";
let sectionTags, menuSet = -1;
// [menu items, sections]; the row adds Tags, Series and Archive: 3 to 23 links in all (23 is the most a site can show).
const ROWS = [[0, 0], [0, 2], [0, 3], [0, 4], [0, 5], [0, 7], [0, 8], [0, 11], [4, 9], [8, 6], [8, 7], [8, 8], [8, 9], [8, 10], [8, 11], [8, 12]];
for (const [menu, count] of ROWS) for (const long of count === 5 || count === 12 ? [false, true] : [false]) {
  test(`the section row with ${menu} menu items and ${count} sections${long ? " and a long name" : ""}: no sideways scroll, even rows`, async () => {
    if (!sectionTags) {
      sectionTags = await Promise.all(Array.from({ length: 12 }, (_, i) => api("POST", "/tags", { slug: `sec-${i + 1}`, name: `Section ${i + 1}` })));
      const series = await api("POST", "/series", { slug: "a-series", title: "A series" });
      // A section shows in the row only once a post in the language carries it; so does the Series link.
      await api("POST", "/posts", { lang: "en", slug: "sectioned", status: "published", published_at: Date.UTC(2023, 0, 1), title: "Sectioned", markdown: "Words.", tags: sectionTags.map((t) => t.id), series_id: series.id, series_position: 1 });
    }
    if (menuSet !== menu) {
      await api("PUT", "/settings/site_menu", { value: Array.from({ length: menu }, (_, i) => ({ label: `Menu ${i + 1}`, url: `/m${i + 1}` })) });
      menuSet = menu;
    }
    await api("PATCH", `/tags/${sectionTags[0].id}`, { name: long ? LONG : "Section 1" });
    await api("PUT", "/tags/sections", { ids: sectionTags.slice(0, count).map((t) => t.id) });
    try {
      for (const width of [320, 375, 768]) {
        const page = await open("/rich", width);
        try {
          const m = await page.evaluate(() => {
            const nav = document.querySelector("nav.sections");
            const cs = getComputedStyle(nav), n = nav.getBoundingClientRect();
            const left = n.left + parseFloat(cs.paddingLeft) + parseFloat(cs.borderLeftWidth), right = n.right - parseFloat(cs.paddingRight) - parseFloat(cs.borderRightWidth);
            const rows = new Map();
            for (const a of nav.querySelectorAll("a")) {
              const r = a.getBoundingClientRect();
              const key = Math.round(r.top);
              const row = rows.get(key) ?? { left: 1e9, right: 0, n: 0 };
              row.left = Math.min(row.left, r.left); row.right = Math.max(row.right, r.right); row.n++;
              rows.set(key, row);
            }
            return { overflow: document.documentElement.scrollWidth - document.documentElement.clientWidth, left, right, rows: [...rows.values()] };
          });
          const sizes = m.rows.map((r) => r.n), total = sizes.reduce((a, b) => a + b, 0);
          const at = `${menu} menu + ${count} sections (${total} links), ${width}px: rows ${JSON.stringify(sizes)}`;
          assert.equal(total, menu + count + 3, `${at}: the row holds ${menu + count + 3} links (menu, sections, Tags, Series, Archive)`);
          assert.ok(m.overflow <= 0, `${at}: the page scrolls sideways by ${m.overflow}px`);
          assert.ok(m.rows.every((r) => r.right <= m.right + 0.5 && r.left >= m.left - 0.5), `${at}: a link leaves the row`);
          assert.ok(Math.max(...sizes) - Math.min(...sizes) <= 1, `${at}: rows differ by more than one link`);
          if (sizes.length > 1) assert.ok(sizes.at(-1) >= 2, `${at}: the last row is a lone link`);
          if (sizes.length > 1) assert.ok(m.rows.every((r) => r.right - r.left >= m.right - m.left - 1.5), `${at}: a row is not filled edge to edge`);
        } finally {
          await page.close();
        }
      }
    } finally {
      await api("PUT", "/tags/sections", { ids: [] });
    }
  });
}

// A paged home: the folio ("Page 2 of N") sits between the pager links and is not under 13 px; the lead
// of the newest page, and only that one, carries the Latest flag.
test("a paged Magazine home has a folio between the pager links and flags only the first page's lead", async () => {
  await api("PUT", "/settings/site_per_page", { value: 2 });
  try {
    for (const [path, n] of [["/", 1], ["/page/2", 2]]) {
      const page = await open(path, 1440);
      try {
        const got = await page.evaluate(() => {
          const nav = document.querySelector("nav.older");
          const folio = nav?.querySelector(".folio");
          return {
            folio: folio?.textContent, size: folio && parseFloat(getComputedStyle(folio).fontSize),
            order: nav && [...nav.children].map((c) => c.getAttribute("rel") ?? c.className),
            flags: [...document.querySelectorAll(".posts .kicker .flag")].map((f) => f.textContent),
          };
        });
        assert.match(got.folio ?? "", new RegExp(`^Page ${n} of [3-9]$`), `page ${n}: ${JSON.stringify(got)}`);
        assert.ok(got.size >= 13, `the folio is ${got.size}px`);
        assert.deepEqual(got.order, n === 1 ? ["folio", "next"] : ["prev", "folio", "next"], `page ${n} order`);
        assert.deepEqual(got.flags, n === 1 ? ["Latest"] : [], `page ${n} flags`);
      } finally {
        await page.close();
      }
    }
  } finally {
    await api("PUT", "/settings/site_per_page", { value: 10 });
  }
});

test("a Magazine series page says how many parts the series has, whatever the page", async () => {
  const series = await api("POST", "/series", { slug: "orchard", title: "Orchard" });
  for (let i = 1; i <= 3; i++) {
    await api("POST", "/posts", { lang: "en", slug: `orchard-${i}`, status: "published", published_at: Date.UTC(2022, 0, i), title: `Orchard ${i}`, markdown: "Words.", series_id: series.id, series_position: i });
  }
  await api("PUT", "/settings/site_per_page", { value: 2 });
  try {
    for (const path of ["/series/orchard", "/series/orchard/page/2"]) {
      const page = await open(path, 375);
      try {
        const kicker = await page.evaluate(() => document.querySelector("main > .kicker")?.textContent);
        assert.equal(kicker, "3 parts", `${path}: the series says its size`);
      } finally {
        await page.close();
      }
    }
  } finally {
    await api("PUT", "/settings/site_per_page", { value: 10 });
  }
});

test("the Magazine lead names its author, read with the list row, and only while the site shows authors", async () => {
  try {
    for (const [show, want] of [[true, 1], [false, 0]]) {
      await option("show_author", show);
      const page = await open("/", 1440);
      try {
        const got = await page.evaluate(() => ({
          by: [...document.querySelectorAll(".lead-by")].map((e) => e.textContent),
          inLead: document.querySelector(".posts > li:first-child .lead-by") !== null,
          linked: document.querySelector(".lead-by a") !== null,
        }));
        assert.equal(got.by.length, want, `show_author ${show}: ${JSON.stringify(got)}`);
        if (want) {
          assert.match(got.by[0], /^By \S/, "the name follows the By label");
          assert.ok(got.inLead && !got.linked, "on the lead row, as plain text");
        }
      } finally {
        await page.close();
      }
    }
  } finally {
    await option("show_author", true);
  }
});
