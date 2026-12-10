// The spring theme's post list, measured in the system Chrome (design audit items 12 and 21):
// every date stays on one line, and a row's title and excerpt share both edges, at phone,
// tablet and desktop widths, in the Writer style (the default; the others are drafts). Vietnamese dates are the
// longest the theme ships ("14 thg 12, 2024"), so the site is Vietnamese.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";
import { d1Exec, quietRoutes, startWorker } from "./harness.mjs";

const T = Date.now();
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const hash = createHash("sha256").update(TOKEN).digest("hex");
const WIDTHS = [375, 768, 1024, 1440];

let worker, browser;
async function api(method, path, body) {
  const res = await fetch(`${worker.url}/api/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${TOKEN}`, origin: worker.url, "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  const raw = await res.text();
  assert.ok(res.ok, `${method} ${path}: ${res.status} ${raw}`);
  return raw ? JSON.parse(raw) : null;
}

before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);`,
  });
  for (const [key, value] of [["site_title", "Plum"], ["site_lang", "vi"], ["site_languages", ["vi"]], ["multilang", "by_lang"]]) {
    await api("PUT", `/settings/${key}`, { value });
  }
  // Two-digit day and month: the widest date. A short title beside a long excerpt shows any
  // gap between the two boxes.
  const days = [[2024, 12, 14], [2024, 11, 28], [2025, 1, 1]];
  for (const [i, [y, m, d]] of days.entries()) {
    await api("POST", "/posts", {
      lang: "vi", slug: `bai-${i}`, status: "published", published_at: Date.UTC(y, m - 1, d, 12),
      title: i === 1 ? "Short" : "A fairly long title to see where it breaks inside the column",
      excerpt: "An excerpt just long enough to run the full width of the text column and wrap onto one more line for good measure.",
      markdown: "Words.",
    });
  }
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await worker?.stop();
});

// Per row: how many lines the date takes, and the title and excerpt box edges.
async function measure(width) {
  const page = await browser.newPage({ viewport: { width, height: 900 } });
  try {
    await page.goto(`${worker.url}/`, { waitUntil: "networkidle" });
    await page.evaluate(() => document.fonts.ready);
    // The widened date column hangs into the margin on wide screens: it must not push the page sideways.
    const overflow = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
    assert.ok(overflow <= 0, `${width}px: the page scrolls sideways by ${overflow}px`);
    return await page.$$eval(".entry", (rows) =>
      rows.map((row) => {
        const box = (sel) => row.querySelector(sel).getBoundingClientRect();
        const time = row.querySelector(".meta time");
        const t = box(".entry-title"), e = box(".excerpt");
        // One rect per line of text; the element's own box is one rect however it wraps.
        const range = document.createRange();
        range.selectNodeContents(time);
        const lines = new Set([...range.getClientRects()].map((r) => Math.round(r.top))).size;
        return { date: time.textContent, dateLeft: time.getBoundingClientRect().left, lines, title: [t.left, t.right], excerpt: [e.left, e.right] };
      }),
    );
  } finally {
    await page.close();
  }
}

for (const style of ["writer"]) {
  test(`${style}: dates on one line; title and excerpt share both edges`, async () => {
    await api("PUT", "/themes/spring/options/style", { value: style });
    const problems = [];
    for (const width of WIDTHS) {
      const rows = await measure(width);
      assert.equal(rows.length, 3, `${width}px rows`);
      for (const r of rows) {
        const at = `${style} ${width}px "${r.date}"`;
        if (r.lines !== 1) problems.push(`${at}: the date wraps onto ${r.lines} lines`);
        if (Math.abs(r.title[0] - r.excerpt[0]) >= 0.5) problems.push(`${at}: left edges title ${r.title[0]} vs excerpt ${r.excerpt[0]}`);
        if (Math.abs(r.title[1] - r.excerpt[1]) >= 0.5) problems.push(`${at}: right edges title ${r.title[1]} vs excerpt ${r.excerpt[1]}`);
      }
    }
    assert.deepEqual(problems, []);
  });
}

// Site width moves the whole frame: the date column hangs into the margin, so a wider column must
// still leave it on screen (and the rows aligned) at desktop widths. The default is 608px.
// The frame's width at 1440px, to prove the PUT changed something.
async function frameWidth() {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  try {
    await page.goto(`${worker.url}/`, { waitUntil: "networkidle" });
    return await page.$eval(".wrap", (el) => el.getBoundingClientRect().width);
  } finally {
    await page.close();
  }
}

for (const value of [480, 1280]) {
  test(`width ${value}: the date column stays on screen and rows stay aligned`, async () => {
    const standard = await frameWidth();
    await api("PUT", "/themes/spring/options/width", { value });
    try {
      const now = await frameWidth();
      assert.ok(value < 608 ? now < standard : now > standard, `${value}: frame ${now}px vs default ${standard}px`);
      const problems = [];
      for (const width of [1024, 1440]) {
        for (const r of await measure(width)) {
          const at = `${value} ${width}px "${r.date}"`;
          if (r.dateLeft < 0) problems.push(`${at}: the date starts at ${r.dateLeft}px, off screen`);
          if (r.lines !== 1) problems.push(`${at}: the date wraps onto ${r.lines} lines`);
          if (Math.abs(r.title[0] - r.excerpt[0]) >= 0.5) problems.push(`${at}: title and excerpt left edges differ`);
        }
      }
      assert.deepEqual(problems, []);
    } finally {
      await api("PUT", "/themes/spring/options/width", { value: 608 });
    }
  });
}

// The header is one row at every width, phones included, with three languages and a long site
// name: the name ends in an ellipsis instead of wrapping, nothing scrolls sideways, and every
// button keeps a 36px key (44px on touch, and a 44px target always). The languages are a submenu in the menu, which opens without JS
// (details/summary) and stays on screen (reader polish, header).
test("header: one row from 320 to 1440 px; languages in the menu", async () => {
  const name = "S\u1ed5 tay c\u1ee7a m\u1ed9t ng\u01b0\u1eddi xem tranh ch\u1eadm r\u00e3i \u1edf nh\u1eefng b\u1ea3o t\u00e0ng xa";
  await api("PUT", "/settings/site_languages", { value: ["vi", "en", "fr"] });
  await api("PUT", "/settings/site_title", { value: name });
  try {
    const problems = [];
    for (const width of [320, 375, 768, 1440]) {
      const page = await browser.newPage({ viewport: { width, height: 700 }, javaScriptEnabled: false });
      try {
        await page.goto(`${worker.url}/`, { waitUntil: "networkidle" });
        await page.evaluate(() => document.fonts.ready);
        const row = await page.evaluate(() => {
          const head = document.querySelector(".site-head");
          const n = head.querySelector(".site-name");
          const targets = [...head.querySelectorAll(".site-name, .icon-btn")].filter((e) => e.offsetParent);
          return {
            height: head.getBoundingClientRect().height,
            overflow: document.documentElement.scrollWidth - innerWidth,
            clipped: n.scrollWidth > n.clientWidth,
            rows: new Set(targets.map((e) => { const r = e.getBoundingClientRect(); return Math.round(r.top + r.height / 2); })).size, // centres: keys are smaller than the name's line
            buttons: targets.length - 1,
            small: targets.filter((e) => e !== n).map((e) => e.getBoundingClientRect()).filter((r) => r.width < 36 || r.height < 36).length, // 36px keys with a mouse, 44px targets via ::after; 44px keys on touch
          };
        });
        const at = `${width}px`;
        if (row.rows !== 1) problems.push(`${at}: the header items sit on ${row.rows} rows`);
        if (Math.round(row.height) !== 64) problems.push(`${at}: the header is ${row.height}px tall`);
        if (row.overflow > 0) problems.push(`${at}: the page scrolls sideways by ${row.overflow}px`);
        if (!row.clipped) problems.push(`${at}: the long name is not cut with an ellipsis`);
        if (row.buttons !== 2) problems.push(`${at}: ${row.buttons} header buttons without JS (search, menu)`);
        if (row.small) problems.push(`${at}: ${row.small} header buttons under 36px`);
        await page.click(".menu > summary");
        await page.click(".menu-sub > summary");
        const menu = await page.evaluate(() => {
          const p = document.querySelector(".menu-panel").getBoundingClientRect();
          const langs = [...document.querySelectorAll(".menu-sub .langs > *")].filter((e) => e.offsetParent);
          return { left: p.left, right: innerWidth - p.right, langs: langs.length, current: langs.filter((e) => e.getAttribute("aria-current")).length };
        });
        if (menu.left < 16 || menu.right < 16) problems.push(`${at}: the menu panel is ${menu.left}px / ${menu.right}px from the edges`);
        if (menu.langs !== 3 || menu.current !== 1) problems.push(`${at}: the language submenu shows ${menu.langs} languages, ${menu.current} current`);
      } finally {
        await page.close();
      }
    }
    assert.deepEqual(problems, []);
  } finally {
    await api("PUT", "/settings/site_title", { value: "Plum" });
    await api("PUT", "/settings/site_languages", { value: ["vi"] });
  }
});

// With JS: the keyboard opens and closes the menu, Esc gives focus back to the button, an outside
// click closes it, and the menu and the search panel are never open together.
test("header menu: keyboard, Esc, outside click, one popover at a time", async () => {
  await api("PUT", "/settings/site_languages", { value: ["vi", "en"] });
  const page = await browser.newPage({ viewport: { width: 1280, height: 700 } });
  // 1280: up to 64rem the search panel covers the header, as designed.
  try {
    await page.goto(`${worker.url}/`, { waitUntil: "networkidle" });
    const state = () => page.evaluate(() => ({
      menu: document.querySelector(".menu").open,
      search: !document.getElementById("search_panel").hidden,
      focus: document.activeElement.matches(".menu > summary"),
    }));
    await page.focus(".menu > summary");
    await page.keyboard.press("Enter");
    assert.deepEqual(await state(), { menu: true, search: false, focus: true }, "Enter opens");
    await page.keyboard.press("Tab");
    const first = await page.evaluate(() => document.activeElement.closest(".menu-panel") !== null);
    assert.ok(first, "Tab moves into the panel");
    await page.keyboard.press("Escape");
    assert.deepEqual(await state(), { menu: false, search: false, focus: true }, "Esc closes, focus on the button");
    await page.keyboard.press(" ");
    assert.equal((await state()).menu, true, "Space opens");
    await page.mouse.click(10, 600);
    assert.equal((await state()).menu, false, "a click outside closes");
    await page.click(".menu > summary");
    await page.click(".search-open");
    assert.deepEqual(await state(), { menu: false, search: true, focus: false }, "search closes the menu");
    await page.click(".menu > summary");
    const s = await state();
    assert.deepEqual(s, { menu: true, search: false, focus: true }, "the menu closes search; focus stays on the menu button");
  } finally {
    await page.close();
    await api("PUT", "/settings/site_languages", { value: ["vi"] });
  }
});

test("table of contents: one left rule, flush rows, nested text indented, hover marks the rule", async () => {
  const long = "A heading long enough to wrap onto a second line in the table of contents on a phone";
  await api("POST", "/posts", {
    lang: "vi", slug: "toc", status: "published", published_at: Date.UTC(2025, 1, 2, 12),
    title: "Toc", excerpt: "Toc.",
    markdown: ["One", long, "Three"].map((h) => `## ${h}\n\nWords.\n\n### ${h} child\n\nWords.`).join("\n\n"),
  });
  const problems = [];
  for (const [width, touch] of [[320, true], [768, false], [1440, false]]) {
    const ctx = await browser.newContext({ viewport: { width, height: 900 }, ...(touch ? { isMobile: true, hasTouch: true } : {}) });
    const page = await ctx.newPage();
    try {
      await page.goto(`${worker.url}/toc`, { waitUntil: "networkidle" });
      const m = await page.evaluate(() => {
        const ol = document.querySelector(".toc > ol"), o = ol.getBoundingClientRect(), cs = getComputedStyle(ol);
        const inner = o.left + parseFloat(cs.borderLeftWidth);
        return {
          rule: [parseFloat(cs.borderLeftWidth), cs.borderLeftStyle, cs.borderLeftColor],
          overflow: document.documentElement.scrollWidth - innerWidth,
          rows: [...ol.querySelectorAll("a")].map((a) => {
            const r = a.getBoundingClientRect();
            return { nested: !!a.closest("ol ol"), left: r.left - inner, right: o.right - r.right, h: r.height, pad: parseFloat(getComputedStyle(a).paddingLeft) };
          }),
        };
      });
      if (m.rule[0] !== 2 || m.rule[1] !== "solid" || /rgba\(.*, 0\)/.test(m.rule[2])) problems.push(`${width}: rule ${m.rule}`);
      if (m.overflow > 0) problems.push(`${width}: page overflows by ${m.overflow}`);
      const min = touch ? 44 : 36;
      for (const [i, r] of m.rows.entries()) {
        if (Math.abs(r.left) > 0.5) problems.push(`${width}: row ${i} starts ${r.left} px off the rule`);
        if (r.right < -0.5) problems.push(`${width}: row ${i} runs ${-r.right} px past the list`);
        if (r.h < min) problems.push(`${width}: row ${i} is ${r.h} px high, under ${min}`);
      }
      const top = m.rows.find((r) => !r.nested), sub = m.rows.find((r) => r.nested);
      if (!(sub.pad > top.pad)) problems.push(`${width}: nested text is not indented (${sub.pad} vs ${top.pad})`);
      if (!touch) {
        // The hovered row lights its own piece of the rule in the accent colour.
        await page.hover(".toc > ol > li:nth-child(2) > a");
        await page.waitForTimeout(300);
        const mark = await page.evaluate(() => {
          const a = document.querySelector(".toc > ol > li:nth-child(2) > a"), b = getComputedStyle(a, "::before");
          const probe = document.createElement("span");
          probe.style.color = "var(--c-accent)";
          document.body.append(probe);
          const accent = getComputedStyle(probe).color;
          probe.remove();
          const o = document.querySelector(".toc > ol").getBoundingClientRect(), r = a.getBoundingClientRect();
          return { bg: b.backgroundColor, accent, left: r.left + parseFloat(b.left) - o.left, w: parseFloat(b.width) };
        });
        if (mark.bg !== mark.accent || Math.abs(mark.left) > 0.5 || mark.w !== 2) problems.push(`${width}: hover marker ${JSON.stringify(mark)}`);
      }
    } finally {
      await ctx.close();
    }
  }
  assert.deepEqual(problems, []);
});

test("post meta and tags: series joins the meta block; tag pills sit close, each with a 44px target", async () => {
  const names = ["Kinh nghiem", "Bao tang", "Cach xem tranh", "Ghi chu", "Hau an tuong", "Lich su nghe thuat the ky muoi chin", "Mau sac", "Phong canh", "Chan dung tu hoa", "Nghe thuat Nhat Ban", "In khac go", "Hoa si Ha Lan"];
  const tags = [];
  for (const [i, name] of names.entries()) tags.push((await api("POST", "/tags", { slug: `mt${i}`, name })).id);
  const series = (await api("POST", "/series", { slug: "slow", title: "Looking slowly" })).id;
  await api("POST", "/posts", {
    lang: "vi", slug: "meta-tags", status: "published", published_at: Date.UTC(2025, 1, 3, 12),
    title: "Meta and tags", excerpt: "Tags.", markdown: "Words.", tags, series_id: series, series_position: 2,
  });
  const problems = [];
  for (const [width, touch] of [[320, true], [768, false], [1440, false]]) {
    const ctx = await browser.newContext({ viewport: { width, height: 900 }, ...(touch ? { isMobile: true, hasTouch: true } : {}) });
    const page = await ctx.newPage();
    try {
      await page.goto(`${worker.url}/meta-tags`, { waitUntil: "networkidle" });
      await page.evaluate(() => document.fonts.ready);
      const m = await page.evaluate(() => {
        const box = (e) => { const r = e.getBoundingClientRect(); return { l: r.left, t: r.top, r: r.right, b: r.bottom, w: r.width, h: r.height }; };
        const meta = document.querySelector(".post-head .meta"), series = document.querySelector(".post-head .series");
        const fm = getComputedStyle(meta), fs = getComputedStyle(series);
        // The link box is the target; the pill is what shows. Old rows have no ::before pill:
        // then the pill is the box itself, with its own fill.
        const chips = [...document.querySelectorAll(".tags a")].map((a) => {
          const r = box(a), c = getComputedStyle(a), pc = getComputedStyle(a, "::before");
          const pillOn = pc.content !== "none" && pc.content !== "normal";
          const off = (v) => (pillOn ? parseFloat(v) || 0 : 0);
          const pill = { t: r.t + off(pc.top), b: r.b - off(pc.bottom), l: r.l + off(pc.left), r: r.r - off(pc.right) };
          pill.h = pill.b - pill.t;
          const x = r.l + r.w / 2;
          return { ...r, pill, bg: (pillOn ? pc : c).backgroundColor, radius: parseFloat((pillOn ? pc : c).borderTopLeftRadius), under: c.textDecorationLine,
            ends: [r.t + 1, r.b - 1].every((y) => document.elementFromPoint(x, y)?.closest(".tags a") === a) };
        });
        return {
          overflow: document.documentElement.scrollWidth - innerWidth,
          metaFont: [fm.fontFamily, fm.fontSize], seriesFont: [fs.fontFamily, fs.fontSize],
          gap: box(series).t - box(meta).b,
          seriesLink: !!series.querySelector("a"), sep: getComputedStyle(series.querySelector("a"), "::before").content,
          chips,
        };
      });
      if (m.overflow > 0) problems.push(`${width}: page overflows by ${m.overflow}`);
      if (m.metaFont.join() !== m.seriesFont.join()) problems.push(`${width}: series type ${m.seriesFont} differs from meta ${m.metaFont}`);
      if (m.gap > 8.5) problems.push(`${width}: series sits ${m.gap} px under the meta line`);
      if (m.sep !== "none" && m.sep !== "normal") problems.push(`${width}: series link has a separator ${m.sep}`);
      if (m.chips.length !== names.length) problems.push(`${width}: ${m.chips.length} chips`);
      for (const [i, c] of m.chips.entries()) {
        if (/rgba\(.*, 0\)|transparent/.test(c.bg)) problems.push(`${width}: chip ${i} has no fill`);
        if (c.radius < c.pill.h / 2 - 0.5 && c.pill.h <= 33) problems.push(`${width}: chip ${i} is not a pill (${c.radius} on ${c.pill.h})`);
        if (c.under !== "none") problems.push(`${width}: chip ${i} is underlined`);
        // The 44px target is the box; what shows of a one-line chip is a 2rem pill, not a 44px block.
        if (names[i].length < 25 && c.pill.h > 33) problems.push(`${width}: chip ${i} shows ${c.pill.h} px high`);
        if (c.w < 43.5 || c.h < 43.5) problems.push(`${width}: chip ${i} target ${c.w}x${c.h}`);
        if (!c.ends) problems.push(`${width}: chip ${i}'s target edges hit something else`);
        for (const d of m.chips.slice(i + 1)) {
          const x = Math.min(c.r, d.r) - Math.max(c.l, d.l), y = Math.min(c.b, d.b) - Math.max(c.t, d.t);
          if (x > 0.5 && y > 0.5) problems.push(`${width}: targets of chips ${i} and ${m.chips.indexOf(d)} overlap`);
        }
      }
      const rows = [...new Set(m.chips.map((c) => Math.round(c.t)))].sort((a, b) => a - b)
        .map((t) => { const row = m.chips.filter((c) => Math.round(c.t) === t); return { t: Math.min(...row.map((c) => c.pill.t)), b: Math.max(...row.map((c) => c.pill.b)) }; });
      // Pills in neighbouring rows sit --tap - 2rem (12px) apart, not the old 44px-plus blocks.
      for (let i = 1; i < rows.length; i++) if (rows[i].t - rows[i - 1].b > 12.5) problems.push(`${width}: ${rows[i].t - rows[i - 1].b} px between tag rows`);
      if (rows.length < 2) problems.push(`${width}: tags fit one row; the test needs them to wrap`);
    } finally {
      await ctx.close();
    }
  }
  assert.deepEqual(problems, []);
});

test("post meta: the byline is its own line at any width; meta links keep 44px targets that do not overlap", async () => {
  // A long author name: on a 480px column it would wrap after the date and start a line with "/".
  const long = "Nguyen Thi Minh Khai Hoang Phuong Thao Lan";
  worker.exec(`UPDATE users SET display_name = '${long}' WHERE id = 1`);
  await api("POST", "/posts", {
    lang: "vi", slug: "meta-long", status: "published", published_at: Date.UTC(2025, 1, 4, 12),
    title: "Meta long", excerpt: "Meta.", markdown: "Words.",
    series_id: (await api("POST", "/series", { slug: "long-author", title: "Long author" })).id, series_position: 1,
  });
  const problems = [];
  try {
    for (const [width, column, touch] of [[375, null, true], [768, null, false], [1440, null, false], [768, 480, false], [1440, 480, false]]) {
      if (column) await api("PUT", "/themes/spring/options/width", { value: column });
      const ctx = await browser.newContext({ viewport: { width, height: 900 }, ...(touch ? { isMobile: true, hasTouch: true } : {}) });
      const page = await ctx.newPage();
      const at = `${width}${column ? ` (column ${column})` : ""}`;
      try {
        await page.goto(`${worker.url}/meta-long`, { waitUntil: "networkidle" });
        await page.evaluate(() => document.fonts.ready);
        const m = await page.evaluate(() => {
          const meta = document.querySelector(".post-head .meta"), by = meta.querySelector(".byline"), date = meta.querySelector("time");
          const bl = by.querySelector("a"), sl = document.querySelector(".post-head .series a");
          const b = bl.getBoundingClientRect(), s = sl.getBoundingClientRect();
          const hit = (x, y) => { const e = document.elementFromPoint(x, y); return e?.closest(".byline a") ? "byline" : e?.closest(".series a") ? "series" : "none"; };
          const bx = b.left + Math.min(20, b.width / 2), sx = s.left + Math.min(20, s.width / 2);
          const meet = document.querySelector(".post-head .series").getBoundingClientRect().top;
          return {
            own: by.getBoundingClientRect().top >= date.getBoundingClientRect().bottom - 0.5,
            sep: getComputedStyle(by, "::before").content,
            // A long name flows on after the label; it never drops whole to the next line.
            flow: bl.getClientRects()[0].top - by.getBoundingClientRect().top,
            // The targets meet at the series line's top: the byline's 44px ends there, the series' starts there.
            byTop: hit(bx, meet - 43), byBelow: hit(bx, b.bottom + 6), byEnd: hit(bx, meet - 1),
            seTop: hit(sx, meet + 1), seEnd: hit(sx, meet + 43),
          };
        });
        if (!m.own) problems.push(`${at}: the byline shares the date's line`);
        if (m.sep !== "none" && m.sep !== "normal") problems.push(`${at}: the byline starts with ${m.sep}`);
        if (m.flow > 1) problems.push(`${at}: the name drops ${m.flow} px below its label`);
        for (const k of ["byTop", "byBelow", "byEnd"]) if (m[k] !== "byline") problems.push(`${at}: ${k} hits ${m[k]}`);
        for (const k of ["seTop", "seEnd"]) if (m[k] !== "series") problems.push(`${at}: ${k} hits ${m[k]}`);
      } finally {
        await ctx.close();
      }
    }
  } finally {
    await api("PUT", "/themes/spring/options/width", { value: 608 });
    worker.exec("UPDATE users SET display_name = 'Olga' WHERE id = 1");
  }
  assert.deepEqual(problems, []);
});

test("after the post: related and pager titles in the list's type, flat newer/older items, one section gap, one heading gap", async () => {
  const tag = (await api("POST", "/tags", { slug: "foot", name: "Foot" })).id;
  for (const [i, title] of ["Foot one, with a title long enough to wrap on a phone", "Foot two", "Foot three"].entries()) {
    await api("POST", "/posts", {
      lang: "vi", slug: `foot-${i}`, status: "published", published_at: Date.UTC(2025, 1, 10 + i, 12),
      title, excerpt: "Foot.", markdown: "Words.", tags: [tag],
    });
  }
  await api("PUT", "/settings/site_per_page", { value: 2 });
  // Comments on, with one approved comment, so the comments section and its form render.
  worker.exec(`INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('site_comments', 'true', 0), ('turnstile_site_key', '"1x00000000000000000000AA"', 0), ('origin', '"${worker.url}"', 0);
    UPDATE posts SET comments_enabled = 1 WHERE slug = 'foot-1';
    INSERT INTO comments (post_id, author_name, body, body_html, status, created_at) SELECT id, 'Lan', 'Nice.', '<p>Nice.</p>', 'approved', ${T} FROM posts WHERE slug = 'foot-1';
    UPDATE site SET content_version = content_version + 1`);
  const problems = [];
  try {
    for (const [width, touch] of [[375, true], [1440, false]]) {
      const ctx = await browser.newContext({ viewport: { width, height: 900 }, ...(touch ? { isMobile: true, hasTouch: true } : {}) });
      // No Turnstile script: the slot must look the same before the widget mounts and when it never does.
      await ctx.route("https://challenges.cloudflare.com/**", (r) => r.abort());
      const page = await ctx.newPage();
      try {
        await page.goto(`${worker.url}/foot-1`, { waitUntil: "networkidle" });
        await page.evaluate(() => document.fonts.ready);
        const m = await page.evaluate(() => {
          const cs = (sel) => { const e = document.querySelector(sel); return e && getComputedStyle(e); };
          const font = (c) => [c.fontFamily, c.fontSize, c.fontWeight].join(" ");
          const rem = parseFloat(getComputedStyle(document.documentElement).fontSize);
          return {
            meta: cs(".post-head .meta").fontFamily,
            rel: [...document.querySelectorAll(".related-list a")].map((a) => { const c = getComputedStyle(a); return { font: font(c), under: c.textDecorationLine, h: a.getBoundingClientRect().height }; }),
            relTime: cs(".related-list time")?.fontFamily,
            pager: [...document.querySelectorAll(".pager a")].map((a) => { const c = getComputedStyle(a); return { font: font(c), under: c.textDecorationLine, label: getComputedStyle(a.querySelector("span")).fontFamily }; }),
            gaps: [".post-foot", ".related", ".comments", ".pager"].map((sel) => parseFloat(cs(sel).marginTop) / rem),
            heads: [".related h2", ".comments h2"].map((sel) => {
              const h = document.querySelector(sel);
              return h && (h.nextElementSibling.getBoundingClientRect().top - h.getBoundingClientRect().bottom) / rem;
            }),
            form: (() => {
              const f = document.querySelector(".comment-form"), list = document.querySelector(".comment-list");
              const slot = f?.querySelector(".turnstile"), c = slot && getComputedStyle(slot);
              return f && {
                gap: (f.getBoundingClientRect().top - list.getBoundingClientRect().bottom) / rem,
                hintFirst: slot.previousElementSibling?.matches(".hint") && slot.previousElementSibling.getBoundingClientRect().bottom <= slot.getBoundingClientRect().top,
                slot: { h: slot.getBoundingClientRect().height, paint: [c.backgroundColor, c.backgroundImage, c.borderTopWidth, c.boxShadow].join(" ") },
              };
            })(),
          };
        });
        if (m.rel.length < 2) problems.push(`${width}: ${m.rel.length} related posts`);
        for (const [i, r] of m.rel.entries()) {
          if (r.font !== m.rel[0].font) problems.push(`${width}: related ${i} type ${r.font}`);
          if (r.under !== "none") problems.push(`${width}: related ${i} is underlined`);
          if (r.h < 43.5) problems.push(`${width}: related ${i} is ${r.h} px high`);
        }
        if (m.relTime !== m.meta) problems.push(`${width}: related dates in ${m.relTime}, meta in ${m.meta}`);
        if (!m.pager.length) problems.push(`${width}: no pager`);
        for (const [i, p] of m.pager.entries()) {
          if (p.font !== m.rel[0]?.font) problems.push(`${width}: pager ${i} type ${p.font}, related ${m.rel[0]?.font}`);
          if (p.under !== "none") problems.push(`${width}: pager ${i} is underlined`);
          if (p.label !== m.meta) problems.push(`${width}: pager ${i} label in ${p.label}`);
        }
        if (m.gaps.some((g) => g !== 3)) problems.push(`${width}: section gaps ${m.gaps} rem, not 3`);
        for (const [i, g] of m.heads.entries()) if (g === null || Math.abs(g - 1.5) > 0.02) problems.push(`${width}: heading ${i} sits ${g} rem above its content, not 1.5`);
        if (!m.form) problems.push(`${width}: no comment form`);
        else {
          if (Math.abs(m.form.gap - 1.5) > 0.02) problems.push(`${width}: the form sits ${m.form.gap} rem under the comments, not 1.5`);
          if (!m.form.hintFirst) problems.push(`${width}: the moderation hint is not right above the Turnstile box`);
          if (m.form.slot.h < 65) problems.push(`${width}: the Turnstile box reserves ${m.form.slot.h} px`);
          if (m.form.slot.paint !== "rgba(0, 0, 0, 0) none 0px none") problems.push(`${width}: the empty Turnstile box is painted: ${m.form.slot.paint}`);
        }
        // Page 2 has both a newer and an older link: flat nav items whose first one's content (its arrow) sits on the column edge.
        await page.goto(`${worker.url}/page/2`, { waitUntil: "networkidle" });
        const o = await page.evaluate(() => {
          const col = document.querySelector("main .posts").getBoundingClientRect().left;
          return [...document.querySelectorAll("nav.older a")].map((a) => {
            const r = a.getBoundingClientRect(), c = getComputedStyle(a);
            return { h: r.height, w: r.width, under: c.textDecorationLine, radius: parseFloat(c.borderTopLeftRadius), text: r.left + parseFloat(c.paddingLeft) - col, arrow: getComputedStyle(a, a.rel === "next" ? "::after" : "::before").content };
          });
        });
        if (o.length !== 2) problems.push(`${width}: ${o.length} newer/older links`);
        for (const [i, a] of o.entries()) {
          if (a.h < 43.5 || a.w < 43.5) problems.push(`${width}: page link ${i} is ${a.w}x${a.h}`);
          if (a.under !== "none") problems.push(`${width}: page link ${i} is underlined`);
          if (a.radius < 9.5) problems.push(`${width}: page link ${i} radius ${a.radius}`);
          if (!/\u2190|\u2192/.test(a.arrow)) problems.push(`${width}: page link ${i} has no arrow (${a.arrow})`);
        }
        if (o[0] && Math.abs(o[0].text) > 1) problems.push(`${width}: the newer link's content starts ${o[0].text} px off the column`);
      } finally {
        await ctx.close();
      }
    }
  } finally {
    await api("PUT", "/settings/site_per_page", { value: 10 });
    worker.exec("UPDATE settings SET value_json = 'false' WHERE key = 'site_comments'; UPDATE site SET content_version = content_version + 1");
  }
  assert.deepEqual(problems, []);
});

// Sidenotes float into the right margin from 76rem, sized by the room beside the column. A wide
// column leaves too little, so they must fall back to the inline toggles instead of overlapping
// the text. Last: its post joins the home list the tests above count.
test("sidenotes: in the margin at 608 on 1440, inline (never over the text) at 1280 on 1440", async () => {
  await api("POST", "/posts", {
    lang: "vi", slug: "notes", status: "published", published_at: Date.UTC(2025, 1, 1, 12),
    title: "Notes", excerpt: "Notes.",
    markdown: "First claim.[^1] Words around it to fill a line or two of the column.\n\nSecond claim.[^2] More words.\n\n[^1]: The first note, long enough to wrap onto a second line in the margin.\n[^2]: The second note.",
  });
  async function notes() {
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
    try {
      await page.goto(`${worker.url}/notes`, { waitUntil: "networkidle" });
      await page.waitForSelector(".has-sidenotes");
      const read = () =>
        page.evaluate(() => {
          const col = document.querySelector(".prose").getBoundingClientRect();
          return {
            col: [col.left, col.right],
            notes: [...document.querySelectorAll(".sidenote")].map((n) => {
              const r = n.getBoundingClientRect();
              return { float: getComputedStyle(n).float, shown: n.getClientRects().length > 0, left: r.left, right: r.right, width: r.width };
            }),
          };
        });
      const closed = await read();
      // A real click where a reader would tap: the button box is 0 high (line-height 0), its
      // hit area is the ::after around it, and margin notes turn its pointer events off.
      const at = await page.$eval(".fnref button", (b) => {
        const r = b.getBoundingClientRect();
        const x = r.left + r.width / 2, y = r.top + r.height / 2;
        return { x, y, hit: document.elementFromPoint(x, y)?.closest(".fnref button") === b };
      });
      await page.mouse.click(at.x, at.y);
      return { closed, hit: at.hit, opened: await read(), innerWidth: 1440 };
    } finally {
      await page.close();
    }
  }
  try {
    const margin = await notes();
    assert.equal(margin.closed.notes.length, 2);
    for (const n of margin.closed.notes) {
      assert.ok(n.shown && ["right", "inline-end"].includes(n.float), `608: a note is not in the margin: ${JSON.stringify(n)}`);
      assert.ok(n.left >= margin.closed.col[1], `608: a note starts at ${n.left}px, inside the column ending at ${margin.closed.col[1]}px`);
      assert.ok(n.right <= margin.innerWidth, `608: a note ends at ${n.right}px, off screen`);
      assert.ok(n.width >= 160, `608: a note is ${n.width}px wide`);
    }

    await api("PUT", "/themes/spring/options/width", { value: 1280 });
    const wide = await notes();
    for (const n of wide.closed.notes) {
      assert.ok(!n.shown, `1280: a closed note shows: ${JSON.stringify(n)}`);
    }
    assert.ok(wide.hit, "1280: the note button is not under the pointer");
    const open = wide.opened.notes[0];
    assert.ok(open.shown && open.float === "none", `1280: the opened note is not inline: ${JSON.stringify(open)}`);
    const [l, r] = wide.opened.col;
    assert.ok(open.left >= l - 0.5 && open.right <= r + 0.5, `1280: the opened note [${open.left}, ${open.right}] leaves the column [${l}, ${r}]`);
  } finally {
    await api("PUT", "/themes/spring/options/width", { value: 608 });
  }
});

// The footer row (decision 2026-12-09-footer-menu): the credit starts at the column's start edge; from 640px the
// menu shares its line and its last text ends where the column ends, like the header icons and the older/newer row
// (#357), its links at their natural width with one equal gap between the texts. Labels differ in length (en, vi), so
// equal gaps prove the links do not sit in fixed-width cells. Under 640px the menu takes its own line under the credit,
// its first text on the start edge, and nothing overflows. Writer and Book are the styles an owner can pick (magazine is a draft, the option refuses it,
// so its sheet is pinned: it may not style the
// footer, or they would move it.
test("writer: the footer row holds the credit and the menu, equal gaps, column edges, no overflow on phones", async () => {
  await api("PUT", "/themes/spring/options/style", { value: "writer" });
  await api("PUT", "/settings/site_languages", { value: ["vi", "en"] });
  // A tag, a series and a post of each language, so the footer lists Tags, Series, Archive and the feed.
  const tag = (await api("POST", "/tags", { slug: "footer-tag", name: "Footer tag" })).id;
  const series = (await api("POST", "/series", { slug: "footer-series", title: "Footer series", description: "" })).id;
  for (const lang of ["vi", "en"]) {
    await api("POST", "/posts", { lang, slug: `foot-${lang}`, status: "published", title: `Foot ${lang}`, markdown: "Words.", tags: [tag], series_id: series });
  }
  try {
    const problems = [];
    for (const path of ["/", "/foot-vi", "/en/", "/en/foot-en"]) {
      for (const width of [320, 375, 640, 768, 1024, 1440]) {
        const page = await browser.newPage({ viewport: { width, height: 900 } });
        try {
          await page.goto(`${worker.url}${path}`, { waitUntil: "networkidle" });
          await page.evaluate(() => document.fonts.ready);
          const m = await page.evaluate(() => {
            const foot = document.querySelector(".site-foot");
            const texts = [...foot.querySelectorAll(".foot-links a")].map((a) => {
              const range = document.createRange();
              range.selectNodeContents(a);
              const r = range.getBoundingClientRect();
              return [r.left, r.right];
            });
            const box = foot.getBoundingClientRect();
            const cs = getComputedStyle(foot);
            const credit = foot.querySelector(".foot-credit").getBoundingClientRect();
            const nav = foot.querySelector(".foot-links").getBoundingClientRect();
            const mid = (r) => (r.top + r.bottom) / 2;
            return { column: box.right - parseFloat(cs.paddingRight), start: box.left + parseFloat(cs.paddingLeft), texts, credit: [credit.left, credit.bottom, mid(credit)], nav: [nav.top, mid(nav)], overflow: document.documentElement.scrollWidth - innerWidth };
          });
          const at = `${path} ${width}px`;
          if (m.texts.length < 4) problems.push(`${at}: only ${m.texts.length} footer links`);
          if (m.overflow > 0) problems.push(`${at}: the page scrolls sideways by ${m.overflow}px`);
          if (Math.abs(m.credit[0] - m.start) > 1) problems.push(`${at}: the credit starts at ${m.credit[0]}px, the column at ${m.start}px`);
          if (width < 640) {
            if (m.nav[0] < m.credit[1] - 1) problems.push(`${at}: the menu is not under the credit`);
            if (Math.abs(m.texts[0][0] - m.start) > 1) problems.push(`${at}: the first link text starts at ${m.texts[0][0]}px, the column at ${m.start}px`);
            continue;
          }
          if (Math.abs(m.credit[2] - m.nav[1]) > 1) problems.push(`${at}: the credit and the menu are not on one line`);
          const gaps = m.texts.slice(1).map((t, k) => t[0] - m.texts[k][1]);
          if (Math.max(...gaps) - Math.min(...gaps) > 1) problems.push(`${at}: uneven gaps ${gaps.map((g) => g.toFixed(1)).join(", ")}`);
          const end = m.texts[m.texts.length - 1][1];
          if (Math.abs(m.column - end) > 1) problems.push(`${at}: the last text ends at ${end}px, the column at ${m.column}px`);
        } finally {
          await page.close();
        }
      }
    }
    assert.deepEqual(problems, []);
  } finally {
    await api("PUT", "/settings/site_languages", { value: ["vi"] });
  }
});

// The language chips on a post (#685): the chips and the screen-reader label inside each stay in the page
// margins, so nothing (not even invisible text) reaches the edge or can scroll the page sideways. Eight
// languages, the zh-Hant chip and the longest name (pt-br), on the three styles' phone widths; Writer and Book.
test("a post's language chips and their labels stay inside the page margins on phones", async () => {
  const langs = ["vi", "en", "fr", "ja", "ko", "zh-hans", "zh-hant", "pt-br"];
  await api("PUT", "/settings/site_languages", { value: langs });
  const rows = langs.map((l, i) => `(${700 + i},'post',700,'${l}','chips-${l}','published',${T - 1000 + i},1,'Chips ${l}','Words.','<p>Words.</p>',${T},${T})`);
  d1Exec(worker.state, `INSERT INTO posts (id,kind,translation_group,lang,slug,status,published_at,author_id,title,markdown,html,created_at,updated_at) VALUES ${rows.join(",")};`);
  try {
    const problems = [];
    for (const style of ["writer", "book"]) {
      await api("PUT", "/themes/spring/options/style", { value: style });
      for (const lang of ["vi", "zh-hant", "en"]) for (const width of [320, 375]) {
        const page = await browser.newPage({ viewport: { width, height: 900 } });
        try {
          await page.goto(`${worker.url}${lang === "vi" ? "" : `/${lang}`}/chips-${lang}`, { waitUntil: "networkidle" });
          await page.evaluate(() => document.fonts.ready);
          const m = await page.evaluate(() => {
            const chips = document.querySelector(".post-head .lang-chips");
            const walk = document.createTreeWalker(chips, NodeFilter.SHOW_TEXT);
            let right = 0, n = 0, left = 1e9;
            for (let t = walk.nextNode(); t; t = walk.nextNode()) {
              const r = document.createRange();
              r.selectNodeContents(t);
              for (const q of r.getClientRects()) { right = Math.max(right, q.right); left = Math.min(left, q.left); n++; }
            }
            return { n, left, right, W: document.documentElement.clientWidth, overflow: document.documentElement.scrollWidth - document.documentElement.clientWidth };
          });
          const at = `${style} ${lang} ${width}px`;
          if (m.n < 14) problems.push(`${at}: only ${m.n} chip texts`);
          if (m.overflow > 0) problems.push(`${at}: the page scrolls sideways by ${m.overflow}px`);
          if (m.right > m.W - 16 + 0.5) problems.push(`${at}: chip text reaches ${m.right.toFixed(1)}px, the margin is at ${m.W - 16}px`);
          if (m.left < 16 - 0.5) problems.push(`${at}: chip text starts at ${m.left.toFixed(1)}px`);
        } finally {
          await page.close();
        }
      }
    }
    assert.deepEqual(problems, []);
  } finally {
    await api("PUT", "/settings/site_languages", { value: ["vi"] });
    await api("PUT", "/themes/spring/options/style", { value: "writer" });
  }
});

for (const draft of ["magazine"]) {
  test(`${draft} (draft): its sheet leaves the footer alone`, () => {
    const css = readFileSync(new URL(`../../themes/spring/styles/${draft}.css`, import.meta.url), "utf8");
    assert.doesNotMatch(css, /site-foot|foot-links/);
  });
}

// Book is offered, so the footer row above holds for it too: its sheet may set the footer's type (a
// face, a size) but never its layout, or the credit and the menu would leave the column's edges.
test("book: its sheet sets the footer's type only, never its layout", () => {
  const css = readFileSync(new URL("../../themes/spring/styles/book.css", import.meta.url), "utf8");
  const rules = [...css.matchAll(/([^{}]*(?:site-foot|foot-links|foot-credit)[^{}]*)\{([^}]*)\}/g)];
  assert.ok(rules.length > 0, "it types the footer");
  for (const [, sel, body] of rules) {
    assert.doesNotMatch(body, /(^|[;\s])(display|flex[-\w]*|justify-[\w-]+|align-[\w-]+|gap|margin[\w-]*|padding[\w-]*|width|order|text-align|position)\s*:/, `${sel.trim()} moves the footer`);
  }
});
