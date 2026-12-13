// A wrapped ring mark never reaches past the viewport (issue #857): Chrome reserves no end padding
// for a cloned fragment when it breaks a line, so the padding must fit in the gutter. Each ring is
// tried at every wrap position by growing the text before it. A narrower ring must not then touch its
// letters (headings hit the gutter limit first): that is measured on the pixels. Real Worker, system Chrome.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";
import { quietRoutes, startWorker } from "./harness.mjs";

const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const STYLES = ["writer", "book", "magazine"];
const WIDTHS = [320, 375, 768];
const RING = "@@it does not let us call a guess a fact and it never has@@";
// Body text, headings (bigger type, so bigger padding) and one-letter words.
const BODY = [`Lead ${RING} end.`, `## Lead ${RING}`, "Lead @@a b c d e f g h i j k l m n o p q r s t u v w x y z@@ end.", `# Lead ${RING}`].join("\n\n");
// One-line rings, letters with flat sides at both ends.
const HEADS = ["# @@HIM@@", "## @@HIM@@", "# @@WWW@@", "## @@WWW@@"].join("\n\ntext\n\n");

let worker, browser;
before(async () => {
  worker = await startWorker();
  const hash = createHash("sha256").update(TOKEN).digest("hex");
  worker.exec(
    `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, 0, 0);
     INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'ring', '${hash}', 'owner', 0, NULL, NULL);`,
  );
  for (const [slug, markdown] of [["rings", BODY], ["heads", HEADS]]) {
    const res = await fetch(`${worker.url}/api/v1/posts`, {
      method: "POST",
      headers: { authorization: `Bearer ${TOKEN}`, origin: worker.url, "content-type": "application/json" },
      body: JSON.stringify({ lang: "en", slug, title: slug, markdown, status: "published" }),
    });
    assert.equal(res.status, 201, await res.text());
  }
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await worker?.stop();
});

/** The worst reach of any ring fragment past either side of the viewport, over every wrap position. */
async function sweep() {
  await document.fonts.ready;
  const marks = [...document.querySelectorAll('mark[data-form="ring"]')];
  let past = 0, scroll = 0, wrapped = 0;
  for (const m of marks) {
    const lead = m.previousSibling;
    for (let n = 1; n <= 90; n++) {
      lead.textContent = "in it ".repeat(15).slice(0, n) + " ";
      const rects = [...m.getClientRects()];
      if (rects.length > 1) wrapped++;
      for (const r of rects) past = Math.max(past, r.right - innerWidth, -r.left);
      scroll = Math.max(scroll, document.documentElement.scrollWidth - innerWidth);
    }
  }
  return { marks: marks.length, wrapped, past: Math.round(past * 10) / 10, scroll };
}

/** Runs in a blank page: the least distance in CSS px (2x shots) between the ink of two shots. */
async function inkGap(shots) {
  const [blank, stroke, text] = await Promise.all(shots.map(async (b64) => {
    const img = new Image();
    img.src = `data:image/png;base64,${b64}`;
    await img.decode();
    const c = new OffscreenCanvas(img.width, img.height).getContext("2d");
    c.drawImage(img, 0, 0);
    return c.getImageData(0, 0, img.width, img.height);
  }));
  const ink = (d) => {
    const out = [];
    for (let i = 0; i < d.data.length; i += 4) {
      const diff = [0, 1, 2].reduce((n, k) => n + Math.abs(d.data[i + k] - blank.data[i + k]), 0);
      if (diff > 90) out.push([(i / 4) % d.width, Math.floor(i / 4 / d.width)]);
    }
    return out;
  };
  const a = ink(stroke), b = ink(text);
  if (!a.length || !b.length) return -1;
  let best = Infinity;
  for (const [x, y] of a) for (const [u, v] of b) best = Math.min(best, (x - u) ** 2 + (y - v) ** 2);
  return Math.sqrt(best) / 2;
}

/** A ring shot with only its stroke, only its letters, or neither. */
async function ringShot(page, ring, mode) {
  await ring.evaluate((el, m) => {
    el.style.setProperty("color", m === "text" ? "#000" : "transparent", "important");
    if (m === "stroke") el.style.removeProperty("background-image");
    else el.style.setProperty("background-image", "none", "important");
  }, mode);
  return (await page.screenshot({ clip: await ring.boundingBox() })).toString("base64");
}

// Writer draws its ring from the core sheet, which this leaves alone.
for (const style of ["book", "magazine"]) {
  test(`${style}: a heading ring stays clear of its letters on a phone`, async () => {
    const set = await fetch(`${worker.url}/__option?owner=theme&id=spring&key=style`, { method: "POST", body: JSON.stringify(style) });
    assert.equal(set.status, 200, await set.text());
    const context = await browser.newContext({ viewport: { width: 320, height: 812 }, deviceScaleFactor: 2, locale: "en-US", bypassCSP: true, reducedMotion: "reduce" });
    try {
      const page = await context.newPage(), blankPage = await context.newPage();
      await page.goto(`${worker.url}/heads`, { waitUntil: "networkidle" });
      // Only the ring under test may put ink in the shot: no other text, room between the blocks.
      await page.addStyleTag({ content: ".prose *{color:transparent!important} h1,h2,p{margin-block:48px!important}" });
      await page.evaluate(() => document.fonts.ready);
      const rings = await page.locator('mark[data-form="ring"]').all();
      assert.equal(rings.length, 4);
      for (const ring of rings) {
        await ring.scrollIntoViewIfNeeded();
        const shots = [];
        for (const mode of ["blank", "stroke", "text"]) shots.push(await ringShot(page, ring, mode));
        const gap = await blankPage.evaluate(inkGap, shots);
        const name = await ring.evaluate((el) => `${el.parentElement.tagName} ${el.textContent}`);
        assert.ok(gap >= 1, `${style} ${name}: ${gap.toFixed(1)}px between the letters and the ring`);
        await ring.evaluate((el) => el.removeAttribute("style"));
      }
    } finally {
      await context.close();
    }
  });
}

for (const style of STYLES) {
  test(`${style}: no wrapped ring reaches past the viewport`, async () => {
    const set = await fetch(`${worker.url}/__option?owner=theme&id=spring&key=style`, { method: "POST", body: JSON.stringify(style) });
    assert.equal(set.status, 200, await set.text());
    const bad = [];
    for (const width of WIDTHS) {
      const context = await browser.newContext({ viewport: { width, height: 812 }, locale: "en-US", bypassCSP: true });
      try {
        const page = await context.newPage();
        const res = await page.goto(`${worker.url}/rings`, { waitUntil: "load" });
        assert.equal(res.status(), 200);
        const g = await page.evaluate(sweep);
        const at = `${style} at ${width}px`;
        assert.equal(g.marks, 4, at);
        assert.ok(g.wrapped > 0, `${at}: no ring wraps, nothing was measured`);
        if (g.past > 0 || g.scroll > 0) bad.push(`${at}: ${g.past}px past the viewport, scrolls ${g.scroll}px`);
      } finally {
        await context.close();
      }
    }
    assert.deepEqual(bad, []);
  });
}
