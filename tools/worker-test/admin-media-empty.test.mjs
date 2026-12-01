// An empty media library (real Worker, D1, R2, system Chrome), issue #282: from 1100 px the details
// column is reserved (#258), so while there is nothing to pick it says what it is for instead of
// standing blank; the first upload then fills the grid without moving anything (layout shift 0,
// grid width unchanged).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { deflateSync, crc32 } from "node:zlib";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";
import { quietRoutes, startWorker } from "./harness.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const sha = (s) => createHash("sha256").update(s).digest("hex");
const OWNER = randomBytes(32).toString("base64url");
/** A `[admin.media]` string from locales/<lang>.toml (the repo keeps non-English text there only). */
const media = (lang, key) => {
  let section = "";
  for (const line of readFileSync(new URL(`../../locales/${lang}.toml`, import.meta.url), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (section === "admin.media" && kv?.[1] === key) return kv[2].replaceAll('\\"', '"');
  }
  assert.fail(`no admin.media.${key} in ${lang}`);
};

/** A plain-colour PNG the browser can decode. */
function png(width, height, [r, g, b]) {
  const chunk = (type, data) => {
    const head = Buffer.alloc(8);
    head.writeUInt32BE(data.length);
    head.write(type, 4, "latin1");
    const crc = Buffer.alloc(4);
    crc.writeUInt32BE(crc32(Buffer.concat([head.subarray(4), data])));
    return Buffer.concat([head, data, crc]);
  };
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr.set([8, 2, 0, 0, 0], 8);
  const row = Buffer.concat([Buffer.from([0]), Buffer.from(Array.from({ length: width }, () => [r, g, b]).flat())]);
  const raw = Buffer.concat(Array.from({ length: height }, () => row));
  return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk("IHDR", ihdr), chunk("IDAT", deflateSync(raw)), chunk("IEND", Buffer.alloc(0))]);
}

const seedFor = (url) => `
  INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
    (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
  INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(sha(OWNER))}, 1, ${T}, ${T + 29 * DAY});
  INSERT INTO settings (key, value_json, updated_at) VALUES
    ('site_id', ${sq(JSON.stringify("site-media-empty"))}, ${T}),
    ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T});`;

let w, browser;
const at = (path = "") => `${w.url.replace("127.0.0.1", "localhost")}${path}`;
// A folder: also save screenshots there (PR evidence); unset in CI.
const SHOTS = process.env.MEDIA_EMPTY_SHOTS;

before(async () => {
  w = await startWorker({ seedSql: seedFor });
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

async function open(width, { scheme = "light", lang = "en" } = {}) {
  const context = await browser.newContext({ viewport: { width, height: 900 }, locale: "en-US", timezoneId: "UTC", colorScheme: scheme });
  await context.addCookies([
    { name: COOKIE, value: OWNER, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" },
    { name: "pb_lang", value: lang, domain: "localhost", path: "/" },
  ]);
  await context.addInitScript(() => {
    window.__shifts = [];
    // Each shift with what moved, so a failure names the element instead of only a score.
    const what = (n) => (n?.nodeType === 1 ? `${n.tagName.toLowerCase()}.${[...n.classList].join(".")}` : (n?.nodeName ?? "?"));
    new PerformanceObserver((l) => l.getEntries().forEach((e) => e.hadRecentInput || window.__shifts.push({ value: e.value, moved: e.sources.map((x) => what(x.node)).join(" ") }))).observe({ type: "layout-shift", buffered: true });
  });
  const page = await context.newPage();
  const problems = [];
  page.on("pageerror", (e) => problems.push(`page error: ${e}`));
  return { context, page, problems };
}

/** The details column's rule (its left border) reaches the bottom of the screen, and the page does not scroll for it. */
async function assertFullRule(page, state) {
  const m = await page.evaluate(() => {
    const i = document.querySelector(".inspector").getBoundingClientRect();
    const sc = document.querySelector(".main");
    return { bottom: Math.round(i.bottom), vh: innerHeight, border: getComputedStyle(document.querySelector(".inspector")).borderInlineStartWidth, extra: sc.scrollHeight - sc.clientHeight };
  });
  assert.equal(m.border, "1px", `${state}: the column has its rule`);
  assert.ok(m.bottom >= m.vh, `${state}: the rule stops at ${m.bottom} px of a ${m.vh} px screen`);
  return m;
}

/** The element's text as a reader sees it: empty when it is hidden. */
const seen = (page, sel) => page.locator(sel).evaluate((e) => (e.checkVisibility() ? e.innerText.trim() : ""));

async function shots(kind, ready) {
  for (const width of [1100, 1440])
    for (const scheme of ["light", "dark"])
      for (const lang of ["en", "vi"]) {
        const { context, page } = await open(width, { scheme, lang });
        try {
          await page.goto(at("/admin/media"));
          await page.locator(ready).first().waitFor();
          await page.waitForTimeout(500);
          await page.screenshot({ path: `${SHOTS}/${kind}-${width}-${scheme}-${lang}.png` });
        } finally {
          await context.close();
        }
      }
}

// These run first: the library stays empty until the upload tests below.
for (const width of [1100, 1440]) {
  test(`at ${width}px an empty library's details column says what it is for, not a blank column`, async () => {
    const { context, page, problems } = await open(width);
    try {
      await page.goto(at("/admin/media"));
      await page.locator(".media .empty").waitFor();
      assert.equal(await page.locator(".media .tile").count(), 0, "the library is empty");
      assert.equal(await seen(page, ".inspector"), "A picture's details show here.");
      const box = await page.locator(".inspector").boundingBox();
      assert.ok(box && box.width > 200, `the column is there (${box?.width} px wide)`);
      await assertFullRule(page, "empty");
      // The drop hint lines up with the empty state's column, as it does below a grid.
      const drop = await page.locator(".drop-hint").boundingBox();
      const main = await page.locator(".media-main").boundingBox();
      const pad = await page.locator(".media-body").evaluate((e) => parseFloat(getComputedStyle(e).paddingLeft));
      assert.equal(Math.round(drop.x), Math.round(main.x + pad), "the drop hint starts at the gutter, not twice in");
      assert.deepEqual(problems, []);
    } finally {
      await context.close();
    }
  });
}

test("in Vietnamese the empty library's details column says it in Vietnamese", async () => {
  const { context, page } = await open(1440, { lang: "vi" });
  try {
    await page.goto(at("/admin/media"));
    await page.locator(".media .empty").waitFor();
    assert.equal(await seen(page, ".inspector"), media("vi", "details_hint"));
    assert.notEqual(media("vi", "details_hint"), media("en", "details_hint"), "a Vietnamese text, not the fallback");
  } finally {
    await context.close();
  }
});

if (SHOTS) test("screenshots: empty library", () => shots("empty", ".media .empty"));

for (const width of [1100, 1440]) {
  test(`at ${width}px the first upload into an empty library moves nothing and keeps the grid's width`, async () => {
    // Each width starts from an empty library again.
    w.exec("DELETE FROM media");
    const { context, page, problems } = await open(width);
    try {
      await page.goto(at("/admin/media"));
      await page.locator(".media .empty").waitFor();
      await page.waitForTimeout(1000);
      const mainW = () => page.locator(".media-main").evaluate((e) => Math.round(e.getBoundingClientRect().width));
      const before = await mainW();
      // Only what the upload moves counts.
      await page.evaluate(() => (window.__shifts = []));
      await page.locator(".up-add input[type=file]").setInputFiles([{ name: `first-${width}.png`, mimeType: "image/png", buffer: png(40, 30, [196, 86, 31]) }]);
      await page.locator(".media .tile img").first().waitFor({ timeout: 90_000 });
      await page.locator(".tray").waitFor({ state: "hidden", timeout: 90_000 });
      await page.waitForTimeout(1500);
      const shifts = await page.evaluate(() => window.__shifts);
      const total = shifts.reduce((s, x) => s + x.value, 0);
      assert.equal(total, 0, `layout shift ${total.toFixed(4)}: ${shifts.map((s) => `${s.value.toFixed(4)} ${s.moved}`).join("; ")}`);
      assert.equal(await mainW(), before, "the grid keeps its width");
      assert.equal(await seen(page, ".inspector"), "Pick a picture to see its details.");
      await assertFullRule(page, "one picture");
      // A short library does not make the page scroll for the column.
      assert.equal(await page.locator(".main").evaluate((e) => e.scrollHeight - e.clientHeight), 0, "no scroll for one picture");
      await page.locator(".media .tile").first().click();
      await page.locator(".insp-card").waitFor();
      await assertFullRule(page, "a picture open");
      assert.deepEqual(problems, []);
    } finally {
      await context.close();
    }
  });
}

if (SHOTS) test("screenshots: one picture", () => shots("one", ".media .tile img"));
