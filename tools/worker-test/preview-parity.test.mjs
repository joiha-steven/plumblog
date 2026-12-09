// The editor's preview is what a reader sees (issue #610, decision 2026-12-09-exact-preview): one
// published post is drawn on the reader's page and in the editor's preview at each device width and in
// both color schemes, and the two screenshots must match. Real Worker, real Chrome.
//
// Threshold: a pixel is different when any channel is off by more than CHANNEL (of 255), which lets
// antialiasing and subpixel text through; the pair fails when more than MAX_SHARE of the pixels differ
// (0.1%: about 1,000 pixels of a 390 x 800 phone, a few letters out of place) or the sizes differ.
// Anything bigger is a layout, color or font difference, which is the point.
import assert from "node:assert/strict";
import { createHash, pbkdf2Sync } from "node:crypto";
import { readFileSync } from "node:fs";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";
import { quietRoutes, startWorker } from "./harness.mjs";

const CHANNEL = 24;
const MAX_SHARE = 0.001;
const DEVICES = { phone: 390, tablet: 768, desktop: 1440 };
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const T = Date.now();
const SETUP_CODE = "setup-code-parity-0123456789";
const OWNER = { login: "Wren", slug: "wren", name: "Wren Owner", password: "correct horse battery" };
const SLUG = "river-notes";
// No emphasis in the sample: the theme's italic faces are `font-display: optional`, which a page
// uses only if the file beat its first paint, so any page, reader's or preview, draws italics by
// the race it ran that time and no screenshot of one is repeatable. Faces with `swap` are compared.
const BODY = [
  "The river ran low that autumn, so the ferry stopped early and the village walked the long way round the hill to the market.",
  "",
  "## Ch\u01b0\u01a1ng m\u1ed9t: nh\u1eefng chuy\u1ebfn \u0111\u00f2 cu\u1ed1i m\u00f9a",
  "",
  "T\u1ed1i \u0111\u00f3 tr\u1eddi m\u01b0a, v\u00e0 ai c\u0169ng k\u1ec3 chuy\u1ec7n c\u0169 b\u00ean b\u1ebfp l\u1eeda. Nh\u1eefng c\u00e2u chuy\u1ec7n ng\u1eafn h\u01a1n con \u0111\u01b0\u1eddng v\u1ec1.",
  "",
  "> A quote that is long enough to wrap onto a second line on a phone, to show the block's margins.",
  "",
  "- apples",
  "- bread",
  "- news from the valley",
  "",
  "1. first",
  "2. second",
  "",
  "| Stop | Minutes |",
  "| --- | --- |",
  "| Ferry | 12 |",
  "| Hill road | 55 |",
  "",
  "Inline `code`, a [link](https://example.com/) and a footnote.[^1]",
  "",
  "```js",
  "const crossing = (low) => (low ? 'walk' : 'ferry');",
  "```",
  "",
  "[^1]: The footnote text.",
  "",
  ...Array.from({ length: 6 }, (_, i) => `Paragraph ${i + 1} says the village kept its lamps lit until the last cart was home, carrying apples, bread and news from the valley.`).flatMap((p) => [p, ""]),
].join("\n");

const en = (() => {
  const out = {};
  let section = "";
  for (const line of readFileSync(new URL("../../locales/en.toml", import.meta.url), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) out[`${section}.${kv[1]}`] = kv[2].replaceAll('\\"', '"');
  }
  return out;
})();
const tx = (key) => {
  assert.ok(en[key], `locale key ${key}`);
  return en[key];
};

let w, browser, cookies, session, postId;
const at = (path = "") => `${w.url.replace("127.0.0.1", "localhost")}${path}`;

before(async () => {
  const hash = createHash("sha256").update(SETUP_CODE).digest("hex");
  w = await startWorker({
    seedSql: (url) => `INSERT INTO settings (key, value_json, updated_at) VALUES
        ('site_id', ${sq(JSON.stringify("site-parity-1"))}, ${T}),
        ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T}),
        ('setup_code_hash', ${sq(JSON.stringify(hash))}, ${T}),
        ('setup_code_expires_at', '${T + 86_400_000}', ${T});`,
  });
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
  const page = await context.newPage();
  await page.goto(at(`/admin/setup?code=${SETUP_CODE}`));
  await page.getByLabel(tx("admin.auth.login")).fill(OWNER.login);
  await page.getByLabel(tx("admin.auth.slug")).fill(OWNER.slug);
  await page.getByLabel(tx("admin.auth.display_name")).fill(OWNER.name);
  await page.getByLabel(tx("admin.auth.password"), { exact: true }).fill(OWNER.password);
  await page.getByLabel(tx("admin.auth.password_repeat")).fill(OWNER.password);
  await page.getByRole("button", { name: tx("admin.auth.create") }).click();
  await page.waitForURL(/\/admin\/$/);
  cookies = await context.cookies();
  session = cookies.find((c) => c.name === "__Host-plumblog_session")?.value;
  assert.ok(session, "signed in");
  await context.close();
  // A Vietnamese site: the page's own chrome (dates, labels) is Vietnamese too, as the preview draws it.
  const set = await fetch(w.url + "/api/v1/settings/site_lang", { method: "PUT", headers: { origin: at(), cookie: `__Host-plumblog_session=${session}`, "content-type": "application/json" }, body: JSON.stringify({ value: "vi" }) });
  assert.ok(set.status === 200 || set.status === 204, String(set.status));
  const res = await fetch(w.url + "/api/v1/posts", {
    method: "POST",
    headers: { origin: at(), cookie: `__Host-plumblog_session=${session}`, "content-type": "application/json" },
    body: JSON.stringify({ lang: "vi", slug: SLUG, title: "Nh\u1eefng chuy\u1ebfn \u0111\u00f2 cu\u1ed1i m\u00f9a", markdown: BODY, status: "published", published_at: T - 86_400_000 * 3 }),
  });
  const json = await res.json();
  assert.equal(res.status, 201, JSON.stringify(json));
  postId = json.id;
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

/** Every font face of the page loaded, not only the ones its text has asked for yet: both sides then draw with the same files. */
const settle = () => Promise.all([...document.fonts].map((f) => f.load().catch(() => {}))).then(() => document.fonts.ready).then(() => undefined);
/** Where the page's last box ends: the same measure on both sides, whatever the viewport height. */
const contentBottom = () => [...document.body.children].reduce((m, el) => Math.max(m, el.getBoundingClientRect().bottom + scrollY), 0);
const SHOT = { animations: "disabled", caret: "hide" };

/** Both pictures are compared in a page of their own (canvas), so no image library is needed. */
async function compare(a, b) {
  const page = await browser.newPage();
  try {
    return await page.evaluate(
      async ([x, y, channel]) => {
        const draw = async (b64) => {
          const img = await createImageBitmap(await (await fetch(`data:image/png;base64,${b64}`)).blob());
          const c = new OffscreenCanvas(img.width, img.height);
          const g = c.getContext("2d");
          g.drawImage(img, 0, 0);
          return { w: img.width, h: img.height, d: g.getImageData(0, 0, img.width, img.height).data };
        };
        const [p, q] = [await draw(x), await draw(y)];
        if (p.w !== q.w || p.h !== q.h) return { sizes: [p.w, p.h, q.w, q.h] };
        let bad = 0;
        let rows = new Set();
        for (let i = 0; i < p.d.length; i += 4) {
          if (Math.abs(p.d[i] - q.d[i]) > channel || Math.abs(p.d[i + 1] - q.d[i + 1]) > channel || Math.abs(p.d[i + 2] - q.d[i + 2]) > channel) {
            bad++;
            rows.add(Math.floor(i / 4 / p.w));
          }
        }
        return { total: p.w * p.h, bad, firstRow: Math.min(...rows), lastRow: Math.max(...rows) };
      },
      [a.toString("base64"), b.toString("base64"), CHANNEL],
    );
  } finally {
    await page.close();
  }
}

for (const [device, width] of Object.entries(DEVICES)) {
  for (const scheme of ["light", "dark"]) {
    test(`the preview and the reader's page match over the whole post at ${device} (${width}px), ${scheme}`, async () => {
      // The reader's page first: its whole height is what the preview must show too.
      const rd = await browser.newContext({ viewport: { width, height: 800 }, locale: "en-US", colorScheme: scheme, serviceWorkers: "block" });
      const rp = await rd.newPage();
      let reader, height, bottom;
      try {
        await rp.goto(at(`/${SLUG}`));
        await rp.evaluate(settle);
        await rp.waitForTimeout(400);
        height = await rp.evaluate(() => document.documentElement.scrollHeight);
        bottom = await rp.evaluate(contentBottom);
        reader = await rp.screenshot({ ...SHOT, fullPage: true });
      } finally {
        await rd.close();
      }
      // The preview: the editor at 1440 wide (so even the desktop frame is not scaled) and tall enough
      // that the frame holds the whole post; the picture is cut to the post's height.
      const ed = await browser.newContext({ viewport: { width: 1440, height: height + 400 }, locale: "en-US", serviceWorkers: "block" });
      await ed.addCookies(cookies);
      const page = await ed.newPage();
      let preview;
      try {
        await page.goto(at(`/admin/posts/${postId}`));
        await page.locator(".cm-content .cm-line").first().waitFor();
        await page.locator(".seg button", { hasText: tx("admin.editor.mode.preview") }).click();
        await page.locator(".pv-bar button", { hasText: tx(`admin.editor.preview_${device}`) }).click();
        await page.locator(".pv-bar button", { hasText: tx(`admin.editor.preview_${scheme}`) }).click();
        const frame = page.locator(".ed-preview iframe.pv-frame:not([data-wait])");
        await frame.waitFor();
        const html = page.frameLocator(".ed-preview iframe.pv-frame:not([data-wait])").locator("html");
        for (let i = 0; i < 100 && (await html.getAttribute("data-theme")) !== scheme; i++) await page.waitForTimeout(50);
        await html.evaluate(settle);
        await page.waitForTimeout(400);
        assert.equal(await frame.evaluate((el) => el.offsetWidth), width, "laid out at the device's width");
        const view = page.locator(".pv-view");
        const box = await view.boundingBox();
        assert.equal(box.width, width, "not scaled at 1440: what is compared is the real size");
        assert.ok(box.height >= height, `the frame (${box.height}) holds the whole post (${height})`);
        const there = await html.evaluate(contentBottom);
        assert.ok(Math.abs(there - bottom) <= 1, `the page ends at ${there}px in the preview and at ${bottom}px on the reader's page`);
        preview = await page.screenshot({ ...SHOT, clip: { x: box.x, y: box.y, width, height } });
      } finally {
        await ed.close();
      }
      const r = await compare(preview, reader);
      // PARITY_DUMP=<dir>: keep both pictures, to see what differs.
      if (process.env.PARITY_DUMP) {
        const { writeFileSync } = await import("node:fs");
        writeFileSync(`${process.env.PARITY_DUMP}/${device}-${scheme}-preview.png`, preview);
        writeFileSync(`${process.env.PARITY_DUMP}/${device}-${scheme}-reader.png`, reader);
      }
      assert.equal(r.sizes, undefined, `sizes differ: ${r.sizes}`);
      assert.ok(r.bad / r.total <= MAX_SHARE, `${r.bad} of ${r.total} pixels differ (${((100 * r.bad) / r.total).toFixed(2)}%, rows ${r.firstRow}-${r.lastRow}); the limit is ${MAX_SHARE * 100}%`);
    });
  }
}
