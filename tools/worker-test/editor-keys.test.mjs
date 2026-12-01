// Typing in the editor (web/admin/src/editor/): what keys and typed marks do to the text, in the
// system Chrome against the real Worker. The Markdown is read from the editor itself, which is
// what autosave sends. UI text comes from locales/en.toml, never hard-coded here.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";
import { quietRoutes, startWorker } from "./harness.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const OWNER = randomBytes(32).toString("base64url");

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

let w, browser;
const at = (path = "") => `${w.url.replace("127.0.0.1", "localhost")}${path}`;

before(async () => {
  w = await startWorker({
    seedSql: (url) => `
      INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES
        (${sq(createHash("sha256").update(OWNER).digest("hex"))}, 1, ${T}, ${T + 29 * DAY});
      INSERT INTO settings (key, value_json, updated_at) VALUES
        ('site_id', ${sq(JSON.stringify("site-keys-1"))}, ${T}),
        ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T});`,
  });
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

/** A new post's editor; `problems` collects page errors and console errors. */
async function open({ width = 1440, height = 900 } = {}) {
  const context = await browser.newContext({ viewport: { width, height }, locale: "en-US", timezoneId: "UTC" });
  await context.addCookies([{ name: COOKIE, value: OWNER, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
  const page = await context.newPage();
  const problems = [];
  page.on("pageerror", (e) => problems.push(`page error: ${e}`));
  page.on("console", (m) => m.type() === "error" && problems.push(`console: ${m.text()}`));
  await page.goto(at("/admin/posts/new"));
  await page.getByRole("toolbar", { name: tx("admin.editor.toolbar") }).waitFor();
  await page.locator(".cm-content").click();
  return { context, page, problems };
}

/** The editor's text, as autosave reads it. */
const doc = (page) => page.locator(".cm-content").evaluate((el) => [...el.querySelectorAll(".cm-line")].map((l) => l.textContent).join("\n"));

/** Selects `word` in the line that holds it. */
async function select(page, word) {
  await page.locator(".cm-content").evaluate((el, w) => {
    for (const line of el.querySelectorAll(".cm-line")) {
      const walk = document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
      for (let n = walk.nextNode(); n; n = walk.nextNode()) {
        const i = n.textContent.indexOf(w);
        if (i < 0) continue;
        const r = document.createRange();
        r.setStart(n, i);
        r.setEnd(n, i + w.length);
        getSelection().removeAllRanges();
        getSelection().addRange(r);
        return;
      }
    }
    throw new Error(`no "${w}" in the editor`);
  }, word);
  // CodeMirror reads the DOM selection on its selectionchange.
  await page.waitForFunction(() => !getSelection().isCollapsed);
  await page.waitForTimeout(50);
}

test("typing *, _ or ` over a selection wraps it instead of deleting it; twice makes bold", async () => {
  const { context, page, problems } = await open();
  try {
    await page.keyboard.type("S\u01b0\u01a1ng s\u1edbm tr\u00ean \u0111\u1ed3i th\u00f4ng");
    await select(page, "s\u1edbm");
    await page.keyboard.type("*");
    assert.equal(await doc(page), "S\u01b0\u01a1ng *s\u1edbm* tr\u00ean \u0111\u1ed3i th\u00f4ng");
    // The selection stays on the word: a second * makes it bold.
    await page.keyboard.type("*");
    assert.equal(await doc(page), "S\u01b0\u01a1ng **s\u1edbm** tr\u00ean \u0111\u1ed3i th\u00f4ng");
    await select(page, "\u0111\u1ed3i");
    await page.keyboard.type("_");
    assert.equal(await doc(page), "S\u01b0\u01a1ng **s\u1edbm** tr\u00ean _\u0111\u1ed3i_ th\u00f4ng");
    await select(page, "th\u00f4ng");
    await page.keyboard.type("`");
    assert.equal(await doc(page), "S\u01b0\u01a1ng **s\u1edbm** tr\u00ean _\u0111\u1ed3i_ `th\u00f4ng`");
    // Any other character still replaces the selection, as everywhere else.
    await select(page, "S\u01b0\u01a1ng");
    await page.keyboard.type("M");
    assert.equal(await doc(page), "M **s\u1edbm** tr\u00ean _\u0111\u1ed3i_ `th\u00f4ng`");
    // With nothing selected, * is just a character.
    await page.keyboard.press("End");
    await page.keyboard.type(" *");
    assert.equal(await doc(page), "M **s\u1edbm** tr\u00ean _\u0111\u1ed3i_ `th\u00f4ng` *");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

