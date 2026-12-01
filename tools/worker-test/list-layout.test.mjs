// The spring theme's post list, measured in the system Chrome (design audit items 12 and 21):
// every date stays on one line, and a row's title and excerpt share both edges, at phone,
// tablet and desktop widths, in the Writer style (the default; the others are drafts). Vietnamese dates are the
// longest the theme ships ("14 thg 12, 2024"), so the site is Vietnamese.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";
import { quietRoutes, startWorker } from "./harness.mjs";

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
}

before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);`,
  });
  for (const [key, value] of [["site_title", "Plum"], ["site_lang", "vi"], ["site_languages", ["vi"]]]) {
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
// still leave it on screen (and the rows aligned) at desktop widths.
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

for (const value of ["narrow", "wide"]) {
  test(`width ${value}: the date column stays on screen and rows stay aligned`, async () => {
    const standard = await frameWidth();
    await api("PUT", "/themes/spring/options/width", { value });
    try {
      const now = await frameWidth();
      assert.ok(value === "narrow" ? now < standard : now > standard, `${value}: frame ${now}px vs standard ${standard}px`);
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
      await api("PUT", "/themes/spring/options/width", { value: "standard" });
    }
  });
}
