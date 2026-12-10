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
    markdown: "Intro with a note[^1] and `inline code` in the line.\n\n## One\n\nText.\n\n## Two\n\nText.\n\n## Three\n\nText.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n> A quote.\n\n[^1]: The note, with `code` inside.\n",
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
    if (got.chips) {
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
  for (const width of [375, 1440]) {
    test(`no text under 13px: ${name} at ${width}`, async () => {
      await option("list_layout", "list");
      const page = await open(path, width);
      try {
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
