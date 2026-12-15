// The split screen in a real browser against the real Worker (decision 2026-12-14-preview-true-size):
// "fit" draws the preview at the pane's own width, unscaled; the two sides stay on the same block
// while either one scrolls and while typing; the divider resizes them; and no reader page carries
// the source line marks. SPLIT_SHOTS=<dir> also writes the screenshots of the UI review.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdirSync } from "node:fs";
import { after, before, test } from "node:test";
import { chromium, webkit } from "playwright-core";
import { quietRoutes, startWorker } from "./harness.mjs";

const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const T = Date.now();
const SETUP_CODE = "setup-code-split-0123456789";
const OWNER = { login: "Wren", slug: "wren", name: "Wren Owner", password: "correct horse battery" };
const PARTS = 8;
const WEBKIT = process.env.SPLIT_ENGINE === "webkit";
/** How far the same block may sit from itself on the other side, in screen pixels. */
const CLOSE = 14;

const filler = (i, n) => `Paragraph ${i}.${n} says the village kept its lamps lit until the last cart was home, carrying apples, bread and news from the valley, and nobody minded the long way round the hill.`;
const body = (pictures) =>
  Array.from({ length: PARTS }, (_, i) =>
    [
      `## Part ${i + 1}`,
      "",
      filler(i + 1, 1),
      "",
      ...(i % 2 === 0 ? [`![A field](${pictures[(i / 2) % pictures.length]})`, ""] : []),
      ...(i === 1 ? ["```js", ...Array.from({ length: 14 }, (_, l) => `const step${l} = walk(${l});`), "```", ""] : []),
      ...(i === 3 ? ["> A quote that wraps onto a second line, to show the block's margins and height.", "", "- apples", "- bread", "- news", ""] : []),
      filler(i + 1, 2),
      "",
      filler(i + 1, 3),
      "",
    ].join("\n"),
  ).join("\n");

let w, browser, cookies, session, postId;
const at = (path = "") => `${w.url.replace("127.0.0.1", "localhost")}${path}`;
const api = (path, init = {}) => fetch(`${w.url}${path}`, { ...init, headers: { origin: at(), cookie: `__Host-plumblog_session=${session}`, ...init.headers } });

before(async () => {
  const hash = createHash("sha256").update(SETUP_CODE).digest("hex");
  w = await startWorker({
    seedSql: (url) => `INSERT INTO settings (key, value_json, updated_at) VALUES
        ('site_id', ${sq(JSON.stringify("site-split-1"))}, ${T}),
        ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T}),
        ('setup_code_hash', ${sq(JSON.stringify(hash))}, ${T}),
        ('setup_code_expires_at', '${T + 86_400_000}', ${T});`,
  });
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
  const page = await context.newPage();
  await page.goto(at(`/admin/setup?code=${SETUP_CODE}`));
  await page.locator("input[autocomplete=username]").first().fill(OWNER.login);
  await page.locator("input[name=slug]").fill(OWNER.slug);
  await page.locator("input[autocomplete=name]").fill(OWNER.name);
  const passwords = page.locator("input[type=password]");
  await passwords.nth(0).fill(OWNER.password);
  await passwords.nth(1).fill(OWNER.password);
  await page.locator("form button[type=submit]").click();
  await page.waitForURL(/\/admin\/$/);
  cookies = await context.cookies();
  session = cookies.find((c) => c.name === "__Host-plumblog_session")?.value;
  assert.ok(session, "signed in");
  // Photographs of different shapes, so blocks differ in height between the two sides.
  const pictures = [];
  for (const [name, width, height, hue] of [["wide", 1600, 700, 120], ["tall", 900, 1200, 30], ["photo", 1500, 1000, 210]]) {
    const b64 = await page.evaluate(([wd, ht, h]) => {
      const c = Object.assign(document.createElement("canvas"), { width: wd, height: ht });
      const g = c.getContext("2d");
      for (let i = 0; i < 7; i++) {
        g.fillStyle = `hsl(${h + i * 9} 45% ${72 - i * 8}%)`;
        g.fillRect(0, (ht / 7) * i, wd, ht / 7 + 1);
      }
      return c.toDataURL("image/png").split(",")[1];
    }, [width, height, hue]);
    const q = new URLSearchParams({ name: `${name}.png`, mime: "image/png", width: String(width), height: String(height), alt: `A ${name} field` });
    const up = await api(`/api/v1/media?${q}`, { method: "POST", body: Buffer.from(b64, "base64") });
    assert.equal(up.status, 201, await up.clone().text());
    pictures.push((await up.json()).src);
  }
  await context.close();
  const res = await api("/api/v1/posts", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ lang: "en", slug: "long-road", title: "The long road to the market", markdown: body(pictures), status: "published", published_at: T - 86_400_000 }),
  });
  const json = await res.json();
  assert.equal(res.status, 201, JSON.stringify(json));
  postId = json.id;
  // SPLIT_ENGINE=webkit: the tests then run in Safari's engine (a local check; CI runs Chrome).
  if (WEBKIT) {
    await browser.close();
    browser = quietRoutes(await webkit.launch());
  }
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

const SHOWN = ".ed-preview iframe.pv-frame:not([data-wait])";

// No fixed sleeps: each wait is for the state the next step needs, counted in the page's own frames.
const frames = (target, n) => target.evaluate((count) => new Promise((done) => { const next = (left) => (left ? requestAnimationFrame(() => next(left - 1)) : done()); next(count); }), n);
/** Waits for `ready`; gives up quietly, so the assertion that follows says what was wrong. */
async function until(page, ready) {
  const end = Date.now() + 10_000;
  while (!(await ready().catch(() => false)) && Date.now() < end) await frames(page, 2);
}
const positions = async (page) => [
  ...(await page.evaluate(() => [document.querySelector(".ed-write").scrollTop, document.querySelector(".ed-write").scrollHeight])),
  ...(await (await frameOf(page)).evaluate(() => [scrollY, document.documentElement.scrollHeight])),
];
/** Both sides unchanged over two frames. */
async function settled(page) {
  let last;
  await until(page, async () => {
    const now = String(await positions(page));
    const same = now === last;
    last = now;
    return same;
  });
}
const frameWidth = (page, px) => page.waitForFunction(([shown, want]) => document.querySelector(shown)?.offsetWidth === (want ?? document.querySelector(".pv-stage").clientWidth), [SHOWN, px]);

/** The editor on the long post, side by side, its preview loaded. */
async function open({ width = 1440, height = 900, lang = "en", scheme = "light", hold } = {}) {
  const context = await browser.newContext({ viewport: { width, height }, locale: "en-US", colorScheme: scheme, serviceWorkers: "block" });
  await context.addCookies([...(WEBKIT ? [] : cookies), { name: "pb_lang", value: lang, url: at("/admin") }]);
  // WebKit keeps no Secure cookie over http, so it goes on each request.
  if (WEBKIT) await context.route("**/*", async (r) => r.fulfill({ response: await r.fetch({ headers: { ...r.request().headers(), cookie: `__Host-plumblog_session=${session}; pb_lang=${lang}` } }) }));
  // `hold`: pictures the preview asks for stay on the way until it resolves.
  if (hold) await context.route(/\/media\/\d+\//, async (r) => (await hold, r.fallback()));
  const page = await context.newPage();
  await page.goto(at(`/admin/posts/${postId}`));
  await page.locator(".cm-content .cm-line").first().waitFor();
  await page.locator(".ed-mid .seg button:nth-child(2)").click();
  await page.locator(SHOWN).waitFor();
  await (await frameOf(page)).evaluate(() => document.fonts.ready);
  await settled(page);
  return { context, page };
}

const frameOf = async (page) => (await (await page.locator(SHOWN).elementHandle()).contentFrame());
/** The screen height the text is read from: under the toolbar. */
const readingY = (page) => page.evaluate(() => document.querySelector(".ed-write").getBoundingClientRect().top + document.querySelector(".tools-wrap").offsetHeight);
/** Where the preview's heading is on the screen, scale included. */
async function previewY(page, part) {
  const box = await page.locator(SHOWN).boundingBox();
  const frame = await frameOf(page);
  const { top, inner } = await frame.evaluate((n) => ({ top: [...document.querySelectorAll("h2")].find((h) => h.textContent === `Part ${n}`).getBoundingClientRect().top, inner: innerWidth }), part);
  return box.y + top * (box.width / inner);
}
const editorY = (page, part) => page.evaluate((n) => [...document.querySelectorAll(".cm-line")].find((l) => l.textContent === `## Part ${n}`)?.getBoundingClientRect().top, part);
/** The heading's line box starts with its space above; the glyphs sit that far down. */
const editorPad = (page, part) => page.evaluate((n) => parseFloat(getComputedStyle([...document.querySelectorAll(".cm-line")].find((l) => l.textContent === `## Part ${n}`)).paddingTop), part);

/** Scrolls the writing side by the wheel until the heading's line is at the reading height. */
async function writeTo(page, part, text = false) {
  const y = await readingY(page);
  await page.mouse.move(200, y + 200);
  for (let i = 0; i < 60; i++) {
    let top = await editorY(page, part);
    if (text && top !== undefined) top += await editorPad(page, part);
    if (top !== undefined && Math.abs(top - y) <= 1) break;
    const before = (await positions(page))[0];
    await page.mouse.wheel(0, top === undefined ? 500 : top - y);
    for (let n = 0; n < 15 && (await positions(page))[0] === before; n++) await frames(page, 2);
    await settled(page);
  }
  await settled(page);
}

/**
 * Both positions stand still: no loop between the two sides, no jitter. The 20 frames also outlast
 * the 200 ms in which one side takes the other's scroll for an echo of its own.
 */
async function still(page) {
  await settled(page);
  const a = await positions(page);
  await frames(page, 20);
  assert.deepEqual(await positions(page), a, "neither side moves on its own");
}

test("fit is the default: the preview is as wide as its pane, unscaled; a wide device says its scale", async () => {
  const { context, page } = await open();
  try {
    const sizes = () => page.evaluate((shown) => ({ frame: document.querySelector(shown).offsetWidth, shownAt: document.querySelector(shown).getBoundingClientRect().width, pane: document.querySelector(".pv-stage").clientWidth, zoom: document.querySelector(".pv-zoom").hidden ? "" : document.querySelector(".pv-zoom").textContent }), SHOWN);
    let s = await sizes();
    assert.equal(s.frame, s.pane);
    assert.equal(s.shownAt, s.pane, "scale 1");
    assert.equal(s.zoom, "");
    await page.locator(".pv-bar .seg:first-child button:nth-child(4)").click();
    await frameWidth(page, 1440);
    s = await sizes();
    assert.equal(s.frame, 1440);
    assert.match(s.zoom, /^\d+%$/);
    await page.locator(".pv-bar .seg:first-child button:nth-child(2)").click();
    await frameWidth(page, 390);
    s = await sizes();
    assert.equal(s.frame, 390);
    assert.equal(s.zoom, "", "a phone fits unscaled");
  } finally {
    await context.close();
  }
});

test("a picture that arrives late moves nothing: the preview holds its room", async () => {
  let release;
  const { context, page } = await open({ hold: new Promise((r) => (release = r)) });
  try {
    const frame = await frameOf(page);
    const measure = () =>
      frame.evaluate(() => ({ page: document.documentElement.scrollHeight, pictures: [...document.querySelectorAll("article img")].map((i) => ({ sized: i.hasAttribute("width") && i.hasAttribute("height"), height: Math.round(i.getBoundingClientRect().height) })) }));
    const before = await measure();
    assert.ok(before.pictures.length > 1, "the long post has pictures");
    assert.ok(before.pictures.every((p) => p.sized && p.height > 100), JSON.stringify(before.pictures));
    release();
    await frame.evaluate(() => Promise.all([...document.images].map((i) => ((i.loading = "eager"), i.decode()))));
    assert.deepEqual(await measure(), before);
  } finally {
    release();
    await context.close();
  }
});

for (const size of [1, 4]) {
  test(`scrolling the writing brings the preview to the same block (size key ${size})`, async () => {
    const { context, page } = await open();
    try {
      await page.locator(`.pv-bar .seg:first-child button:nth-child(${size})`).click();
      await frameWidth(page, size === 4 ? 1440 : null);
      await settled(page);
      for (const part of [2, 4, 6]) {
        // The heading's text, on both sides, at the reading height.
        await writeTo(page, part, true);
        const want = await readingY(page);
        await until(page, async () => Math.abs((await previewY(page, part)) - want) <= CLOSE);
        const got = await previewY(page, part);
        assert.ok(Math.abs(got - want) <= CLOSE, `Part ${part}: the preview shows it at ${got}, the writing at ${want}`);
        await still(page);
      }
    } finally {
      await context.close();
    }
  });
}

test("scrolling the preview brings the writing to the same block", async () => {
  const { context, page } = await open();
  try {
    await still(page);
    for (const part of [3, 7, 2]) {
      const want = await readingY(page);
      const top = (await page.locator(SHOWN).boundingBox()).y;
      const frame = await frameOf(page);
      await frame.evaluate(([n, off]) => window.scrollTo({ top: [...document.querySelectorAll("h2")].find((h) => h.textContent === `Part ${n}`).getBoundingClientRect().top + scrollY - off, behavior: "instant" }), [part, want - top]);
      await until(page, async () => Math.abs((await editorY(page, part)) + (await editorPad(page, part)) - want) <= CLOSE);
      const got = (await editorY(page, part)) + (await editorPad(page, part));
      assert.ok(got !== undefined && Math.abs(got - want) <= CLOSE, `Part ${part}: the writing shows it at ${got}, the preview is read at ${want}`);
      await still(page);
    }
  } finally {
    await context.close();
  }
});

test("the preview scrolled to its very top brings the writing to its top", async () => {
  const { context, page } = await open();
  try {
    await still(page);
    const scrollTop = async () => (await positions(page))[0];
    // Away from the top by the preview's own scroll, then back: the last step has nothing below it.
    await (await frameOf(page)).evaluate(() => window.scrollTo({ top: 1500, behavior: "instant" }));
    await until(page, async () => (await scrollTop()) > 300);
    assert.ok((await scrollTop()) > 300, "the writing followed down");
    await still(page);
    await (await frameOf(page)).evaluate(() => window.scrollTo({ top: 0, behavior: "instant" }));
    await until(page, async () => (await scrollTop()) === 0);
    assert.equal(await scrollTop(), 0);
    await still(page);
  } finally {
    await context.close();
  }
});

test("typing keeps the caret's block in view in the preview", async () => {
  const { context, page } = await open();
  try {
    await writeTo(page, 3);
    // A paragraph below a picture, which is taller in the preview than in the text.
    const line = page.locator(".cm-line", { hasText: "Paragraph 3.2" });
    await line.click();
    await page.keyboard.press("End");
    await page.keyboard.type(" Freshly typed.");
    await page.frameLocator(SHOWN).getByText("Freshly typed.").waitFor();
    const typed = async () =>
      (await frameOf(page)).evaluate(() => {
        const b = [...document.querySelectorAll("p")].find((x) => x.textContent.includes("Freshly typed.")).getBoundingClientRect();
        return { top: b.top, bottom: b.bottom, view: innerHeight };
      });
    await until(page, async () => {
      const b = await typed();
      return b.top >= 0 && b.top < b.view;
    });
    const r = await typed();
    assert.ok(r.top >= 0 && r.top < r.view, `the typed paragraph is in view (${JSON.stringify(r)})`);
  } finally {
    await context.close();
  }
});

test("the divider resizes both sides, and the width is remembered", async () => {
  const { context, page } = await open();
  try {
    const widths = () => page.evaluate(() => [document.querySelector(".ed-write").offsetWidth, document.querySelector(".ed-preview").offsetWidth]);
    assert.deepEqual(await widths(), [720, 720]);
    const bar = await page.locator(".ed-divider").boundingBox();
    await page.mouse.move(bar.x, 450);
    await page.mouse.down();
    // Across the preview's frame, which must not swallow the pointer.
    await page.mouse.move(900, 450, { steps: 8 });
    await page.mouse.up();
    assert.deepEqual(await widths(), [900, 540]);
    await page.mouse.move(900, 450);
    await page.mouse.down();
    await page.mouse.move(10, 450, { steps: 8 });
    await page.mouse.up();
    assert.deepEqual(await widths(), [400, 1040], "the writing column's minimum");
    const tools = await page.evaluate(() => [document.querySelector(".tools").getBoundingClientRect().left, document.querySelector(".tools").getBoundingClientRect().right]);
    assert.ok(tools[0] >= 0 && tools[1] <= 400, `the whole toolbar stays in the narrow column: ${tools}`);
    await page.mouse.move(400, 450);
    await page.mouse.down();
    await page.mouse.move(900, 450, { steps: 8 });
    await page.mouse.up();
    await frameWidth(page, null);
    assert.equal(await page.evaluate((shown) => document.querySelector(shown).offsetWidth, SHOWN), await page.evaluate(() => document.querySelector(".pv-stage").clientWidth));
    await page.reload();
    await page.locator(".cm-content .cm-line").first().waitFor();
    await page.locator(".ed-mid .seg button:nth-child(2)").click();
    await page.locator(SHOWN).waitFor();
    assert.deepEqual(await widths(), [900, 540]);
    await page.locator(".ed-divider").dblclick();
    assert.deepEqual(await widths(), [720, 720]);
  } finally {
    await context.close();
  }
});

test("only the editor's preview carries source line marks, never the reader's page", async () => {
  const reader = await (await fetch(`${w.url}/long-road`)).text();
  assert.match(reader, /Part 8/);
  assert.doesNotMatch(reader, /data-src-line/);
  const preview = await api("/api/preview", { method: "POST", headers: { "content-type": "application/x-www-form-urlencoded" }, body: new URLSearchParams({ title: "t", body: "## Part 1\n\ntext\n" }).toString() });
  assert.match(await preview.text(), /<h2 data-src-line="1"/);
});

const SHOTS = process.env.SPLIT_SHOTS;
test("UI review shots", { skip: !SHOTS }, async () => {
  mkdirSync(SHOTS, { recursive: true });
  for (const [width, height] of [[1024, 768], [1440, 900], [1920, 1080]]) {
    for (const scheme of ["light", "dark"]) {
      for (const lang of ["en", "vi"]) {
        const { context, page } = await open({ width, height, scheme, lang });
        try {
          for (const [i, part] of [2, 4, 7].entries()) {
            await writeTo(page, part, true);
            await page.screenshot({ path: `${SHOTS}/${width}-${scheme}-${lang}-${i + 1}.png` });
          }
          // The preview at a phone's and a tablet's width (375 and 768 px reviews): pictures keep their shape.
          if (width === 1440) {
            for (const [key, px] of [[2, 390], [3, 768]]) {
              await page.locator(`.pv-bar .seg:first-child button:nth-child(${key})`).click();
              await frameWidth(page, px);
              await settled(page);
              await page.screenshot({ path: `${SHOTS}/${width}-${scheme}-${lang}-preview-${px}.png` });
            }
          }
          if (width === 1440 && lang === "en") {
            await page.locator(".pv-bar .seg:first-child button:nth-child(4)").click();
            await frameWidth(page, 1440);
            await settled(page);
            await page.screenshot({ path: `${SHOTS}/${width}-${scheme}-${lang}-desktop-scaled.png` });
            await page.locator(".ed-divider").focus();
            await page.screenshot({ path: `${SHOTS}/${width}-${scheme}-${lang}-divider-focus.png` });
          }
        } finally {
          await context.close();
        }
      }
    }
  }
});
