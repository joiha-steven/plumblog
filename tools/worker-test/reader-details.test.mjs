// Spring reader details from the final UI review, against the real Worker and Chrome: alert
// callouts carry a bar and a localized label, header icons sit centred with equal gaps (44px on
// a touch screen at any width), the search panel covers the header up to 64rem, a list
// thumbnail on a phone floats beside the title and excerpt and the text wraps under it, and
// "comments are closed" keeps the gap between comments.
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
const KINDS = ["NOTE", "TIP", "IMPORTANT", "WARNING", "CAUTION"];

let worker, browser, numbered;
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

/** JPEG headers only, with a real WebP size: the list shows the WebP. */
async function cover(name) {
  const sof = Buffer.from([0xff, 0xc0, 0, 11, 8, 360 >> 8, 360 & 255, 480 >> 8, 480 & 255, 1, 1, 0x11, 0]);
  const jpeg = Buffer.concat([Buffer.from([0xff, 0xd8, 0xff, 0xe0, 0, 16, 0x4a, 0x46, 0x49, 0x46, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0]), sof, Buffer.from([0xff, 0xd9])]);
  const m = await api("POST", `/media?${new URLSearchParams({ name, mime: "image/jpeg", width: 480, height: 360 })}`, null, jpeg);
  await api("POST", `/media/${m.id}/variants?${new URLSearchParams({ mime: "image/webp", width: 480, height: 360, sha256: sha256hex(WEBP) })}`, null, WEBP);
  return m.id;
}

before(async () => {
  worker = await startWorker({
    vars: { TURNSTILE_SECRET: "test-placeholder" }, // not a secret: comments only need one set
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '"by_lang"', ${T});`,
  });
  for (const [k, v] of [["site_title", "Plum"], ["site_lang", "en"], ["site_languages", ["en", "vi"]]]) await api("PUT", `/settings/${k}`, { value: v });
  await api("PUT", "/themes/spring/options/list_images", { value: true });
  const md = KINDS.map((k) => `> [!${k}]\n> A note with \`code\`.`).join("\n\n");
  const en = await api("POST", "/posts", { lang: "en", slug: "alerts", status: "published", published_at: T - 1000, title: "Alerts", excerpt: "x", markdown: `Text.\n\n${md}` });
  await api("POST", "/posts", { lang: "vi", slug: "alerts-vi", translation_of: en.id, status: "published", published_at: T - 1000, title: "Ghi ch\u00fa", excerpt: "x", markdown: `Ch\u1eef.\n\n${md}` });
  // A short title with an excerpt and a cover: on a phone the excerpt follows the title, beside the thumb.
  await api("POST", "/posts", { lang: "en", slug: "short", status: "published", published_at: T - 2000, title: "Short", excerpt: "An excerpt that runs a few words.", markdown: "Words.", cover_media_id: await cover("c.jpg") });
  await api("POST", "/posts", { lang: "en", slug: "long", status: "published", published_at: T - 2500, title: "Long", excerpt: "An excerpt long enough to run past the thumbnail on a phone, so its last lines wrap under the picture at the full width of the column, the same width as a row without a picture has.", markdown: "Words.", cover_media_id: await cover("d.jpg") });
  await api("POST", "/posts", { lang: "en", slug: "talk", status: "published", published_at: T - 3000, title: "Talk", excerpt: "A row with no picture, whose excerpt is long enough to fill the whole width of the column on a phone.", markdown: "Words." });
  // Code blocks with no language (no header row): a long first line, a short one and a one-liner.
  const fence = (t) => "```\n" + t + "\n```";
  await api("POST", "/posts", { lang: "en", slug: "codes", status: "published", published_at: T - 4000, title: "Codes", excerpt: "x", markdown: [fence("Unknown parameter: ----home\nInstall error: the installer stopped before it could finish writing its files\nexit 1"), fence("ok\nInstall error: the installer stopped before it could finish writing its files"), fence("ok")].join("\n\n") });
  await api("POST", "/posts", { lang: "en", slug: "one-code", status: "published", published_at: T - 4100, title: "One code", excerpt: "x", markdown: [fence("Install error: the installer stopped before it could finish writing its files"), fence("ok")].join("\n\n") });
  // Line numbers: a 2-line block (none), 12 lines of js (painted), 120 plain lines, a terminal (none shown).
  const SRC = { two: "a\nb", js: Array.from({ length: 12 }, (_, i) => `const x${i} = ${i};`).join("\n"), plain: Array.from({ length: 120 }, (_, i) => `line ${i + 1}`).join("\n"), con: "$ npm ci\nadded 3 packages\n$ npm test\nok" };
  await api("POST", "/posts", { lang: "en", slug: "numbered", status: "published", published_at: T - 5000, title: "Numbered", excerpt: "x", markdown: [fence(SRC.two), "```js\n" + SRC.js + "\n```", fence(SRC.plain), "```console\n" + SRC.con + "\n```"].join("\n\n") });
  numbered = SRC;
  worker.exec(`INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('site_comments', 'true', 0), ('turnstile_site_key', '"1x00000000000000000000AA"', 0);
    INSERT INTO comments (post_id, author_name, body, body_html, status, created_at) SELECT id, 'Ann', 'One.', '<p>One.</p>', 'approved', ${T - 9000} FROM posts WHERE slug = 'talk';
    INSERT INTO comments (post_id, author_name, body, body_html, status, created_at) SELECT id, 'Bob', 'Two.', '<p>Two.</p>', 'approved', ${T - 8000} FROM posts WHERE slug = 'talk';
    UPDATE posts SET comments_enabled = 0 WHERE slug = 'talk';
    UPDATE site SET content_version = content_version + 1`);
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await worker?.stop();
});

/** Runs `fn` in the page at `width`; touch below 1024 (phones and tablets), a mouse above. */
async function at(path, width, fn, { touch = width < 1024, scheme = "light", before } = {}) {
  const ctx = await browser.newContext({ viewport: { width, height: 900 }, reducedMotion: "reduce", colorScheme: scheme, ...(touch ? { isMobile: width < 768, hasTouch: true } : {}) });
  const page = await ctx.newPage();
  try {
    await page.goto(worker.url + path, { waitUntil: "networkidle" });
    await page.evaluate(() => document.fonts.ready);
    if (before) await before(page);
    return await page.evaluate(fn);
  } finally {
    await ctx.close();
  }
}

test("alerts: every kind has its bar and color and a label from the page's language", async () => {
  for (const [path, labels] of [["/alerts", ["Note", "Tip", "Important", "Warning", "Caution"]], ["/vi/alerts-vi", ["Ghi ch\u00fa", "M\u1eb9o", "Quan tr\u1ecdng", "C\u1ea3nh b\u00e1o", "Th\u1eadn tr\u1ecdng"]]]) {
    for (const scheme of ["light", "dark"]) {
      const got = await at(path, 375, () => [...document.querySelectorAll(".prose .callout")].map((c) => {
        const s = getComputedStyle(c), l = getComputedStyle(c, "::before");
        return { kind: c.dataset.kind, bar: s.borderInlineStartWidth, color: s.borderInlineStartColor, label: l.content, labelColor: l.color, bg: s.backgroundColor };
      }), { scheme });
      assert.deepEqual(got.map((c) => c.kind), ["note", "tip", "important", "warning", "caution"], `${path} ${scheme}`);
      assert.deepEqual(got.map((c) => c.label), labels.map((l) => JSON.stringify(l)), `${path} ${scheme} labels`);
      for (const c of got) {
        assert.equal(c.bar, "3px", `${path} ${scheme} ${c.kind}: bar`);
        assert.equal(c.labelColor, c.color, `${path} ${scheme} ${c.kind}: label in the bar's color`);
        assert.notEqual(c.bg, "rgba(0, 0, 0, 0)", `${path} ${scheme} ${c.kind}: a filled box`);
      }
      assert.equal(new Set(got.map((c) => c.color)).size, 5, `${path} ${scheme}: five colors`);
    }
  }
  // A post without alerts carries no label block.
  assert.ok((await (await fetch(`${worker.url}/alerts`)).text()).includes(":root{--l-callout-note:"), "the labels are set on a post with alerts");
  assert.ok(!(await (await fetch(`${worker.url}/talk`)).text()).includes(":root{--l-callout-note:"), "and only there");
});

test("header icons: centred in their buttons, equal gaps, 44px on touch at any width, 36px with a mouse", async () => {
  for (const [width, touch, size] of [[320, true, 44], [375, true, 44], [768, true, 44], [1024, true, 44], [1440, false, 36]]) {
    const m = await at("/", width, () => [...document.querySelectorAll(".site-head .icon-btn")].filter((b) => b.getBoundingClientRect().width).map((b) => {
      const r = b.getBoundingClientRect(), g = [...b.querySelectorAll("svg")].find((s) => s.getBoundingClientRect().width).getBoundingClientRect();
      return { w: r.width, h: r.height, off: (g.left + g.width / 2) - (r.left + r.width / 2), gl: g.left, gr: g.right };
    }), { touch });
    assert.equal(m.length, 3, `${width}: search, theme, menu`);
    for (const b of m) {
      assert.deepEqual([b.w, b.h], [size, size], `${width}: button size`);
      assert.ok(Math.abs(b.off) < 0.5, `${width}: icon ${b.off}px off centre`);
    }
    const gaps = m.slice(1).map((b, i) => Math.round(b.gl - m[i].gr));
    assert.equal(gaps[0], gaps[1], `${width}: icon gaps ${gaps}`);
  }
});

// Under the header, the panel's bottom edge cut the first line of every page from 600 to 768px
// (#518). Up to 64rem it sits on the header instead; wider screens have the room below.
test("search panel: up to 64rem it covers the search button and nothing below the header", async () => {
  const rects = () => {
    const box = (s) => document.querySelector(s).getBoundingClientRect();
    const s = box(".search-panel:not([hidden])"), b = box(".site-head .search-open"), h = box(".site-head");
    return { top: s.top, bottom: s.bottom, btnTop: b.top, btnBottom: b.bottom, head: h.bottom, first: box("main time, main h1").top };
  };
  const open = { before: (p) => p.click(".site-head .search-open") };
  for (const width of [320, 375, 600, 768, 1024]) {
    for (const path of ["/search", "/alerts"]) {
      const m = await at(path, width, rects, open);
      // The button's shadow reaches 1px above it (0 1px 2px): the panel starts at least 2px higher.
      assert.ok(m.top <= m.btnTop - 2 && m.bottom >= m.btnBottom + 2, `${width} ${path}: panel ${m.top}-${m.bottom}, button ${m.btnTop}-${m.btnBottom}`);
      assert.ok(m.bottom <= m.head, `${width} ${path}: panel ends ${m.bottom}, header ends ${m.head}`);
    }
  }
  const wide = await at("/alerts", 1280, rects, open);
  assert.ok(wide.top >= wide.head && wide.first >= wide.bottom, `1280: panel ${wide.top}-${wide.bottom}, header ends ${wide.head}, first line ${wide.first}`);
  // Past 64rem the panel sits over the list's titles, not the dates hanging left of them: the page
  // behind fades, so no date is left beside the panel without its row (spring audit S6).
  const fade = () => Number(getComputedStyle(document.querySelector("main")).opacity);
  for (const width of [1280, 1440]) {
    assert.equal(await at("/", width, fade), 1, `${width}: the page is not faded while search is closed`);
    const open_ = await at("/", width, fade, open);
    assert.ok(open_ <= 0.2, `${width}: the page behind the open panel fades (opacity ${open_})`);
  }
  for (const width of [768, 1024]) assert.equal(await at("/", width, fade, open), 1, `${width}: the panel covers only the header, the page stays`);
  // Tab out of the panel closes it, so focus never lands on a faded link.
  const tabOut = { before: async (p) => {
    await p.click(".site-head .search-open");
    await p.keyboard.type("co");
    await p.waitForTimeout(500);
    for (let i = 0; i < 30 && (await p.evaluate(() => !!document.activeElement.closest("#search_panel"))); i++) await p.keyboard.press("Tab");
  } };
  for (const width of [1280, 1440]) {
    const m = await at("/", width, () => {
      const a = document.activeElement, cs = getComputedStyle(a);
      return { hidden: document.getElementById("search_panel").hidden, fade: Number(getComputedStyle(document.querySelector("main")).opacity), where: a.closest("main, header, footer")?.localName ?? a.localName, ring: a.matches(":focus-visible") && cs.outlineStyle !== "none" && parseFloat(cs.outlineWidth) > 0 };
    }, tabOut);
    assert.ok(m.hidden, `${width}: Tab out of the panel closes it`);
    assert.equal(m.fade, 1, `${width}: the page is back at full opacity`);
    assert.ok(m.ring, `${width}: focus on ${m.where} shows its ring`);
  }
});

test("list with images on a phone: the text runs beside the thumb, then under it at full width", async () => {
  for (const width of [320, 375]) {
    for (const dir of ["ltr", "rtl"]) {
      const m = await at("/", width, () => {
        const lines = (el) => { const r = document.createRange(); r.selectNodeContents(el); return [...r.getClientRects()].map((x) => ({ top: x.top, bottom: x.bottom, left: x.left, right: x.right })); };
        const row = (title) => {
          const e = [...document.querySelectorAll(".entry")].find((a) => a.querySelector(".entry-title").textContent === title);
          const box = (s) => e.querySelector(s).getBoundingClientRect();
          const t = box(".entry-title"), x = box(".excerpt"), th = e.querySelector(".thumb")?.getBoundingClientRect() ?? t, me = box(".meta"), row = e.getBoundingClientRect();
          return { gap: x.top - t.bottom, start: [t, x, me].map((b) => document.dir === "rtl" ? b.right : b.left), thumb: { top: th.top, bottom: th.bottom, left: th.left, right: th.right }, row: { top: row.top, bottom: row.bottom, left: row.left, right: row.right }, lines: lines(e.querySelector(".excerpt")) };
        };
        return { short: row("Short"), long: row("Long"), plain: row("Talk") };
      }, { before: (p) => dir === "rtl" && p.evaluate(() => { document.dir = "rtl"; }) });
      const at_ = `${width} ${dir}`;
      const { short, long, plain } = m;
      assert.ok(short.gap < 12, `${at_}: ${short.gap}px between title and excerpt`);
      for (const r of [short, long]) {
        assert.ok(new Set(r.start.map(Math.round)).size === 1, `${at_}: title, excerpt and meta start at ${r.start}`);
        assert.ok(r.thumb.bottom <= r.row.bottom && r.thumb.top >= r.row.top, `${at_}: the thumb stays inside its row`);
        const beside = r.lines.filter((l) => l.top < r.thumb.bottom - 1);
        assert.ok(beside.every((l) => dir === "rtl" ? l.left >= r.thumb.right : l.right <= r.thumb.left), `${at_}: a line runs under the thumb`);
      }
      // Lines below the thumb take the full column, as wide as the excerpt of a row without one.
      const under = long.lines.filter((l) => l.top >= long.thumb.bottom);
      assert.ok(under.length > 0, `${at_}: the long excerpt never reaches below the thumb`);
      const full = dir === "rtl" ? Math.min(...under.map((l) => l.left)) : Math.max(...under.map((l) => l.right));
      const plainEdge = dir === "rtl" ? Math.min(...plain.lines.map((l) => l.left)) : Math.max(...plain.lines.map((l) => l.right));
      assert.ok(Math.abs(full - plainEdge) < 24, `${at_}: under the thumb the text ends at ${full}, a row without one at ${plainEdge}`);
    }
  }
});

test("code with no language: no header row, and no code text under the keys, wrapped or not, scrolled or not", async () => {
  for (const width of [375, 1440]) {
    const m = await at("/codes", width, async () => {
      const blocks = [...document.querySelectorAll(".prose .code")];
      const state = () => blocks.map((b) => {
        const k = b.querySelector(".code-keys").getBoundingClientRect(), r = document.createRange();
        r.selectNodeContents(b.querySelector("pre > code"));
        const under = [...r.getClientRects()].filter((t) => t.width && t.left < k.right && t.right > k.left && t.top < k.bottom && t.bottom > k.top);
        return { bar: getComputedStyle(b, "::before").content, under: under.length, inside: k.top >= b.getBoundingClientRect().top };
      });
      const out = { nowrap: state() };
      blocks.forEach((b) => (b.querySelector("pre").scrollLeft = 1e4));
      await new Promise(requestAnimationFrame);
      out.scrolled = state();
      blocks.forEach((b) => (b.querySelector("pre").scrollLeft = 0));
      blocks.forEach((b) => b.querySelector(".wrap-key:not([hidden])")?.click());
      await new Promise(requestAnimationFrame);
      out.wrapped = state();
      out.wrapShown = blocks.map((b) => !b.querySelector(".wrap-key").hidden);
      return out;
    });
    for (const s of ["nowrap", "scrolled", "wrapped"]) {
      assert.deepEqual(m[s].map((b) => b.bar), ["none", "none", "none"], `${width} ${s}: no header row`);
      assert.deepEqual(m[s].map((b) => b.under), [0, 0, 0], `${width} ${s}: code text under the keys`);
      assert.ok(m[s].every((b) => b.inside), `${width} ${s}: keys inside the block`);
    }
    if (width === 375) assert.deepEqual(m.wrapShown, [true, true, false], "375: the two long blocks overflow and offer the wrap key");
  }
});

test("code keys come before their code in Tab order, and each scrolling block has its own name", async () => {
  const m = await at("/codes", 375, () => {
    const stops = [...document.querySelectorAll(".prose button:not([hidden]), .prose [tabindex='0']")];
    return {
      order: stops.map((e) => (e.matches("pre") ? "pre" : "key")),
      names: [...document.querySelectorAll(".prose [role=region]")].map((e) => e.getAttribute("aria-label")),
    };
  });
  // Two blocks overflow at 375: wrap and copy keys, then the code, per block; the one-liner only copies.
  assert.deepEqual(m.order, ["key", "key", "pre", "key", "key", "pre", "key"], "the keys sit before the code they act on");
  assert.equal(m.names.length, 2, `two scrolling blocks: ${m.names}`);
  assert.deepEqual(m.names, ["Code 1, scrolls sideways", "Code 2, scrolls sideways"], "two scrolling blocks are numbered (locale text)");
  // A lone scrolling block keeps the plain name: numbers count scrolling blocks, not all of them.
  const one = await at("/one-code", 375, () => [...document.querySelectorAll(".prose [role=region]")].map((e) => e.getAttribute("aria-label")));
  assert.deepEqual(one, ["Code, scrolls sideways"]);
});

test("line numbers: three lines and up, never copied or selected, a gutter as wide as the last number", async () => {
  const m = await at("/numbered", 375, async () => {
    const copied = [];
    Object.defineProperty(navigator, "clipboard", { value: { writeText: async (t) => { copied.push(t); } } });
    const blocks = [...document.querySelectorAll(".prose .code")];
    for (const b of blocks) b.querySelector(".copy").click();
    await new Promise((r) => setTimeout(r, 50));
    const selected = blocks.map((b) => { getSelection().selectAllChildren(b.querySelector("pre > code")); return getSelection().toString(); });
    const gutter = (b) => { const l = b.querySelector(".ln"); return l ? getComputedStyle(l, "::before") : null; };
    return {
      lines: blocks.map((b) => b.querySelectorAll(".ln").length), digits: blocks.map((b) => b.dataset.digits ?? "-"),
      numbers: blocks.map((b) => gutter(b)?.content ?? "-"), widths: blocks.map((b) => parseFloat(gutter(b)?.width ?? 0)),
      painted: !!blocks[1].querySelector(".ln > [class^=tok-]"), copied, selected,
    };
  });
  assert.deepEqual(m.lines, [0, 12, 120, 4], "line spans from three lines, kept through highlighting");
  assert.deepEqual(m.digits, ["-", "2", "3", "1"]);
  assert.deepEqual(m.numbers.map((c) => c.startsWith("counter(ln)")), [false, true, true, false], `numbers drawn, none on a terminal: ${m.numbers}`);
  assert.ok(m.widths[2] > m.widths[1], `a 3-digit gutter is wider than a 2-digit one: ${m.widths}`);
  assert.ok(m.painted, "highlighted tokens sit inside the line spans");
  const want = [numbered.two, numbered.js, numbered.plain, "npm ci\nnpm test"];
  assert.deepEqual(m.copied.map((t) => t.trimEnd()), want, "the copy key gives the code alone, no numbers");
  assert.deepEqual(m.selected.slice(0, 3).map((t) => t.trimEnd()), want.slice(0, 3), "a manual select gives the code alone, no numbers");
});

test("comments are closed: the notice keeps the gap between comments", async () => {
  for (const width of [375, 1440]) {
    const m = await at("/talk", width, () => {
      const li = [...document.querySelectorAll(".comment-list > li")].map((e) => e.getBoundingClientRect());
      const end = document.querySelector(".comment-list ~ .comments-empty").getBoundingClientRect();
      return { between: li[1].top - li[0].bottom, toClosed: end.top - li[1].bottom };
    });
    assert.equal(Math.round(m.toClosed), Math.round(m.between), `${width}: ${m.toClosed}px to the notice, ${m.between}px between comments`);
  }
});
