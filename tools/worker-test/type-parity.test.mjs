// The editor types like the reader (#610): for every Spring style, with the system-fonts switch off
// and on, at a phone, a tablet and a desktop width, the computed font family, size, weight and
// line height of each element kind in the admin's editor equal what the reader's page computes
// for the same text, and so does the width of a paragraph (the measure). The specimen post has
// every element; the reader reads it at /specimen, the editor opens it as the owner.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";
import { quietRoutes, startWorker } from "./harness.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const OWNER = randomBytes(32).toString("base64url");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const WIDTHS = [375, 768, 1440];
const STYLES = ["writer", "book", "magazine"];
/** Sizes and line heights may differ by a rounding step; families, weights and the measure may not (the measure by 2 px). */
const TOL = { size: 0.6, lh: 1.2, width: 2 };

/** Each element kind: what finds its element in the reader's page and on the editor's line, by the text it holds. */
const KINDS = [
  ["p", ".prose p", ".cm-line", "A page is read before it is looked at", true],
  // A body h1 is the theme's own page-title style (Spring sets it per style, not the engine): only its family and weight must match.
  ["h1", ".prose h1", ".cm-line.cm-h1", "A first-level heading inside the text", false, true],
  ["h2", ".prose h2", ".cm-line.cm-h2", "Why the measure matters"],
  ["h3", ".prose h3", ".cm-line.cm-h3", "What a heading must do"],
  ["blockquote", ".prose blockquote:not([data-kind])", ".cm-line.cm-quote", "A book is a machine to think with."],
  ["li", ".prose li", ".cm-line", "Plain items, one line each"],
  ["code", ".prose p code", ".cm-ic", null],
  ["pre", ".prose pre code", ".cm-line.cm-code", "plain text in a block"],
  ["figcaption", ".prose figure figcaption", ".cm-cap", null],
];

/**
 * What a style's own reader CSS does beyond the engine's tokens, which the editor cannot read (it takes
 * only the engine's variables, never theme CSS). Each entry is a known gap, not an accepted one: it may
 * only shrink, and goes away when the engine carries that treatment as tokens.
 */
const BEYOND_ENGINE = {
  book: { h2: ["size"], h3: ["weight"] }, // chapter titles at 1.45em (book.css --ty-lg); h3 in medium italic
  magazine: {
    h3: ["family"], // headline cut for h3 (magazine.css)
    blockquote: ["family", "weight", "size", "lh"], // the pull quote
    figcaption: ["family"], // captions in the label font
  },
};
let worker, browser, postId;
before(async () => {
  worker = await startWorker({
    seedSql: (url) => `
      INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', 'p1$1000$AAAAAAAAAAAAAAAAAAAAAA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA', NULL, ${T}, ${T});
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(createHash("sha256").update(OWNER).digest("hex"))}, 1, ${T}, ${T + 29 * DAY});
      INSERT INTO settings (key, value_json, updated_at) VALUES
        ('site_id', ${sq(JSON.stringify("site-type-parity"))}, ${T}),
        ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T});`,
  });
  // The specimen's text (every element the reader draws) as a post the owner wrote: the editor opens its Markdown.
  const markdown = readFileSync(new URL("../../crates/worker/specimen/specimen.txt", import.meta.url), "utf8").replace(/^[\s\S]*?\n\n/, "");
  const res = await fetch(`${worker.url}/api/v1/posts`, {
    method: "POST",
    headers: { cookie: `${COOKIE}=${OWNER}`, origin: worker.url.replace("127.0.0.1", "localhost"), "content-type": "application/json" },
    body: JSON.stringify({ lang: "en", slug: "type-specimen", title: "Setting type for the screen", markdown, status: "published" }),
  });
  const created = await res.text();
  assert.ok(res.status < 300, `creating the post: ${res.status} ${created}`);
  postId = JSON.parse(created).id;
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await worker?.stop();
});

const at = (path) => `${worker.url.replace("127.0.0.1", "localhost")}${path}`;
const option = (key, json) =>
  worker.exec(
    `INSERT INTO extension_options (owner_kind, owner_id, key, value_json, updated_at) VALUES ('theme', 'spring', '${key}', '${json}', ${Date.now()}) ON CONFLICT (owner_kind, owner_id, key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at;
     UPDATE site SET content_version = content_version + 1;`,
  );

/** In the page: the computed type of the first `sel` element holding `text` (any, when null). */
const measure = ([sel, text, wide]) => {
  const el = [...document.querySelectorAll(sel)].find((e) => (text === null ? true : e.textContent.includes(text)));
  if (!el) return null;
  const cs = getComputedStyle(el);
  return {
    family: cs.fontFamily.replace(/\s+/g, " "),
    size: parseFloat(cs.fontSize),
    lh: cs.lineHeight === "normal" ? NaN : parseFloat(cs.lineHeight),
    weight: cs.fontWeight,
    width: wide ? el.getBoundingClientRect().width : null,
  };
};

/** The editor draws only the lines in view: scroll from the top until the kind's line is in the page. */
async function onEditor(page, [sel, text, wide]) {
  const mid = (page.viewportSize()?.width ?? 800) / 2;
  await page.mouse.move(mid, 400);
  await page.mouse.wheel(0, -200_000);
  for (let i = 0; i < 60; i++) {
    const got = await page.evaluate(measure, [sel, text, wide]);
    if (got) return got;
    await page.mouse.wheel(0, 700);
    await page.waitForTimeout(40);
  }
  const seen = await page.evaluate(() => [...document.querySelectorAll(".cm-line")].slice(0, 6).map((l) => `${l.className}:${l.textContent.slice(0, 40)}`));
  console.error(`parity: ${sel} / ${text} not found; lines: ${JSON.stringify(seen)}`);
  return null;
}

// One test per style and switch state: each stays well inside the harness's per-test limit.
for (const style of STYLES) {
  for (const system of [false, true]) {
    test(`the editor computes the reader's type: ${style}, system fonts ${system ? "on" : "off"}`, async () => {
      const id = postId;
      const diffs = [];
      const used = new Set();
      option("style", JSON.stringify(style));
      option("system_fonts", String(system));
      for (const width of WIDTHS) {
        const where = `${style}${system ? "+system" : ""}@${width}`;
        const ctx = await browser.newContext({ viewport: { width, height: 900 }, locale: "en-US", timezoneId: "UTC", bypassCSP: true });
        await ctx.addCookies([{ name: COOKIE, value: OWNER, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
        try {
          const reader = await ctx.newPage();
          await reader.goto(at("/type-specimen"));
          await reader.locator(".prose p").first().waitFor();
          await reader.evaluate(() => document.fonts.ready);
          const editor = await ctx.newPage();
          await editor.goto(at(`/admin/posts/${id}`));
          await editor.locator(".cm-content").waitFor({ timeout: 20_000 });
          await editor.evaluate(() => document.fonts.ready);
          for (const [name, rsel, esel, text, wide, faceOnly] of KINDS) {
            const r = await reader.evaluate(measure, [rsel, text, wide ?? false]);
            const e = await onEditor(editor, [esel, text, wide ?? false]);
            if (!r || !e) {
              diffs.push(`${where} ${name}: not found (${r ? "" : "reader "}${e ? "" : "editor"})`);
              continue;
            }
            const skip = BEYOND_ENGINE[style]?.[name] ?? [];
            const found = {
              family: r.family !== e.family,
              weight: r.weight !== e.weight,
              size: !faceOnly && Math.abs(r.size - e.size) > TOL.size,
              lh: !faceOnly && !(Math.abs(r.lh - e.lh) <= TOL.lh),
            };
            for (const k of skip) if (found[k]) used.add(`${name}.${k}`);
            const bad = [];
            if (found.family && !skip.includes("family")) bad.push(`family reader "${r.family}" editor "${e.family}"`);
            if (found.weight && !skip.includes("weight")) bad.push(`weight ${r.weight}/${e.weight}`);
            if (found.size && !skip.includes("size")) bad.push(`size ${r.size}/${e.size}`);
            if (found.lh && !skip.includes("lh")) bad.push(`line height ${r.lh}/${e.lh}`);
            if (wide && Math.abs(r.width - e.width) > TOL.width) bad.push(`measure ${r.width}/${e.width}`);
            if (bad.length) diffs.push(`${where} ${name}: ${bad.join("; ")}`);
          }
        } finally {
          await ctx.close();
        }
      }
      for (const [name, props] of Object.entries(BEYOND_ENGINE[style] ?? {})) {
        for (const k of props) {
          const stale = !used.has(`${name}.${k}`) && !(system && k === "family"); // the system set is one family everywhere
          if (stale) diffs.push(`${style} ${name}.${k}: listed in BEYOND_ENGINE but no longer differs: remove it`);
        }
      }
      assert.deepEqual(diffs, [], `the editor differs from the reader:\n${diffs.join("\n")}`);
    });
  }
}
