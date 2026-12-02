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

/** Pages that act as Linux: CodeMirror and keys.ts read the platform, and Mod is Ctrl there. */
const LINUX = new WeakSet();

/**
 * A new post's editor; `problems` collects page errors and console errors. `linux`: the page reports
 * a Linux platform, so a run on a Mac also covers the Ctrl path that CI takes.
 */
async function open({ width = 1440, height = 900, linux = false, path = "/admin/posts/new", click = true, init } = {}) {
  const context = await browser.newContext({ viewport: { width, height }, locale: "en-US", timezoneId: "UTC" });
  await context.addCookies([{ name: COOKIE, value: OWNER, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
  const page = await context.newPage();
  if (init) await page.addInitScript(init);
  if (linux) {
    await page.addInitScript(() => Object.defineProperty(Navigator.prototype, "platform", { get: () => "Linux x86_64" }));
    LINUX.add(page);
  }
  const problems = [];
  page.on("pageerror", (e) => problems.push(`page error: ${e}`));
  page.on("console", (m) => m.type() === "error" && problems.push(`console: ${m.text()}`));
  await page.goto(at(path));
  await page.getByRole("toolbar", { name: tx("admin.editor.toolbar") }).waitFor();
  if (click) await page.locator(".cm-content").click();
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

test("brackets and quotes: a selection is wrapped, an open closes itself, its close is stepped over, Backspace takes an empty pair; never while composing", async () => {
  const { context, page, problems } = await open();
  try {
    await page.keyboard.type("Tr\u1eddi m\u01b0a ");
    await page.keyboard.type("(");
    assert.equal(await doc(page), "Tr\u1eddi m\u01b0a ()");
    await page.keyboard.type("nh\u1eb9)");
    assert.equal(await doc(page), "Tr\u1eddi m\u01b0a (nh\u1eb9)");
    await page.keyboard.type(' "');
    await page.keyboard.press("Backspace");
    assert.equal(await doc(page), "Tr\u1eddi m\u01b0a (nh\u1eb9) ");
    await select(page, "m\u01b0a");
    await page.keyboard.type('"');
    assert.equal(await doc(page), 'Tr\u1eddi "m\u01b0a" (nh\u1eb9) ');
    // Unikey and EVKey turn "[" into "\u01b0" by deleting it and typing the letter: no "]" is left.
    await page.keyboard.press("End");
    await page.keyboard.type("[");
    await page.keyboard.press("Backspace");
    await page.keyboard.type("\u01b0");
    assert.equal(await doc(page), 'Tr\u1eddi "m\u01b0a" (nh\u1eb9) \u01b0');
    // Composed text is the input method's: an open typed inside a composition is not paired.
    const cdp = await context.newCDPSession(page);
    await page.keyboard.type(" ");
    await cdp.send("Input.imeSetComposition", { text: "(", selectionStart: 1, selectionEnd: 1 });
    await cdp.send("Input.insertText", { text: "(" });
    assert.equal(await doc(page), 'Tr\u1eddi "m\u01b0a" (nh\u1eb9) \u01b0 (');
    // Backspace inside a composition is the input method's, even between an empty pair: the pair
    // stays, and the composed text is what the input method commits.
    await page.keyboard.type("(");
    assert.equal(await doc(page), 'Tr\u1eddi "m\u01b0a" (nh\u1eb9) \u01b0 (()');
    await cdp.send("Input.imeSetComposition", { text: "a", selectionStart: 1, selectionEnd: 1 });
    await page.keyboard.press("Backspace");
    await cdp.send("Input.insertText", { text: "\u0103" });
    assert.equal(await doc(page), 'Tr\u1eddi "m\u01b0a" (nh\u1eb9) \u01b0 ((\u0103)');
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

/**
 * Presses a shortcut: `Mod` is Cmd on a Mac and Ctrl elsewhere, as in the editor. Shifted letters go
 * by key code ("Shift+KeyK"), so the event carries "K" as a real keyboard sends it. "Shift+k" sends
 * "k" with Shift, which only a Mac does (CodeMirror reads that as the shifted key there); on Linux
 * it matched Mod-k first.
 */
const press = (page, keys) => page.keyboard.press(keys.replaceAll("Mod", LINUX.has(page) ? "Control" : "ControlOrMeta"));

test("tables: the toolbar's table has its first heading selected, Tab aligns and moves cell by cell, a new row at the end, the code font", async () => {
  const { context, page, problems } = await open();
  try {
    await page.locator('[data-tool="table"]').click();
    await page.keyboard.type("S\u00e1ng");
    await page.keyboard.press("Tab");
    // The cell Tab selected is for typing over: no format bubble over the row above.
    await page.waitForTimeout(150);
    assert.equal(await page.locator(".bubble").count(), 0);
    await page.keyboard.type("Chi\u1ec1u");
    await page.keyboard.press("Tab");
    await page.keyboard.type("6");
    await page.keyboard.press("Tab");
    await page.keyboard.type("7");
    await page.keyboard.press("Tab");
    await page.keyboard.type("8");
    await press(page, "Shift+Tab");
    await press(page, "Shift+Tab");
    assert.deepEqual((await doc(page)).split("\n"), ["| S\u00e1ng | Chi\u1ec1u |", "| ---- | ----- |", "| 6    | 7     |", "| 8    |       |", ""]);
    // Shift+Tab twice from the new row's first cell: "7" at the end of the row above, then "6".
    assert.equal(await page.evaluate(() => getSelection()?.toString()), "6");
    const fonts = await page.locator(".cm-line.cm-table").evaluateAll((ls) => ls.map((l) => getComputedStyle(l).fontFamily));
    assert.equal(fonts.length, 4);
    assert.ok(fonts.every((f) => f === fonts[0] && /mono/i.test(f)), fonts.join(" / "));
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

/** The color of every Markdown mark on each line, keyed by the line's text. */
const markColors = (page) =>
  page.locator(".cm-line").evaluateAll((ls) =>
    Object.fromEntries(ls.map((l) => [l.textContent, [...l.querySelectorAll(".cm-mk")].map((m) => getComputedStyle(m).color)])),
  );
/** A token's #rrggbb as the rgb() string getComputedStyle reports. */
const rgb = async (page, token) => {
  const hex = (await page.evaluate((t) => getComputedStyle(document.documentElement).getPropertyValue(t), token)).trim();
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
  return `rgb(${r}, ${g}, ${b})`;
};

test("marks fade off the caret's lines, by color only: lit where the caret or a selection is, kept on blur, untouched while composing", async () => {
  const { context, page, problems } = await open();
  try {
    const cdp = await context.newCDPSession(page);
    const heading = "# Ti\u00eau \u0111\u1ec1";
    const bold = "**\u0110\u1eadm** v\u00e0 _nghi\u00eang_";
    await cdp.send("Input.insertText", { text: `${heading}\n\n${bold}\n\n| a | b |\n| - | - |\n| x | y |\n\nEnd` });
    const [lit, faint] = [await rgb(page, "--mark"), await rgb(page, "--mark-faint")];
    assert.notEqual(lit, faint);
    const every = (colors, c) => colors.length > 0 && colors.every((x) => x === c);
    // The caret is on "End": every mark above is faint.
    let c = await markColors(page);
    assert.ok(every(c[heading], faint), `heading ${c[heading]}`);
    assert.ok(every(c[bold], faint), `bold ${c[bold]}`);
    assert.ok(every(c["| x | y |"], faint), `table ${c["| x | y |"]}`);
    // Fading is color only: a pipe sits where it sat while lit.
    const pipeX = () => page.locator(".cm-line.cm-table").nth(2).evaluate((l) => {
      const n = document.createTreeWalker(l, NodeFilter.SHOW_TEXT).nextNode();
      const r = document.createRange();
      const i = n.textContent.lastIndexOf("|");
      r.setStart(n, i);
      r.setEnd(n, i + 1);
      return r.getBoundingClientRect().left;
    });
    const fadedX = await pipeX();
    // Arrows: up to the table's last row lights it, and only it.
    await page.keyboard.press("ArrowUp");
    await page.keyboard.press("ArrowUp");
    c = await markColors(page);
    assert.ok(every(c["| x | y |"], lit), `table row ${c["| x | y |"]}`);
    assert.ok(every(c["| a | b |"], faint), `table head ${c["| a | b |"]}`);
    assert.equal(await pipeX(), fadedX);
    // A click on the heading lights it; the row goes back to faint.
    await page.locator(".cm-line", { hasText: "Ti\u00eau" }).click();
    c = await markColors(page);
    assert.ok(every(c[heading], lit) && every(c["| x | y |"], faint));
    // A selection over several lines lights each of them.
    await page.keyboard.down("Shift");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.up("Shift");
    c = await markColors(page);
    assert.ok(every(c[heading], lit) && every(c[bold], lit), `${c[heading]} / ${c[bold]}`);
    // Focus leaving the editor (the title, or another window) keeps the lines as they were: no flicker.
    await page.locator(".title-in").focus();
    await page.evaluate(() => window.dispatchEvent(new Event("blur")));
    assert.deepEqual(await markColors(page), c);
    // Composing on a faint line lights it at once and leaves the composition alone.
    await page.locator(".cm-line", { hasText: "End" }).click();
    await page.keyboard.press("End");
    await cdp.send("Input.imeSetComposition", { text: "\u01b0", selectionStart: 1, selectionEnd: 1 });
    await cdp.send("Input.insertText", { text: " \u01b0\u1edbt" });
    assert.ok((await doc(page)).endsWith("End \u01b0\u1edbt"));
    assert.ok(every((await markColors(page))[heading], faint));
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("faint marks never sit on a highlight, a find match or a selection: there they keep ink or the lit color", async () => {
  const { context, page, problems } = await open();
  try {
    const cdp = await context.newCDPSession(page);
    const lines = ["==s\u00e1ng [li\u00ean k\u1ebft](/x)==", "> tr\u00edch **d\u1eabn**", "> [!NOTE] **ghi** ch\u00fa", "**d\u1eabn** l\u1ea1i", "", "End"];
    await cdp.send("Input.insertText", { text: lines.join("\n") });
    const [lit, faint, ink] = [await rgb(page, "--mark"), await rgb(page, "--mark-faint"), await rgb(page, "--ink-text")];
    /** Every mark and URL: its color, whether its line is lit, and what it sits inside. */
    const marks = () =>
      page.locator(".cm-content").evaluate((el) =>
        [...el.querySelectorAll(".cm-mk, .cm-url")].map((m) => ({
          text: m.textContent,
          line: m.closest(".cm-line").textContent,
          lit: m.closest(".cm-line").classList.contains("cm-lit"),
          on: m.closest(".cm-hl") ? "hl" : m.closest(".cm-searchMatch") ? "match" : "",
          color: getComputedStyle(m).color,
        })),
      );
    const check = (ms) => {
      for (const m of ms) {
        const want = m.on ? (m.lit && m.on === "match" ? lit : ink) : m.lit ? lit : faint;
        assert.equal(m.color, want, JSON.stringify(m));
      }
    };
    let ms = await marks();
    // The link's brackets and URL inside the highlight are on its tint: ink, not faint.
    assert.ok(ms.some((m) => m.on === "hl" && m.text === "(/x)" || m.on === "hl" && m.text === "/x"), JSON.stringify(ms));
    // Quote and callout marks off the caret line are faint like any other.
    assert.ok(ms.some((m) => m.line.startsWith("> tr") && m.text === "**" && !m.lit));
    assert.ok(ms.some((m) => m.line.startsWith("> [!NOTE]") && m.text === "**" && !m.lit));
    check(ms);
    // Find "d\u1eabn": the current match is selected (its line lit), the others are matches on faint lines.
    await press(page, "Mod+f");
    // The find bar is a lazy chunk: type once its field has focus.
    await page.waitForFunction(() => document.activeElement?.closest(".findbar"));
    await page.keyboard.type("**d\u1eabn**");
    await page.locator(".find-count").filter({ hasText: /\d/ }).waitFor();
    ms = await marks();
    assert.ok(ms.some((m) => m.on === "match" && !m.lit), JSON.stringify(ms));
    check(ms);
    await page.keyboard.press("Escape");
    // A selection from the quote to the end: every line in it lit.
    await page.locator(".cm-line", { hasText: "tr\u00edch" }).click();
    await page.keyboard.press("Home");
    await page.keyboard.down("Shift");
    await press(page, "Mod+End");
    await page.keyboard.up("Shift");
    ms = await marks();
    assert.ok(ms.filter((m) => !m.line.startsWith("==")).every((m) => m.lit), JSON.stringify(ms));
    check(ms);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("focus mode, from the More menu or Mod-.: the text stays where it was, the title is not dimmed, a status says it (no toast)", async () => {
  const { context, page, problems } = await open();
  try {
    const cdp = await context.newCDPSession(page);
    await cdp.send("Input.insertText", { text: Array.from({ length: 60 }, (_, i) => `\u0110o\u1ea1n ${i} n\u00f3i v\u1ec1 m\u1ed9t bu\u1ed5i s\u00e1ng.`).join("\n\n") });
    // From the end (the editor draws only the lines in view), a line a little above it.
    await press(page, "Mod+End");
    const line = page.locator(".cm-line", { hasText: "\u0110o\u1ea1n 55 " });
    await line.click();
    const top = () => line.evaluate((l) => l.getBoundingClientRect().top);
    const near = async (want, what) => assert.ok(Math.abs((await top()) - want) <= 2, `${what}: ${await top()} vs ${want}`);
    const y = await top();
    // A real press: locator.click() scrolls its target into view first, and for a button in the
    // sticky toolbar that scrolls the pane (the "jump" the editor audit measured).
    const tap = async (sel) => {
      const b = await page.locator(sel).boundingBox();
      await page.mouse.click(b.x + b.width / 2, b.y + b.height / 2);
    };
    await tap('.tools [data-tool="more"]');
    await near(y, "menu open");
    await tap('[role="menu"] [data-tool="focus"]');
    await page.waitForTimeout(300);
    await near(y, "focus on");
    assert.equal(await page.locator(".title-in").evaluate((e) => getComputedStyle(e).opacity), "1");
    assert.equal(await page.locator(".toast").count(), 0);
    await page.waitForFunction((want) => document.querySelector(".ed > [role=status]")?.textContent === want, tx("admin.editor.focus_on"));
    await press(page, "Mod+.");
    await page.waitForTimeout(300);
    await near(y, "focus off");
    await page.waitForFunction((want) => document.querySelector(".ed > [role=status]")?.textContent === want, tx("admin.editor.focus_off"));
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("phone: wrapped list and quote lines hang under their text, in any font size; the last line clears the bottom bar", async () => {
  const { context, page, problems } = await open({ width: 375, height: 812 });
  try {
    const cdp = await context.newCDPSession(page);
    const long = "m\u1ed9t d\u00f2ng r\u1ea5t d\u00e0i \u0111\u1ec3 xu\u1ed1ng d\u00f2ng tr\u00ean \u0111i\u1ec7n tho\u1ea1i nh\u1ecf";
    // "10." first: after a paragraph only a list starting at 1 may begin (CommonMark), so there it
    // would be text.
    const rows = ["10. ", "- ", "  - ", "- [ ] ", "> - ", "> "];
    // A tab-indented item (pasted text): no hang, as tab stops would shift with it (decision file).
    const tabbed = `- a\n\t- ${long}`;
    // "1999." cannot start a list inside a paragraph (CommonMark): it is text, so no hang.
    const lazy = `1999. ${long}`;
    await cdp.send("Input.insertText", { text: [...rows.map((r) => r + long), "", tabbed, "", "- a", lazy, "", ...Array.from({ length: 30 }, (_, i) => `p ${i}`), "LAST"].join("\n") });
    /** For each row: where its text starts and where its second visual line starts. */
    const hang = () =>
      page.locator(".cm-line").evaluateAll((ls, n) =>
        ls.slice(0, n).map((l) => {
          const walk = document.createTreeWalker(l, NodeFilter.SHOW_TEXT);
          let t = walk.nextNode();
          while (t && !t.textContent.includes("m\u1ed9t")) t = walk.nextNode();
          const a = document.createRange();
          a.setStart(t, t.textContent.indexOf("m\u1ed9t"));
          a.setEnd(t, t.textContent.indexOf("m\u1ed9t") + 1);
          const all = document.createRange();
          all.selectNodeContents(l);
          const rects = [...all.getClientRects()].filter((r) => r.width > 0);
          const tops = [...new Set(rects.map((r) => Math.round(r.top)))].sort((x, y) => x - y);
          return [l.textContent.slice(0, 6), a.getBoundingClientRect().left, Math.min(...rects.filter((r) => Math.round(r.top) === tops[1]).map((r) => r.left))];
        }),
      rows.length);
    for (const [row, text, second] of await hang()) assert.ok(Math.abs(text - second) <= 1.5, `${row}: text at ${text}, wrapped line at ${second}`);
    assert.equal(await page.locator(".cm-line", { hasText: "1999." }).evaluate((l) => l.className.includes("cm-hang")), false);
    assert.equal(await page.locator(".cm-line").nth(rows.length + 2).evaluate((l) => l.textContent.startsWith("\t-") && !l.className.includes("cm-hang")), true);
    // Another size (a theme's font or the writing size): measured again.
    await page.locator(".cm-content").evaluate((e) => e.style.setProperty("font-size", "23px"));
    await page.waitForTimeout(200);
    for (const [row, text, second] of await hang()) assert.ok(Math.abs(text - second) <= 1.5, `${row} at 23px: text at ${text}, wrapped line at ${second}`);
    await press(page, "Mod+End");
    await page.waitForTimeout(300);
    const last = await page.locator(".cm-line", { hasText: "LAST" }).evaluate((l) => l.getBoundingClientRect().bottom);
    const bar = await page.locator(".tools").evaluate((t) => t.getBoundingClientRect().top);
    assert.ok(last <= bar, `last line ends at ${last}, the bar starts at ${bar}`);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("outline: from 1200 px the post's headings sit in the margin, the current one marked; a click jumps; hidden in focus, split and preview", async () => {
  const { context, page, problems } = await open();
  try {
    const cdp = await context.newCDPSession(page);
    const body = (n) => Array.from({ length: 8 }, (_, i) => `\u0110o\u1ea1n ${n}.${i} n\u00f3i v\u1ec1 m\u1ed9t bu\u1ed5i s\u00e1ng.`).join("\n\n");
    await cdp.send("Input.insertText", { text: `## Ch\u1ee3 s\u1edbm\n\n${body(1)}\n\n### L\u1ecbch m\u1ed9t ng\u00e0y\n\n${body(2)}\n\n## Nh\u1eefng vi\u1ec7c c\u00f2n d\u1edf\n\n${body(3)}` });
    const nav = page.getByRole("navigation", { name: tx("admin.editor.outline.title") });
    // Headings are read when typing pauses.
    await nav.locator("button").nth(2).waitFor();
    assert.deepEqual(await nav.locator("button").allTextContents(), ["Ch\u1ee3 s\u1edbm", "L\u1ecbch m\u1ed9t ng\u00e0y", "Nh\u1eefng vi\u1ec7c c\u00f2n d\u1edf"]);
    // The caret is at the end, in the last section.
    await page.waitForFunction(() => document.querySelector('nav [aria-current="true"]')?.textContent?.startsWith("Nh"));
    // Never over the text: the outline ends left of the column.
    const [navRight, textLeft] = [await nav.evaluate((n) => n.getBoundingClientRect().right), await page.locator(".cm-content").evaluate((c) => c.getBoundingClientRect().left)];
    assert.ok(navRight <= textLeft - 24, `outline ends at ${navRight}, text starts at ${textLeft}`);
    await nav.getByRole("button", { name: "L\u1ecbch m\u1ed9t ng\u00e0y" }).click();
    await page.waitForFunction(() => document.querySelector('nav [aria-current="true"]')?.textContent?.startsWith("L"));
    const caretLine = await page.evaluate(() => getSelection().anchorNode?.parentElement?.closest(".cm-line")?.textContent);
    assert.equal(caretLine, "### L\u1ecbch m\u1ed9t ng\u00e0y");
    await press(page, "Mod+.");
    assert.equal(await nav.isVisible(), false, "hidden in focus mode");
    await press(page, "Mod+.");
    assert.equal(await nav.isVisible(), true, "focus mode off");
    await page.locator(".seg button").nth(1).click();
    assert.equal(await nav.isVisible(), false, "hidden in split");
    await page.locator(".seg button").nth(2).click();
    assert.equal(await nav.isVisible(), false, "hidden in preview");
    await page.locator(".seg button").nth(0).click();
    // Placed again on the next frame, once the text column is back.
    await nav.waitFor({ state: "visible", timeout: 2000 }).catch(() => {});
    const why = await page.evaluate(() => {
      const n = document.querySelector("nav.outline");
      return `${n.className} ${getComputedStyle(n).display} left ${n.style.left} text ${document.querySelector(".cm-content").getBoundingClientRect().left} mode ${document.querySelector(".ed").dataset.mode} ${document.querySelector(".ed").className}`;
    });
    assert.equal(await nav.isVisible(), true, `back to write: ${why}`);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("outline: shown from 1200 px wide, not at 1199; a post without headings says how to add one", async () => {
  for (const [width, shown] of [[1199, false], [1200, true]]) {
    const { context, page, problems } = await open({ width });
    try {
      const nav = page.getByRole("navigation", { name: tx("admin.editor.outline.title") });
      await page.waitForTimeout(300);
      const state = await page.evaluate(() => {
        const n = document.querySelector("nav.outline");
        return n && `${n.className} ${getComputedStyle(n).display} left ${n.style.left} text ${document.querySelector(".cm-content").getBoundingClientRect().left} mode ${document.querySelector(".ed").dataset.mode}`;
      });
      assert.equal(await nav.isVisible(), shown, `${width} px: ${state}`);
      if (shown) assert.ok((await nav.textContent()).includes(tx("admin.editor.outline.none")), await nav.textContent());
      assert.deepEqual(problems, []);
    } finally {
      await context.close();
    }
  }
});

test("outline: a long post's headings are all there soon after it opens, with no typing or scrolling", async () => {
  const para = "S\u00e1ng nay tr\u1eddi \u0110\u00e0 L\u1ea1t l\u1ea1nh, **s\u01b0\u01a1ng** d\u00e0y, t\u00f4i \u0111i b\u1ed9 ra ch\u1ee3 mua *atis\u00f4* v\u00e0 c\u1ea3i xo\u0103n c\u00f2n \u01b0\u1edbt s\u01b0\u01a1ng s\u1edbm. ";
  // About 22k words and 140k characters: past what CodeMirror parses ahead of the viewport (100k).
  const markdown = Array.from({ length: 1100 }, (_, i) => (i % 12 === 0 ? `## Ph\u1ea7n ${i}\n\n` : "") + para).join("\n\n");
  const headings = markdown.split("\n").filter((l) => l.startsWith("## ")).length;
  const made = await fetch(at("/api/v1/posts"), {
    method: "POST",
    headers: { origin: at(), cookie: `${COOKIE}=${OWNER}`, "content-type": "application/json" },
    body: JSON.stringify({ lang: "en", slug: "long-outline", title: "Long outline", markdown }),
  });
  const body = await made.text();
  assert.equal(made.status, 201, body);
  const { context, page, problems } = await open({ path: `/admin/posts/${JSON.parse(body).id}`, click: false });
  try {
    const buttons = page.locator("nav.outline button");
    await buttons.first().waitFor();
    const counted = await page
      .waitForFunction((n) => document.querySelectorAll("nav.outline button").length === n, headings, { timeout: 1500 })
      .then(() => "all")
      .catch(async () => `${await buttons.count()} of ${headings}`);
    assert.equal(counted, "all");
    assert.equal(await buttons.last().textContent(), `Ph\u1ea7n ${1092}`);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("outline: a click right after an edit above lands on the heading clicked", async () => {
  const { context, page, problems } = await open();
  try {
    const cdp = await context.newCDPSession(page);
    await cdp.send("Input.insertText", { text: "## A\n\nOne.\n\n## B\n\nTwo." });
    const nav = page.getByRole("navigation", { name: tx("admin.editor.outline.title") });
    await nav.locator("button").nth(1).waitFor();
    const a = await nav.getByRole("button", { name: "A", exact: true }).boundingBox();
    await press(page, "Mod+Home");
    // A new heading above, then a click within the pause that rereads the headings.
    await cdp.send("Input.insertText", { text: "## New\n\n" });
    await page.mouse.click(a.x + a.width / 2, a.y + a.height / 2);
    await page.waitForTimeout(100);
    const caretLine = await page.evaluate(() => getSelection().anchorNode?.parentElement?.closest(".cm-line")?.textContent);
    assert.equal(caretLine, "## A");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("outline: keyboard focus on an item shows the shared ring, whole inside the outline", async () => {
  const { context, page, problems } = await open({ width: 1200 });
  try {
    const cdp = await context.newCDPSession(page);
    await cdp.send("Input.insertText", { text: "## A\n\nOne.\n\n## B\n\nTwo." });
    const nav = page.getByRole("navigation", { name: tx("admin.editor.outline.title") });
    await nav.locator("button").nth(1).waitFor();
    await page.keyboard.press("Shift");
    const b = nav.getByRole("button", { name: "B", exact: true });
    assert.equal(await b.evaluate((el) => (el.focus(), el.matches(":focus-visible"))), true);
    // The ring fades in (the controls' transition).
    await page.waitForTimeout(400);
    const ring = await b.evaluate((b) => {
      const n = b.closest("nav").getBoundingClientRect();
      const r = b.getBoundingClientRect();
      const shadow = getComputedStyle(b).boxShadow;
      const spread = Math.max(0, ...[...shadow.matchAll(/(\d+(?:\.\d+)?)px(?=,|$)/g)].map((m) => Number(m[1])));
      return { shadow, spread, room: Math.min(r.left - n.left, n.right - r.right, r.top - n.top, n.bottom - r.bottom) };
    });
    assert.ok(ring.spread >= 4, `focus ring: ${ring.shadow}`);
    assert.ok(ring.room >= ring.spread, `the ring needs ${ring.spread}px inside the outline, has ${ring.room}px`);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("outline: leaving the editor stops its resize watch", async () => {
  // Counts the ResizeObservers still watching an element that holds an outline.
  const init = () => {
    const Base = window.ResizeObserver;
    window.__watching = new Set();
    window.ResizeObserver = class extends Base {
      observe(el, o) {
        window.__watching.add([this, el]);
        super.observe(el, o);
      }
      disconnect() {
        for (const x of window.__watching) if (x[0] === this) window.__watching.delete(x);
        super.disconnect();
      }
    };
  };
  const { context, page, problems } = await open({ init });
  try {
    await page.locator("nav.outline").waitFor({ state: "attached" });
    await page.getByRole("link", { name: tx("admin.nav.posts") }).first().click();
    await page.locator(".cm-content").waitFor({ state: "detached" });
    assert.equal(await page.evaluate(() => [...window.__watching].filter(([, el]) => el.querySelector("nav.outline")).length), 0);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

for (const linux of [false, true]) {
  test(`shortcuts: headings, lists, quote, code, lines and list indent, each one undoable${linux ? " (Linux)" : ""}`, async () => {
    const { context, page, problems } = await open({ linux });
    try {
      await page.keyboard.type("S\u01b0\u01a1ng s\u1edbm");
      const steps = [
        ["Mod+Alt+2", "## S\u01b0\u01a1ng s\u1edbm"],
        ["Mod+Alt+2", "S\u01b0\u01a1ng s\u1edbm"],
        ["Mod+Alt+4", "#### S\u01b0\u01a1ng s\u1edbm"],
        ["Mod+Alt+1", "# S\u01b0\u01a1ng s\u1edbm"],
        ["Mod+Alt+0", "S\u01b0\u01a1ng s\u1edbm"],
        ["Mod+Shift+Digit8", "- S\u01b0\u01a1ng s\u1edbm"],
        ["Mod+Shift+Digit7", "1. S\u01b0\u01a1ng s\u1edbm"],
        ["Mod+Shift+Digit9", "- [ ] S\u01b0\u01a1ng s\u1edbm"],
        ["Mod+Shift+Period", "> S\u01b0\u01a1ng s\u1edbm"],
        ["Mod+Shift+Period", "S\u01b0\u01a1ng s\u1edbm"],
      ];
      for (const [keys, want] of steps) {
        await press(page, keys);
        assert.equal(await doc(page), want, keys);
      }
      await select(page, "S\u01b0\u01a1ng s\u1edbm");
      for (const [keys, want] of [
        ["Mod+b", "**S\u01b0\u01a1ng s\u1edbm**"],
        ["Mod+b", "S\u01b0\u01a1ng s\u1edbm"],
        ["Mod+i", "*S\u01b0\u01a1ng s\u1edbm*"],
        ["Mod+i", "S\u01b0\u01a1ng s\u1edbm"],
        ["Mod+u", "++S\u01b0\u01a1ng s\u1edbm++"],
        ["Mod+u", "S\u01b0\u01a1ng s\u1edbm"],
        ["Mod+Shift+KeyX", "~~S\u01b0\u01a1ng s\u1edbm~~"],
        ["Mod+Shift+KeyX", "S\u01b0\u01a1ng s\u1edbm"],
        ["Mod+e", "`S\u01b0\u01a1ng s\u1edbm`"],
        ["Mod+e", "S\u01b0\u01a1ng s\u1edbm"],
        ["Mod+Shift+KeyK", "```\nS\u01b0\u01a1ng s\u1edbm\n```"],
        ["Mod+Shift+KeyK", "S\u01b0\u01a1ng s\u1edbm"],
      ]) {
        await press(page, keys);
        assert.equal(await doc(page), want, keys);
      }
      await page.keyboard.press("End");
      await page.keyboard.press("Enter");
      await page.keyboard.type("\u0110\u1ed3i th\u00f4ng");
      await press(page, "Alt+ArrowUp");
      assert.equal(await doc(page), "\u0110\u1ed3i th\u00f4ng\nS\u01b0\u01a1ng s\u1edbm");
      await press(page, "Alt+ArrowDown");
      assert.equal(await doc(page), "S\u01b0\u01a1ng s\u1edbm\n\u0110\u1ed3i th\u00f4ng");
      await press(page, "Mod+Shift+KeyD");
      assert.equal(await doc(page), "S\u01b0\u01a1ng s\u1edbm\n\u0110\u1ed3i th\u00f4ng\n\u0110\u1ed3i th\u00f4ng");
      await press(page, "Mod+z");
      assert.equal(await doc(page), "S\u01b0\u01a1ng s\u1edbm\n\u0110\u1ed3i th\u00f4ng");
      // Tab nests a list item under the one above and Shift-Tab brings it back; focus stays in the text.
      // Emptied first: typing over a select-all of several lines leaves a stray empty line in Chrome
      // (also on main; reported separately).
      await press(page, "Mod+a");
      await page.keyboard.press("Backspace");
      await page.keyboard.type("1. Tr\u00e0\n");
      await page.keyboard.type("Ch\u1ee3");
      await page.keyboard.press("Tab");
      assert.equal(await doc(page), "1. Tr\u00e0\n   2. Ch\u1ee3");
      await page.keyboard.press("Shift+Tab");
      assert.equal(await doc(page), "1. Tr\u00e0\n2. Ch\u1ee3");
      assert.equal(await page.evaluate(() => !!document.activeElement?.closest(".cm-content")), true);
      assert.deepEqual(problems, []);
    } finally {
      await context.close();
    }
  });
}

test("IME composition (Telex, VNI, phone keyboards): no shortcut and no typed-mark wrap fires until the text is committed", async () => {
  const { context, page, problems } = await open();
  try {
    const cdp = await context.newCDPSession(page);
    await page.keyboard.type("S\u00e1ng ");
    // Telex builds "\u01b0\u1edbt" (wet) from "uow" + "t" + "s"; the input method holds it as a composition.
    await cdp.send("Input.imeSetComposition", { text: "u", selectionStart: 1, selectionEnd: 1 });
    await cdp.send("Input.imeSetComposition", { text: "\u01b0\u01a1", selectionStart: 2, selectionEnd: 2 });
    // A shortcut pressed mid-composition is the input method's, not the editor's.
    await press(page, "Mod+b");
    await press(page, "Mod+Alt+2");
    await cdp.send("Input.imeSetComposition", { text: "\u01b0\u1edbt", selectionStart: 3, selectionEnd: 3 });
    await cdp.send("Input.insertText", { text: "\u01b0\u1edbt" });
    assert.equal(await doc(page), "S\u00e1ng \u01b0\u1edbt");
    // A selection replaced by composed text is replaced, not wrapped or lost.
    await select(page, "\u01b0\u1edbt");
    await cdp.send("Input.imeSetComposition", { text: "s", selectionStart: 1, selectionEnd: 1 });
    await cdp.send("Input.imeSetComposition", { text: "s\u01b0", selectionStart: 2, selectionEnd: 2 });
    await cdp.send("Input.insertText", { text: "s\u01b0\u01a1ng" });
    assert.equal(await doc(page), "S\u00e1ng s\u01b0\u01a1ng");
    // After the commit, the keys work again.
    await press(page, "Mod+Alt+2");
    assert.equal(await doc(page), "## S\u00e1ng s\u01b0\u01a1ng");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("the shortcut sheet: Mod-/ lists every group with this system's keys, Escape returns to the text; tooltips and menus show keys", async () => {
  const { context, page, problems } = await open();
  try {
    await page.keyboard.type("S\u01b0\u01a1ng");
    await press(page, "Mod+/");
    const sheet = page.getByRole("dialog", { name: tx("admin.editor.keys.title") });
    await sheet.waitFor();
    for (const g of ["group_text", "group_blocks", "group_lines", "group_find", "group_post"]) await sheet.getByRole("heading", { name: tx(`admin.editor.keys.${g}`) }).waitFor();
    const mac = await page.evaluate(() => /Mac|iPhone|iPad/.test(navigator.platform));
    const mod = mac ? "\u2318" : "Ctrl+";
    const keys = await sheet.locator("kbd").allTextContents();
    assert.ok(keys.length >= 30, `${keys.length} keys`);
    assert.ok(keys.includes(mac ? "\u2325\u23182" : "Ctrl+Alt+2"), keys.join(" "));
    assert.ok(keys.includes(mac ? "\u2318/" : "Ctrl+/"));
    const rows = await sheet.locator("dt").allTextContents();
    assert.ok(rows.includes(tx("admin.editor.key.h2")) && rows.includes(tx("admin.editor.key.find")));
    await page.keyboard.press("Escape");
    await sheet.waitFor({ state: "detached" });
    assert.equal(await page.evaluate(() => !!document.activeElement?.closest(".cm-content")), true);
    // Tooltips name the key.
    const bar = page.getByRole("toolbar", { name: tx("admin.editor.toolbar") });
    assert.equal(await bar.locator('[data-tool="bold"]').getAttribute("title"), `${tx("admin.editor.tool.bold")} (${mod}B)`);
    assert.equal(await bar.locator('[data-tool="code"]').getAttribute("title"), `${tx("admin.editor.tool.code")} (${mod}E)`);
    // The heading menu offers H4 and shows each level's key.
    await bar.locator('[data-tool="heading"]').click();
    const menu = page.getByRole("dialog", { name: tx("admin.editor.tool.heading") });
    await menu.getByRole("menuitem", { name: tx("admin.editor.heading.h4") }).waitFor();
    assert.equal(await menu.locator(".k").count(), 5);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("post keys: Mod-s saves now, Mod-Enter opens the publish confirm, Mod-. focus mode, jump to heading, find over the whole post", async () => {
  const { context, page, problems } = await open();
  try {
    await page.getByLabel(tx("admin.editor.title_label")).fill("Keys post");
    await page.locator(".cm-content").click();
    const body = ["# M\u1ed9t", "", ...Array.from({ length: 200 }, (_, i) => `D\u00f2ng ${i} c\u00f3 s\u01b0\u01a1ng.`), "", "## Hai", "", "Cu\u1ed1i c\u00f3 s\u01b0\u01a1ng."].join("\n");
    await page.locator(".cm-content").evaluate((el, text) => {
      const dt = new DataTransfer();
      dt.setData("text/plain", text);
      el.dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));
    }, body);
    const status = page.locator(".ed-actions .saved");
    await press(page, "Mod+s");
    await status.filter({ hasText: new RegExp(`^${tx("admin.editor.saved")}$`) }).waitFor({ timeout: 15_000 });
    // From the title too: the post keys are not only the text's.
    await page.getByLabel(tx("admin.editor.title_label")).focus();
    await press(page, "Mod+.");
    assert.equal(await page.locator(".ed.focus").count(), 1);
    await press(page, "Mod+.");
    assert.equal(await page.locator(".ed.focus").count(), 0);
    await press(page, "Mod+Enter");
    await page.locator(".pubpop").waitFor();
    await page.keyboard.press("Escape");
    // Jump to heading: filter, Enter, the caret is on that heading.
    await page.locator(".cm-content").click();
    await press(page, "Mod+Shift+KeyO");
    const jump = page.getByRole("dialog", { name: tx("admin.editor.jump.title") });
    await jump.getByRole("option").nth(1).waitFor();
    await page.keyboard.type("hai");
    assert.equal(await jump.getByRole("option").count(), 1);
    await page.keyboard.press("Enter");
    const caretLine = () => page.evaluate(() => getSelection().anchorNode?.parentElement?.closest(".cm-line")?.textContent);
    assert.equal(await caretLine(), "## Hai");
    // Find counts every match, also those far off screen that CodeMirror has not drawn.
    await press(page, "Mod+f");
    const field = page.getByRole("textbox", { name: tx("admin.editor.find.find") });
    await field.waitFor();
    await field.fill("s\u01b0\u01a1ng");
    await page.keyboard.press("Enter");
    await page.getByRole("textbox", { name: tx("admin.editor.find.replace") }).fill("m\u00e2y");
    await page.getByRole("button", { name: tx("admin.editor.find.replace_all") }).click();
    // The editor's whole text is not in the DOM: count in the saved post.
    await press(page, "Mod+s");
    await status.filter({ hasText: new RegExp(`^${tx("admin.editor.saved")}$`) }).waitFor({ timeout: 15_000 });
    const md = w.query("SELECT markdown FROM posts ORDER BY id DESC LIMIT 1")[0]?.markdown ?? "";
    assert.equal((md.match(/m\u00e2y/g) ?? []).length, 201);
    assert.equal((md.match(/s\u01b0\u01a1ng/g) ?? []).length, 0);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("a save while the tab is in the background keeps the space just typed: the caret's line is never tidied", async () => {
  const { context, page, problems } = await open();
  try {
    await page.getByLabel(tx("admin.editor.title_label")).fill("Away post");
    await page.locator(".cm-content").click();
    await page.keyboard.type("S\u01b0\u01a1ng ");
    // Switched away (another tab or app, common on phones): the document has no focus and is
    // hidden. Headless Chrome keeps both as they were, so the page is told, as a real switch does.
    await page.evaluate(() => {
      window.__hasFocus = Document.prototype.hasFocus;
      Document.prototype.hasFocus = () => false;
      Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "hidden" });
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await page.locator(".ed-actions .saved").filter({ hasText: new RegExp(`^${tx("admin.editor.saved")}$`) }).waitFor({ timeout: 15_000 });
    await page.waitForTimeout(1000);
    assert.equal(await doc(page), "S\u01b0\u01a1ng ");
    // Back: the caret is where it was, after the space.
    await page.evaluate(() => {
      Document.prototype.hasFocus = window.__hasFocus;
      delete document.visibilityState;
    });
    await page.keyboard.type("m\u00f9");
    assert.equal(await doc(page), "S\u01b0\u01a1ng m\u00f9");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("saving tidies: an autosave takes trailing spaces, Mod-s also evens a list's bullets as one undo step; never the line being typed", async () => {
  const { context, page, problems } = await open();
  try {
    await page.getByLabel(tx("admin.editor.title_label")).fill("Tidy post");
    await page.locator(".cm-content").click();
    const raw = "S\u01b0\u01a1ng \n- m\u1ed9t\n* hai\n\n```\nx = 1   \n```\n\nm\u00f9 ";
    await page.locator(".cm-content").evaluate((el, text) => {
      const dt = new DataTransfer();
      dt.setData("text/plain", text);
      el.dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));
    }, raw);
    const status = page.locator(".ed-actions .saved");
    const saved = () => status.filter({ hasText: new RegExp(`^${tx("admin.editor.saved")}$`) }).waitFor({ timeout: 15_000 });
    const stored = () => w.query("SELECT markdown FROM posts ORDER BY id DESC LIMIT 1")[0]?.markdown;
    // The autosave: trailing spaces go, except on the caret's line ("m\u00f9 ", being typed) and in code.
    await saved();
    const spaces = "S\u01b0\u01a1ng\n- m\u1ed9t\n* hai\n\n```\nx = 1   \n```\n\nm\u00f9 ";
    assert.equal(await doc(page), spaces);
    // The tidy is part of that save: no second save starts.
    await page.waitForTimeout(1500);
    assert.equal(await status.textContent(), tx("admin.editor.saved"));
    // Mod-s: the list takes its first bullet, and the server has it.
    await press(page, "Mod+s");
    const even = spaces.replace("* hai", "- hai");
    await page.waitForFunction(() => document.querySelector(".cm-content")?.textContent?.includes("- hai"));
    await saved();
    assert.equal(await doc(page), even);
    for (let i = 0; i < 50 && stored() !== even; i++) await page.waitForTimeout(200);
    assert.equal(stored(), even);
    // Undo takes back the bullets, then the paste, with nothing left behind.
    await press(page, "Mod+z");
    assert.equal(await doc(page), spaces);
    await press(page, "Mod+z");
    // Empty: only the placeholder is drawn.
    assert.equal(await page.locator(".cm-placeholder").count(), 1);
    assert.equal(await page.locator(".cm-line").count(), 1);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

for (const linux of [false, true]) {
  test(`find panel: its keys step through matches, the post keys work inside it, and no key it does not show${linux ? " (Linux)" : ""}`, async () => {
    const { context, page, problems } = await open({ linux });
    try {
      await page.getByLabel(tx("admin.editor.title_label")).fill(linux ? "Find keys post on Linux" : "Find keys post"); // two posts, two slugs
      await page.locator(".cm-content").click();
      await page.keyboard.type("S\u01b0\u01a1ng m\u1ed9t.\nS\u01b0\u01a1ng hai.\nS\u01b0\u01a1ng ba.");
      const before = await page.locator(".cm-content").textContent();
      // Mod-Alt-g was CodeMirror's "Go to line": not shown in the sheet, so it does nothing.
      await press(page, "Mod+Alt+g");
      assert.equal(await page.locator(".cm-panels input").count(), 0);
      // Replace opens the panel with the replace field focused.
      await press(page, "Mod+Alt+f");
      const field = page.getByRole("textbox", { name: tx("admin.editor.find.find") });
      const repl = page.getByRole("textbox", { name: tx("admin.editor.find.replace") });
      await repl.waitFor();
      await page.waitForFunction(() => document.activeElement?.getAttribute("name") === "replace");
      await field.fill("s\u01b0\u01a1ng");
      await field.focus();
      const count = page.locator(".find-count");
      const nth = (at) => tx("admin.editor.find.at_of").replace("{at}", at).replace("{total}", "3");
      await page.keyboard.press("Enter");
      await count.filter({ hasText: nth(1) }).waitFor();
      await press(page, "Mod+g");
      await count.filter({ hasText: nth(2) }).waitFor();
      await page.keyboard.press("F3");
      await count.filter({ hasText: nth(3) }).waitFor();
      await press(page, "Mod+Shift+KeyG");
      await count.filter({ hasText: nth(2) }).waitFor();
      await page.keyboard.press("Shift+F3");
      await count.filter({ hasText: nth(1) }).waitFor();
      // The post keys from inside the panel: Mod-s saves and keeps the browser's "Save page" off.
      await page.evaluate(() => {
        window.__saveKey = null;
        document.addEventListener("keydown", (e) => {
          if (e.key.toLowerCase() === "s" && (e.metaKey || e.ctrlKey)) window.__saveKey = e.defaultPrevented;
        });
      });
      await press(page, "Mod+s");
      await page.locator(".ed-actions .saved").filter({ hasText: new RegExp(`^${tx("admin.editor.saved")}$`) }).waitFor({ timeout: 15_000 });
      assert.equal(await page.evaluate(() => window.__saveKey), true);
      await field.focus();
      await press(page, "Mod+.");
      assert.equal(await page.locator(".ed.focus").count(), 1);
      await press(page, "Mod+.");
      assert.equal(await page.locator(".ed.focus").count(), 0);
      await field.focus();
      await press(page, "Mod+/");
      const sheet = page.getByRole("dialog", { name: tx("admin.editor.keys.title") });
      await sheet.waitFor();
      await page.keyboard.press("Escape");
      await sheet.waitFor({ state: "detached" });
      await field.focus();
      await press(page, "Mod+Enter");
      await page.locator(".pubpop").waitFor();
      await page.keyboard.press("Escape");
      await page.locator(".pubpop").waitFor({ state: "detached" });
      // Escape in the panel closes it and puts the caret back in the text.
      await field.focus();
      await page.keyboard.press("Escape");
      await page.locator(".findbar").waitFor({ state: "detached" });
      assert.equal(await page.evaluate(() => !!document.activeElement?.closest(".cm-content")), true);
      assert.equal(await page.locator(".cm-content").textContent(), before);
      assert.deepEqual(problems, []);
    } finally {
      await context.close();
    }
  });
}
