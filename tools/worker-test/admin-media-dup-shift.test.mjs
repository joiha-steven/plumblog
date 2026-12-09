// Uploading a picture the library already has (real Worker, D1, R2, system Chrome): Media opens that
// picture's details by itself, and nothing already on screen moves (layout shift 0). From 1100 px the
// details column is always there, so opening it never narrows the grid (issue #258). A picture used
// in posts fills its reserved "used in" row with post chips, also without moving anything (#282).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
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
    ('site_id', ${sq(JSON.stringify("site-media-dup"))}, ${T}),
    ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T});`;

let w, browser;
const at = (path = "") => `${w.url.replace("127.0.0.1", "localhost")}${path}`;
const HARBOUR = png(40, 30, [196, 86, 31]);
const QUAY = png(36, 24, [31, 120, 196]);

before(async () => {
  w = await startWorker({ seedSql: seedFor });
  // A grid with more than one row at every width, and the picture that will be sent again.
  for (const [name, width, height, body] of Array.from({ length: 11 }, (_, i) => [`base-${i}.png`, 20 + i, 20, png(20 + i, 20, [i * 20, 60, 120])])) {
    const q = new URLSearchParams({ name, mime: "image/png", width: String(width), height: String(height) });
    const res = await fetch(`${w.url}/api/v1/media?${q}`, { method: "POST", headers: { origin: at(), cookie: `${COOKIE}=${OWNER}`, "content-type": "image/png" }, body });
    assert.equal(res.status, 201, await res.clone().text());
  }
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
  // The picture sent again later goes up through the admin, as the owner would have: what the
  // library compares is what the browser sends, not these bytes.
  const { context, page } = await open(1440);
  for (const [name, buffer] of [["harbour.png", HARBOUR], ["quay.png", QUAY]]) {
    await page.locator(".up-add input[type=file]").setInputFiles([{ name, mimeType: "image/png", buffer }]);
    await page.locator(".tray").waitFor({ state: "attached", timeout: 30_000 });
    await page.locator(".tray").waitFor({ state: "hidden", timeout: 90_000 });
  }
  await context.close();
  // quay.png is used in two posts, so its details show post chips.
  const quay = w.query("SELECT id FROM media ORDER BY id DESC LIMIT 1")[0].id;
  w.exec(`INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) VALUES
      (901, 'post', 901, 'en', 'quay-one', 'published', ${T}, 1, 'Quay one', 'q', 'q', ${T}, ${T}),
      (902, 'post', 902, 'en', 'quay-two', 'published', ${T}, 1, 'Quay two', 'q', 'q', ${T}, ${T});
    INSERT INTO post_media (post_id, media_id) VALUES (901, ${quay}), (902, ${quay});`);
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

async function open(width) {
  const context = await browser.newContext({ viewport: { width, height: 900 }, locale: "en-US", timezoneId: "UTC" });
  await context.addCookies([{ name: COOKIE, value: OWNER, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
  await context.addInitScript(() => {
    window.__shifts = [];
    // Each shift with what moved, so a failure names the element instead of only a score.
    const what = (n) => (n?.nodeType === 1 ? `${n.tagName.toLowerCase()}.${[...n.classList].join(".")}` : (n?.nodeName ?? "?"));
    new PerformanceObserver((l) => l.getEntries().forEach((e) => e.hadRecentInput || window.__shifts.push({ value: e.value, moved: e.sources.map((x) => what(x.node)).join(" ") }))).observe({ type: "layout-shift", buffered: true });
  });
  const page = await context.newPage();
  const problems = [];
  page.on("pageerror", (e) => problems.push(`page error: ${e}`));
  await page.goto(at("/admin/media"));
  await page.locator(".media .tile img").first().waitFor();
  await page.waitForTimeout(1000);
  return { context, page, problems };
}

const CASES = [
  { what: "an unused picture", name: "harbour.png", buffer: HARBOUR, usage: /not used/i },
  { what: "a picture used in posts", name: "quay.png", buffer: QUAY, usage: /Post #901[\s\S]*Post #902/ },
];
for (const c of CASES) for (const width of [375, 768, 1440]) {
  test(`at ${width}px ${c.what} already in the library opens its details, and nothing on screen moves`, async () => {
    const { context, page, problems } = await open(width);
    try {
      // Only what the upload moves counts: the page's own loading is other tests' business.
      await page.evaluate(() => (window.__shifts = []));
      await page.locator(".up-add input[type=file]").setInputFiles([{ name: `again-${c.name}`, mimeType: "image/png", buffer: c.buffer }]);
      await page.locator(".up-row.is-dup").waitFor({ state: "attached", timeout: 90_000 });
      await page.locator(".insp-card .kv dd").first().waitFor({ timeout: 30_000 });
      assert.equal(await page.locator(".insp-title b").innerText(), c.name, "the existing picture is the one opened");
      // The usage row has its answer (chips or the unused note), so its shift is in the measure.
      await page.locator(".insp-card .usage").filter({ hasText: c.usage }).waitFor({ timeout: 30_000 });
      await page.waitForTimeout(1500);
      const shifts = await page.evaluate(() => window.__shifts);
      const total = shifts.reduce((s, x) => s + x.value, 0);
      assert.equal(total, 0, `layout shift ${total.toFixed(4)}: ${shifts.map((s) => `${s.value.toFixed(4)} ${s.moved}`).join("; ")}`);
      assert.deepEqual(problems, []);
    } finally {
      await context.close();
    }
  });
}

test("at 1440px the grid keeps its width whether a picture is open or not, and the empty column says what it is for", async () => {
  const { context, page } = await open(1440);
  try {
    const gridW = () => page.locator(".media-main").evaluate((e) => Math.round(e.getBoundingClientRect().width));
    const closed = await gridW();
    assert.match(await page.locator(".inspector").innerText(), /Pick an item to see its details/);
    await page.locator(".media .tile").first().click();
    await page.locator(".insp-card").waitFor();
    assert.equal(await gridW(), closed, "opening the details leaves the grid as it was");
    // A grid taller than the screen, scrolled to its end: the sticky column's rule still runs from
    // under the header to the bottom of the screen.
    await page.locator(".main").evaluate((e) => e.scrollTo(0, e.scrollHeight));
    await page.waitForTimeout(300);
    const rule = await page.evaluate(() => {
      const i = document.querySelector(".inspector").getBoundingClientRect();
      const sc = document.querySelector(".main");
      return { top: Math.round(i.top), bottom: Math.round(i.bottom), vh: innerHeight, scrolled: sc.scrollTop, head: Math.round(document.querySelector(".head").getBoundingClientRect().height) };
    });
    assert.ok(rule.scrolled > 0, "the grid scrolls at 1440 x 900");
    assert.ok(rule.top <= rule.head && rule.bottom >= rule.vh, `scrolled: rule ${rule.top}-${rule.bottom} px of ${rule.vh}, header ${rule.head}`);
    await page.locator(".main").evaluate((e) => e.scrollTo(0, 0));
    await page.keyboard.press("Escape");
    await page.locator(".insp-card").waitFor({ state: "detached" });
    assert.equal(await gridW(), closed, "closing it too");
    assert.match(await page.locator(".inspector").innerText(), /Pick an item to see its details/);
  } finally {
    await context.close();
  }
});
