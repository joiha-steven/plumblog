// The editor's read-only frame (web/admin/src/editor/frame.ts) in the system Chrome against the real
// Worker: drawn while the editor chunk is held back, it must sit exactly where CodeMirror then draws
// the same text (line boxes within 0.5 px at 375, 768 and 1440 px), take no keys and send nothing,
// hand over its scroll and the clicked caret, and stay read-only with Try again when the chunk fails.
// The happy-dom side (one early GET, the failed answers) is tools/admin-test/editor-frame.test.mjs.
// UI text is read from locales/en.toml, never hard-coded here.
import assert from "node:assert/strict";
import { createHash, pbkdf2Sync } from "node:crypto";
import { readFileSync } from "node:fs";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";
import { quietRoutes, startWorker } from "./harness.mjs";

const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const T = Date.now();
const SETUP_CODE = "setup-code-frame-0123456789";
const OWNER = { login: "Wren", slug: "wren", name: "Wren Owner", password: "correct horse battery" };
let session;
// Creating a token re-authenticates: the owner's password, stretched as the browser does it.
const current = () => pbkdf2Sync(OWNER.password, `plumblog:site-frame-1:${OWNER.login.toLowerCase()}`, 600_000, 32, "sha256").toString("base64url");
let cookies = [];

const loadLocale = (lang) => {
  const out = {};
  let section = "";
  for (const line of readFileSync(new URL(`../../locales/${lang}.toml`, import.meta.url), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) out[`${section}.${kv[1]}`] = kv[2].replaceAll('\\"', '"');
  }
  return out;
};
const en = loadLocale("en");
const es = loadLocale("es");
const tx = (key) => {
  assert.ok(en[key], `locale key ${key}`);
  return en[key];
};

let w, browser;
const at = (path = "") => `${w.url.replace("127.0.0.1", "localhost")}${path}`;

// Plain prose wraps over several rows at every width; a heading and a blank line change the boxes.
const PROSE = (i) =>
  `Paragraph ${i} says the river ran low that autumn, so the ferry stopped early and the village walked the long way round the hill to the market, carrying apples, bread and news from the valley.`;
const BODY = [PROSE(1), "", "## A heading in the middle", PROSE(2), "", PROSE(3), PROSE(4)].join("\n");
const LONG = Array.from({ length: 30 }, (_, i) => PROSE(i + 1)).join("\n\n");
const ids = {};

before(async () => {
  const hash = createHash("sha256").update(SETUP_CODE).digest("hex");
  w = await startWorker({
    seedSql: (url) => `INSERT INTO settings (key, value_json, updated_at) VALUES
        ('site_id', ${sq(JSON.stringify("site-frame-1"))}, ${T}),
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
  for (const [slug, title, markdown] of [
    ["boxes", "A title long enough to wrap onto a second line on a phone screen", BODY],
    ["typing", "Typing", "Before the editor."],
    ["long", "Long", LONG],
    ["chunk", "Chunk", "The chunk fails."],
    ["plain", "Plain", "Before the editor."],
    ["preview", "Preview", "Before the editor."],
  ]) {
    const r = await api("POST", "/api/v1/posts", { lang: "en", slug, title, markdown });
    assert.equal(r.status, 201, JSON.stringify(r.json));
    ids[slug] = r.json.id;
  }
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

async function api(method, path, body) {
  const headers = { origin: at(), cookie: `__Host-plumblog_session=${session}`, "content-type": "application/json" };
  const res = await fetch(w.url + path, { method, headers, body: JSON.stringify(body) });
  return { status: res.status, json: await res.json() };
}

/** A signed-in page whose editor chunk waits for `release()` (or fails with `fail()`). No service worker: it would answer the chunk itself. */
async function heldPage(width, height = 900, locale = "en-US") {
  const context = await browser.newContext({ viewport: { width, height }, locale, serviceWorkers: "block" });
  await context.addCookies(cookies);
  const page = await context.newPage();
  const writes = [];
  page.on("request", (r) => r.url().includes("/api/") && r.method() !== "GET" && writes.push(`${r.method()} ${r.url()}`));
  let open;
  const gate = new Promise((r) => (open = r));
  const seen = { frameAtEditorRequest: undefined };
  await page.route("**/admin/chunks/editor-*.js", async (route) => {
    // On a post, the editor chunk is asked for only once the frame is on screen (frame.ts openEditor).
    seen.frameAtEditorRequest ??= await page.evaluate(() => !!document.querySelector("[data-frame] .fr-content .cm-line")).catch(() => undefined);
    const how = await gate;
    if (how === "fail") await route.abort("failed");
    else await route.continue();
  });
  return { context, page, writes, seen, release: () => open("go"), fail: () => open("fail") };
}

/** Boxes of the first lines under `lines`, of the title and the toolbar, relative to the viewport. */
const measure = (page, lines) =>
  page.evaluate((sel) => {
    const box = (el) => {
      const b = el.getBoundingClientRect();
      const cs = getComputedStyle(el);
      const r = document.createRange();
      r.selectNodeContents(el);
      const rows = new Set([...r.getClientRects()].map((x) => Math.round(x.top))).size;
      return { left: b.left, top: b.top, width: b.width, height: b.height, lh: parseFloat(cs.lineHeight), dbg: [rows, cs.font, cs.letterSpacing, cs.wordSpacing, cs.whiteSpace, cs.fontFeatureSettings, cs.fontKerning, cs.textRendering, cs.paddingLeft, cs.paddingRight].join(" | ") };
    };
    const one = (s) => {
      const el = document.querySelector(s);
      return el ? box(el) : null;
    };
    return { lines: [...document.querySelectorAll(sel)].slice(0, 12).map(box), title: one(".title-in"), col: one(".ed-write .col"), tools: one(".tools"), head: one(".ed-top"), placeholder: one(sel.replace(/> \.cm-line$/, ".cm-placeholder")) };
  }, lines);

function near(a, b, what) {
  for (const k of ["left", "top", "width", "height", "lh"]) {
    if (a[k] === undefined && b[k] === undefined) continue;
    assert.ok(Math.abs(a[k] - b[k]) <= 0.5, `${what} ${k}: frame ${a[k]} vs editor ${b[k]}\n frame ${a.dbg}\n editr ${b.dbg}`);
  }
}

for (const width of [375, 768, 1440]) {
  test(`${width} px: the frame's boxes are CodeMirror's (lines, title, toolbar, placeholder)`, async () => {
    for (const path of [`/admin/posts/${ids.boxes}`, "/admin/posts/new"]) {
      const { context, page, release } = await heldPage(width);
      try {
        await page.goto(at(path));
        await page.locator("[data-frame] .fr-content .cm-line").first().waitFor();
        const frame = await measure(page, "[data-frame] .fr-content > .cm-line");
        release();
        await page.locator(".cm-content .cm-line").first().waitFor();
        // The editor's title fits its height in the next frame.
        await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
        const editor = await measure(page, ".cm-content > .cm-line");
        assert.ok(frame.lines.length >= (path.endsWith("new") ? 1 : 7), `${path}: frame lines ${frame.lines.length}`);
        assert.equal(editor.lines.length >= frame.lines.length, true);
        frame.lines.forEach((l, i) => near(l, editor.lines[i], `${width} ${path} line ${i + 1}`));
        near(frame.title, editor.title, `${width} ${path} title`);
        near(frame.col, editor.col, `${width} ${path} column`);
        near(frame.tools, editor.tools, `${width} ${path} toolbar`);
        near(frame.head, editor.head, `${width} ${path} top bar`);
        if (path.endsWith("new")) near(frame.placeholder, editor.placeholder, `${width} placeholder`);
      } finally {
        await context.close();
      }
    }
  });
}

// The column is 64ch of the writing face: a frame drawn while that face is loading takes the
// fallback's width and jumps when it lands within font-display: optional's 100 ms (a layout shift
// at the handover on a slow line, where a new post's frame paints before the font). The face is
// held back 700 ms here: the frame must wait for it, and nothing may shift.
for (const width of [768, 1440]) {
  test(`${width} px: a new post's frame waits for the writing face, and nothing shifts at the handover`, async () => {
    const { context, page, release } = await heldPage(width);
    try {
      await page.route("**/admin/fonts/inter-latin.woff2", async (route) => {
        await new Promise((r) => setTimeout(r, 700));
        await route.continue();
      });
      await page.addInitScript(() => {
        // Linux with neither Arial nor Liberation Sans fails to load the face behind Inter-fallback, and load() of
        // the whole --read list rejects at once; make it fail here too.
        document.fonts.add(new FontFace("Inter-fallback", 'local("No Such Font 0")'));
        window.__shifts = [];
        new PerformanceObserver((l) => window.__shifts.push(...l.getEntries().map((e) => e.value))).observe({ type: "layout-shift", buffered: true });
        new MutationObserver(() => {
          if (window.__faceAtFrame === undefined && document.querySelector("[data-frame]")) window.__faceAtFrame = document.fonts.check("1em Inter");
        }).observe(document, { childList: true, subtree: true });
      });
      await page.goto(at("/admin/posts/new"));
      await page.locator("[data-frame] .fr-content .cm-line").first().waitFor();
      assert.equal(await page.evaluate(() => window.__faceAtFrame), true, "the frame was drawn before the writing face was in");
      const frame = await measure(page, "[data-frame] .fr-content > .cm-line");
      await page.waitForTimeout(200); // past font-display: optional's swap window
      release();
      await page.locator(".cm-content .cm-line").first().waitFor();
      await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
      const editor = await measure(page, ".cm-content > .cm-line");
      near(frame.col, editor.col, `${width} column`);
      near(frame.title, editor.title, `${width} title`);
      near(frame.placeholder, editor.placeholder, `${width} placeholder`);
      assert.deepEqual(await page.evaluate(() => window.__shifts), [], "layout shifts");
    } finally {
      await context.close();
    }
  });
}

test("keys typed into the frame change nothing and send nothing; once the editor is in, typing saves", async () => {
  const { context, page, writes, seen, release } = await heldPage(1440);
  try {
    await page.goto(at(`/admin/posts/${ids.typing}`));
    const frame = page.locator("[data-frame]");
    await frame.locator(".fr-content .cm-line").first().waitFor();
    await expectLoading(page);
    await frame.locator(".title-in").click();
    await page.keyboard.type("XYZ");
    await page.keyboard.press("Enter");
    await frame.locator(".fr-content .cm-line").first().click();
    await page.keyboard.type("abc");
    await page.keyboard.press("Backspace");
    await page.waitForTimeout(1500); // past the 700 ms save debounce: a save from the frame would have gone
    assert.equal(await frame.locator(".title-in").textContent(), "Typing");
    assert.equal(await frame.locator(".fr-content").textContent(), "Before the editor.");
    assert.deepEqual(writes, [], "no save or sync request from the frame");
    assert.deepEqual(w.query(`SELECT title, markdown, version FROM posts WHERE id = ${ids.typing}`)[0], { title: "Typing", markdown: "Before the editor.", version: 1 });

    assert.equal(seen.frameAtEditorRequest, true, "the editor chunk was asked for after the frame painted");
    release();
    await page.locator(".cm-content").waitFor();
    await page.locator(".cm-content").click();
    await page.keyboard.press("End");
    await page.keyboard.type(" Typed after.");
    await page.locator(".ed-actions .saved").filter({ hasText: new RegExp(`^${tx("admin.editor.saved")}$`) }).waitFor({ timeout: 15_000 });
    assert.equal(w.query(`SELECT markdown FROM posts WHERE id = ${ids.typing}`)[0].markdown, "Before the editor. Typed after.");
  } finally {
    await context.close();
  }
});

const loadingText = () => tx("admin.editor.loading").replace(/\\u([0-9a-f]{4})/gi, (_, c) => String.fromCharCode(parseInt(c, 16)));

/** The one live region says the editor is loading (its text comes just after the frame). */
async function expectLoading(page) {
  const status = page.locator("[data-frame] [role=status]");
  await status.filter({ hasText: loadingText() }).waitFor({ timeout: 2000 });
  assert.equal(await status.count(), 1);
}

test("the frame's scroll and the clicked caret carry over to the editor", async () => {
  const { context, page, release } = await heldPage(768, 700);
  try {
    await page.goto(at(`/admin/posts/${ids.long}`));
    await page.locator("[data-frame] .fr-content .cm-line").first().waitFor();
    await page.evaluate(() => (document.querySelector(".ed-write").scrollTop = 400));
    // A spot 30 characters into the paragraph showing in the middle of the screen.
    const spot = await page.evaluate(() => {
      const lines = [...document.querySelectorAll("[data-frame] .fr-content > .cm-line")].filter((l) => l.textContent);
      const line = lines.find((l) => l.getBoundingClientRect().top > 300);
      const text = line.firstChild;
      const r = document.createRange();
      r.setStart(text, 30);
      r.setEnd(text, 31);
      const b = r.getBoundingClientRect();
      return { x: b.left + 1, y: b.top + b.height / 2, after: text.data.slice(30, 60) };
    });
    await page.mouse.click(spot.x, spot.y);
    release();
    await page.locator(".cm-content").waitFor();
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
    const got = await page.evaluate(() => {
      const s = getSelection();
      return { scroll: document.querySelector(".ed-write").scrollTop, after: s.anchorNode?.textContent?.slice(s.anchorOffset, s.anchorOffset + 30), focused: !!document.activeElement?.closest(".cm-content") };
    });
    assert.ok(Math.abs(got.scroll - 400) <= 1, `scroll ${got.scroll}`);
    assert.ok(got.focused, "the editor has focus");
    assert.equal(got.after, spot.after, "the caret is where the frame was clicked");
  } finally {
    await context.close();
  }
});

test("editor chunk gone online: the frame stays read-only and Try again reloads", async () => {
  const { context, page, fail } = await heldPage(1440);
  try {
    fail();
    await page.goto(at(`/admin/posts/${ids.chunk}`));
    const retry = page.locator("[data-frame] [role=alert]").getByRole("button", { name: tx("admin.state.retry") });
    await retry.waitFor();
    assert.equal(await page.locator("[data-frame] textarea, [data-frame] input").count(), 0, "nothing to type into");
    await page.evaluate(() => (window.__stay = 1));
    await Promise.all([page.waitForEvent("load"), retry.click()]);
    assert.equal(await page.evaluate(() => window.__stay), undefined, "reloaded");
  } finally {
    await context.close();
  }
});

test("editor chunk fails offline: the frame stays and Try again asks again without a reload", async () => {
  const { context, page, fail } = await heldPage(1440);
  try {
    await page.goto(at(`/admin/posts/${ids.chunk}`));
    await page.locator("[data-frame] .fr-content .cm-line").first().waitFor();
    // The browser says it is offline when the chunk fails. Not context.setOffline: its "offline"
    // event redraws the whole editor screen (main.ts followNetwork), as it did before the frame.
    await page.evaluate(() => Object.defineProperty(Navigator.prototype, "onLine", { get: () => false, configurable: true }));
    fail();
    const retry = page.locator("[data-frame] [role=alert]").getByRole("button", { name: tx("admin.state.retry") });
    await retry.waitFor();
    assert.equal(await page.locator("[data-frame] textarea, [data-frame] input").count(), 0, "nothing to type into");
    await page.evaluate(() => (window.__stay = 1));
    // Asked again: the post once more, then the frame, and Try again again (the chunk still fails).
    const again = page.waitForRequest((r) => r.url().endsWith(`/api/v1/posts/${ids.chunk}`));
    await retry.click();
    await again;
    await retry.waitFor();
    assert.equal(await page.evaluate(() => window.__stay), 1, "no reload offline");
  } finally {
    await context.close();
  }
});

/** What has focus, and whether it is in the frame. */
const focusNow = (page) =>
  page.evaluate(() => {
    const a = document.activeElement;
    return { tag: a?.tagName, cls: a?.getAttribute("class") ?? "", inFrame: !!a?.closest("[data-frame]") && a !== document.body };
  });

test("Tab and clicks on the frame's bar and toolbar give nothing focus, and Back does not navigate", async () => {
  const { context, page, release } = await heldPage(1440);
  try {
    await page.goto(at(`/admin/posts/${ids.typing}`));
    const frame = page.locator("[data-frame]");
    await frame.locator(".fr-content .cm-line").first().waitFor();
    for (let i = 0; i < 12; i++) {
      await page.keyboard.press("Tab");
      const f = await focusNow(page);
      assert.equal(f.inFrame, false, `Tab ${i + 1} focused ${JSON.stringify(f)}`);
    }
    // By position, as a writer's mouse would: Playwright's own click refuses an inert target.
    const targets = await page.evaluate(() =>
      [...document.querySelectorAll("[data-frame] .tools > button, [data-frame] .ed-top a, [data-frame] .ed-top button")]
        .map((el) => el.getBoundingClientRect())
        .filter((b) => b.width > 0)
        .map((b) => ({ x: b.left + b.width / 2, y: b.top + b.height / 2 })),
    );
    assert.ok(targets.length >= 10, `look-alikes on screen: ${targets.length}`);
    const url = page.url();
    for (const { x, y } of targets) {
      await page.mouse.click(x, y);
      const f = await focusNow(page);
      assert.equal(f.inFrame, false, `a click at ${x},${y} focused ${JSON.stringify(f)}`);
    }
    assert.equal(page.url(), url, "Back did nothing while the frame shows");
    release();
    await page.locator(".cm-content").waitFor();
  } finally {
    await context.close();
  }
});

test("the frame's toolbar and word count are the editor's (icons, classes, order, text)", async () => {
  for (const path of [`/admin/posts/${ids.boxes}`, "/admin/posts/new"]) {
    for (const width of [375, 1440]) {
      const { context, page, release } = await heldPage(width);
      try {
        const bar = (sel) =>
          page.evaluate(
            (s) => [...document.querySelectorAll(s)].map((el) => (el.tagName === "BUTTON" ? `${el.className} ${[...el.querySelectorAll("svg")].map((v) => v.innerHTML).join("+")}` : el.className)),
            sel,
          );
        await page.goto(at(path));
        await page.locator("[data-frame] .fr-content .cm-line").first().waitFor();
        const frame = { tools: await bar("[data-frame] .tools > :not(.tools-load)"), wc: await page.locator("[data-frame] .wc").textContent() };
        release();
        await page.locator(".cm-content").waitFor();
        await page.waitForFunction(() => !!document.querySelector(".ed .wc")?.textContent);
        const editor = { tools: await bar(".tools > *"), wc: await page.locator(".ed .wc").textContent() };
        assert.ok(frame.tools.length > 20, `${path} ${width}: ${frame.tools.length} toolbar items`);
        assert.deepEqual(frame.tools, editor.tools, `${path} ${width}: toolbar`);
        assert.equal(frame.wc, editor.wc, `${path} ${width}: word count`);
      } finally {
        await context.close();
      }
    }
  }
});

test("the frame takes no focus and shows no caret or selection: title and body clicked", async () => {
  const { context, page, release } = await heldPage(1440);
  try {
    await page.goto(at(`/admin/posts/${ids.typing}`));
    const frame = page.locator("[data-frame]");
    await frame.locator(".fr-content .cm-line").first().waitFor();
    for (const target of [frame.locator(".title-in"), frame.locator(".fr-content .cm-line").first()]) {
      await target.click();
      await target.dblclick(); // a double click selects a word in plain text
      const state = await page.evaluate(() => {
        const a = document.activeElement;
        const s = getSelection();
        return { tag: a?.tagName, editable: !!a?.closest("input, textarea, [contenteditable]") || a?.isContentEditable === true, text: s?.toString() ?? "", type: s?.type };
      });
      assert.equal(state.editable, false, `focus went to an editable element: ${JSON.stringify(state)}`);
      assert.equal(state.tag, "BODY", JSON.stringify(state));
      assert.equal(state.text, "", `a selection shows: ${JSON.stringify(state)}`);
      assert.notEqual(state.type, "Range", JSON.stringify(state));
    }
    release();
    await page.locator(".cm-content").waitFor();
  } finally {
    await context.close();
  }
});

test("the frame chunk fails: the editor opens the post alone, with the boot-time answer", async () => {
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "en-US", serviceWorkers: "block" });
  await context.addCookies(cookies);
  const page = await context.newPage();
  try {
    await page.route("**/admin/chunks/frame-*.js", (route) => route.abort("failed"));
    let gets = 0;
    page.on("request", (r) => r.url().endsWith(`/api/v1/posts/${ids.typing}`) && gets++);
    await page.goto(at(`/admin/posts/${ids.typing}`));
    await page.locator(".cm-content").waitFor();
    assert.equal(await page.locator("[data-frame]").count(), 0);
    assert.equal(await page.getByLabel(tx("admin.editor.title_label")).inputValue(), "Typing");
    assert.equal(gets, 1, "one request for the post");
  } finally {
    await context.close();
  }
});

// An unsynced local draft is what the editor opens with, so it is what the frame must show: the
// server copy for 1.2 s, then a swap, would look like lost work and shift the page.
const LOCAL_BODY = "Local first line, written offline.\n\nSecond local paragraph that the server never saw, long enough to click inside it.";
const LOCAL_TITLE = "Local title not on the server";

async function userId() {
  const r = await api("GET", "/api/v1/me");
  assert.equal(r.status, 200);
  return r.json.user.id;
}

/** Writes `draft` under `key` in the page's IndexedDB, creating the store as drafts.ts does. */
function seedDraft(page, key, draft) {
  return page.evaluate(
    ([k, d]) =>
      new Promise((resolve, reject) => {
        const req = indexedDB.open("plumblog-admin", 2);
        req.onupgradeneeded = () => {
          const db = req.result;
          if (!db.objectStoreNames.contains("drafts")) db.createObjectStore("drafts");
        };
        req.onerror = () => reject(req.error);
        req.onsuccess = () => {
          const db = req.result;
          const tr = db.transaction("drafts", "readwrite");
          tr.objectStore("drafts").put(d, k);
          tr.oncomplete = () => {
            db.close();
            resolve();
          };
          tr.onerror = () => reject(tr.error);
        };
      }),
    [key, draft],
  );
}

const shiftObserver = () => {
  window.__shifts = [];
  // What moved and when, so a failure on a runner says which element and from where to where.
  window.__shiftInfo = [];
  new PerformanceObserver((l) => {
    for (const e of l.getEntries()) {
      window.__shifts.push(e.value);
      const box = (r) => `${Math.round(r.x)},${Math.round(r.y)} ${Math.round(r.width)}x${Math.round(r.height)}`;
      window.__shiftInfo.push(`${Math.round(e.startTime)}ms ${e.value.toFixed(4)}: ` + (e.sources ?? []).map((x) => `${x.node?.nodeName}.${x.node?.className} ${box(x.previousRect)} -> ${box(x.currentRect)}`).join("; "));
    }
  }).observe({ type: "layout-shift", buffered: true });
};

/** The frame's lines as text, and its title. */
const frameText = (page) =>
  page.evaluate(() => ({
    title: document.querySelector("[data-frame] .fr-title")?.textContent,
    lines: [...document.querySelectorAll("[data-frame] .fr-content > .cm-line")].map((l) => l.textContent),
  }));

/** Clicks 10 characters into the frame's second text line (the draft's paragraph two). */
async function clickLocalParagraph(page) {
  const spot = await page.evaluate(() => {
    const line = [...document.querySelectorAll("[data-frame] .fr-content > .cm-line")].find((l) => l.textContent.startsWith("Second local"));
    const r = document.createRange();
    r.setStart(line.firstChild, 10);
    r.setEnd(line.firstChild, 11);
    const b = r.getBoundingClientRect();
    return { x: b.left + 1, y: b.top + b.height / 2 };
  });
  await page.mouse.click(spot.x, spot.y);
}

const editorSelection = (page) =>
  page.evaluate(() => {
    const s = getSelection();
    return { line: s.anchorNode?.parentElement?.closest(".cm-line")?.textContent, offset: s.anchorOffset, focused: !!document.activeElement?.closest(".cm-content") };
  });

const editorText = (page) => page.evaluate(() => [...document.querySelectorAll(".cm-content > .cm-line")].map((l) => l.textContent));

for (const kind of ["post", "new"]) {
  test(`${kind}: the frame shows the unsynced local draft, nothing shifts at the handover, and the click lands in the draft`, async () => {
    const user = await userId();
    let path;
    let key;
    let base = null;
    let version;
    if (kind === "post") {
      const r = await api("POST", "/api/v1/posts", { lang: "en", slug: `local-draft-${T}`, title: "Server title", markdown: "Server body, which the draft replaces." });
      assert.equal(r.status, 201, JSON.stringify(r.json));
      path = `/admin/posts/${r.json.id}`;
      key = `${user}:post-${r.json.id}`;
      base = r.json.updated_at;
      version = r.json.version;
    } else {
      const id = "framenewdraft0001";
      path = `/admin/posts/new?draft=${id}`;
      key = `${user}:new-${id}`;
    }
    const { context, page, release } = await heldPage(1440);
    try {
      await page.addInitScript(shiftObserver);
      await page.goto(at("/admin/"));
      await seedDraft(page, key, { title: LOCAL_TITLE, body: LOCAL_BODY, base, ...(version === undefined ? {} : { version }), rev: 1, savedAt: Date.now() });
      await page.goto(at(path));
      await page.locator("[data-frame] .fr-content .cm-line").first().waitFor();
      const shown = await frameText(page);
      assert.equal(shown.title, LOCAL_TITLE, "the frame's title is the draft's");
      assert.deepEqual(shown.lines, LOCAL_BODY.split("\n"), "the frame's body is the draft's");
      assert.equal(await page.locator("[data-frame] .cm-placeholder").count(), 0, "no placeholder over a draft");
      await clickLocalParagraph(page);
      release();
      await page.locator(".cm-content .cm-line").first().waitFor();
      await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
      assert.deepEqual(await editorText(page), LOCAL_BODY.split("\n"), "the editor opens the draft");
      assert.equal(await page.locator(".title-in").first().inputValue(), LOCAL_TITLE);
      const sel = await editorSelection(page);
      assert.ok(sel.focused, "the editor has focus");
      assert.ok(sel.line?.startsWith("Second local"), `caret line: ${sel.line}`);
      assert.equal(sel.offset, 10, "the caret is where the frame was clicked, in the draft");
      assert.deepEqual(await page.evaluate(() => window.__shifts), [], `layout shifts: ${JSON.stringify(await page.evaluate(() => window.__shiftInfo))}`);
    } finally {
      await context.close();
    }
  });
}

// The save-status label says "Saved on this device" on a draft, the long "not live until you press Update" on a
// published post with changes only here, and has other words in other languages: its slot is one size for all.
for (const [label, { locale = "en-US", published = false, width = 1440 }] of [
  ["a draft post", {}],
  ["a published post with changes only on this device", { published: true }],
  ["the same in Spanish", { published: true, locale: "es-ES" }],
  ["the same at 900 px, the tightest header with the split switch", { published: true, width: 900 }],
  ["the same on a tablet", { published: true, width: 768 }],
  ["the same on a phone", { published: true, width: 390 }],
]) {
  test(`a slow theme type sheet moves nothing: ${label}`, async () => {
    const user = await userId();
    const r = await api("POST", "/api/v1/posts", { lang: "en", slug: `slow-sheet-${T}-${locale.slice(0, 2)}-${published}-${width}`, title: "Server title", markdown: "Server body.\n\nSecond paragraph.", ...(published ? { status: "published" } : {}) });
    assert.equal(r.status, 201, JSON.stringify(r.json));
    const { context, page, release } = await heldPage(width, 900, locale);
    try {
      let answered = 0;
      await context.route("**/admin/editor-type.css*", async (route) => {
        await new Promise((ok) => setTimeout(ok, 600));
        answered++;
        await route.continue();
      });
      await page.addInitScript(shiftObserver);
      await page.goto(at("/admin/"));
      if (published) await seedDraft(page, `${user}:post-${r.json.id}`, { title: "Local title", body: "Local body.\n\nSecond local.", base: r.json.updated_at, version: r.json.version, rev: 1, savedAt: Date.now() });
      await page.goto(at(`/admin/posts/${r.json.id}`));
      await page.locator("[data-frame] .fr-content .cm-line").first().waitFor();
      assert.equal(answered, 1, "the frame was drawn only once the sheet was in");
      const slot = () => page.evaluate(() => {
        const b = document.querySelector(".ed-actions .saved")?.getBoundingClientRect();
        const seg = document.querySelector(".ed-mid")?.getBoundingClientRect();
        // Across, not down: an empty box has no line, so only its text gives it a height. The mode switch stays put too.
        return b && seg ? [b.left, b.width, seg.left].map(Math.round) : null;
      });
      const inFrame = await slot();
      release();
      await page.locator(".cm-content .cm-line").first().waitFor();
      await page.waitForTimeout(500);
      // The slot is the same box in the frame and in the editor, whatever it says.
      const box = await slot();
      if (width >= 900) assert.ok(box && box[1] > 100, `the slot is there (${box})`);
      assert.deepEqual(box, inFrame, "the status slot and the mode switch are in the same place in the frame (before its text) and in the editor");
      const said = await page.evaluate(() => document.querySelector(".ed-actions .saved")?.title ?? "");
      if (locale === "es-ES" && published) {
        const full = es["admin.editor.pub.unpublished_changes"];
        assert.equal(said, full, "the Spanish status label's title is the whole locale string");
        assert.equal(await page.evaluate(() => document.querySelector(".ed-actions .saved")?.textContent), full, "and its text is the same");
      }
      if (published && width >= 900) assert.ok(said.length > 40, `the long status is what the slot holds: ${said}`);
      // At a desktop width the long English status is whole. Spanish is longer (410 of 424 px on a Mac, more in
      // Linux's fonts): there it may end in an ellipsis, and the title (asserted above) holds all of it.
      if (published && width >= 1440 && locale === "en-US") assert.ok(await page.evaluate(() => { const el = document.querySelector(".ed-actions .saved"); return el.scrollWidth <= el.clientWidth; }), `the status is cut: ${said}`);
      assert.deepEqual(await page.evaluate(() => window.__shifts), [], `layout shifts: ${JSON.stringify(await page.evaluate(() => window.__shiftInfo))}`);
    } finally {
      await context.close();
    }
  });
}

// #643 / #644: the header holds at a phone width in the longest locale, and the status shows at every width, in the
// header from 600 px and on its own line below it (one of the two, never both).
async function editorWithLocalChanges(width, locale, slug, draft = false) {
  const user = await userId();
  const r = await api("POST", "/api/v1/posts", { lang: "en", slug: `${slug}-${T}`, title: "Server title", markdown: "Server body.", ...(draft ? {} : { status: "published" }) });
  assert.equal(r.status, 201, JSON.stringify(r.json));
  const { context, page, release } = await heldPage(width, 900, locale);
  await page.goto(at("/admin/"));
  await seedDraft(page, `${user}:post-${r.json.id}`, { title: "Local title", body: "Local body six words here now.", base: r.json.updated_at, version: r.json.version, rev: 1, savedAt: Date.now() });
  await page.goto(at(`/admin/posts/${r.json.id}`));
  release();
  await page.locator(".cm-content .cm-line").first().waitFor();
  await page.waitForTimeout(500);
  return { context, page };
}

// Every locale the admin ships, at the two narrowest phone widths: the longest status and labels of each.
for (const width of [360, 390]) {
  test(`${width} px: nothing in the editor header passes the right edge in any locale, and the mode keys keep a name`, async () => {
    for (const locale of ["en-US", "es-ES", "vi-VN", "ko-KR", "ja-JP", "zh-CN", "zh-TW"]) {
      const { context, page } = await editorWithLocalChanges(width, locale, `fit-${width}-${locale.toLowerCase()}`);
      try {
        const out = await page.evaluate(() => {
          const edge = document.documentElement.clientWidth;
          const past = [...document.querySelectorAll(".ed-top, .ed-top *, .phone-status, .phone-status *, .title-in")]
            .filter((el) => { const b = el.getBoundingClientRect(); return b.width > 0 && Math.round(b.right) > edge; })
            .map((el) => `${el.className || el.tagName}:${Math.round(el.getBoundingClientRect().right)}`);
          const keys = [...document.querySelectorAll(".ed-mid .seg button")].map((k) => ({ name: k.querySelector(".lbl")?.textContent, w: Math.round(k.getBoundingClientRect().width), h: Math.round(k.getBoundingClientRect().height), icon: k.querySelector("svg")?.getBoundingClientRect().width > 0 }));
          return { edge, past, keys, scroll: document.documentElement.scrollWidth };
        });
        assert.deepEqual(out.past, [], `${locale}: past the right edge (${out.edge}): ${out.past}`);
        assert.ok(out.scroll <= out.edge, `${locale}: the page scrolls sideways: ${out.scroll} > ${out.edge}`);
        assert.ok(out.keys.length >= 2 && out.keys.every((k) => k.name && k.w >= 44 && k.h >= 44 && k.icon), `${locale}: mode keys are named, 44 px, with their icon: ${JSON.stringify(out.keys)}`);
      } finally {
        await context.close();
      }
    }
  });
}

// The status is the locale's own string, never English: every shipped locale at a tablet width, where the header shows it.
test("768 px: the header status is the locale's own text in every locale, draft and published", async () => {
  const files = { "en-US": "en", "es-ES": "es", "vi-VN": "vi", "ko-KR": "ko", "ja-JP": "ja", "zh-CN": "zh-hans", "zh-TW": "zh-hant" };
  for (const [locale, file] of Object.entries(files)) {
    const strings = loadLocale(file);
    for (const [state, key] of [["published", "admin.editor.pub.unpublished_changes"], ["draft", "admin.editor.saved_here"]]) {
      const want = strings[key];
      assert.ok(want, `${file} has ${key}`);
      const { context, page } = await editorWithLocalChanges(768, locale, `own-${file}-${state}`, state === "draft");
      try {
        const got = await page.evaluate(() => { const el = document.querySelector(".ed-actions .saved"); return [el.textContent, el.title]; });
        assert.deepEqual(got, [want, want], `${locale} ${state}: the status text and title are the locale's string`);
        if (file !== "en") assert.notEqual(want, en[key], `${file} ${key} differs from English`);
      } finally {
        await context.close();
      }
    }
  }
});

// Keyboard focus on the Split key when the window narrows past 900 px: the keys are drawn again without it, and
// focus goes to the pressed mode key, not to the page.
test("narrowing below 900 px with Split focused keeps the focus in the mode keys", async () => {
  const { context, page } = await editorWithLocalChanges(1000, "en-US", "refocus");
  try {
    await page.locator(".ed-mid .seg button").nth(1).focus();
    assert.equal(await page.evaluate(() => document.querySelectorAll(".ed-mid .seg button").length), 3);
    await page.setViewportSize({ width: 800, height: 800 });
    await page.waitForTimeout(300);
    const got = await page.evaluate(() => ({ n: document.querySelectorAll(".ed-mid .seg button").length, on: document.activeElement?.closest(".ed-mid") ? document.activeElement.getAttribute("aria-pressed") : document.activeElement?.tagName }));
    assert.deepEqual(got, { n: 2, on: "true" }, `the pressed mode key has the focus: ${JSON.stringify(got)}`);
  } finally {
    await context.close();
  }
});

test("rotating or resizing re-lays the mode keys in CSS: the same buttons stay, icons on a phone, text on a tablet", async () => {
  const { context, page } = await editorWithLocalChanges(768, "es-ES", "rotate");
  try {
    const keys = () => page.evaluate(() => [...document.querySelectorAll(".ed-mid .seg button")].map((k) => ({ icon: (k.querySelector("svg")?.getBoundingClientRect().width ?? 0) > 0, label: k.querySelector(".lbl").getBoundingClientRect().width > 2 })));
    // Marks the buttons: a redraw on resize would replace them, and the marks would be gone.
    await page.evaluate(() => document.querySelectorAll(".ed-mid .seg button").forEach((k, i) => (k.dataset.keep = String(i))));
    const kept = () => page.evaluate(() => [...document.querySelectorAll(".ed-mid .seg button")].map((k) => k.dataset.keep));
    // [width, icon shown, label shown]: a tablet has text keys, 480-599 px icon and text, a phone the icon alone.
    for (const [width, icon, label] of [[768, false, true], [500, true, true], [390, true, false], [768, false, true]]) {
      await page.setViewportSize({ width, height: 800 });
      await page.waitForTimeout(300);
      const got = await keys();
      assert.ok(got.length === 2 && got.every((k) => k.icon === icon && k.label === label), `${width} px: icon ${icon}, label ${label}: ${JSON.stringify(got)}`);
      assert.deepEqual(await kept(), ["0", "1"], `${width} px: the same buttons, not redrawn`);
    }
  } finally {
    await context.close();
  }
});

for (const width of [600, 768, 899, 390]) {
  test(`${width} px: the save status shows once, and long text ends in an ellipsis with its title`, async () => {
    const { context, page } = await editorWithLocalChanges(width, "es-ES", `status-${width}`);
    try {
      const s = await page.evaluate(() => {
        const shown = (el) => !!el && el.getBoundingClientRect().width > 0 && getComputedStyle(el).display !== "none";
        const head = document.querySelector(".saved"), line = document.querySelector(".phone-status");
        const seg = document.querySelector(".ed-mid").getBoundingClientRect(), box = head.getBoundingClientRect();
        return { head: shown(head), line: shown(line), text: head.textContent, title: head.title, box: [box.left, box.right], segRight: seg.right, edge: document.documentElement.clientWidth };
      });
      assert.equal(s.head, width >= 600, "the header shows the status from 600 px");
      assert.equal(s.line, width < 600, "the phone line shows it below 600 px, never both");
      assert.equal(s.title, es["admin.editor.pub.unpublished_changes"]);
      assert.ok(s.text.length > 10, `the status says something: ${s.text}`);
      if (width >= 600) assert.ok(s.box[0] >= s.segRight - 0.5 && s.box[1] <= s.edge, `the status stays right of the mode switch and inside the header: ${JSON.stringify(s)}`);
    } finally {
      await context.close();
    }
  });
}

test("leaving a post while its type sheet is still loading is not an error, by a page load or in the app", async () => {
  const r = await api("POST", "/api/v1/posts", { lang: "en", slug: `leave-early-${T}`, title: "Server title", markdown: "Server body." });
  assert.equal(r.status, 201, JSON.stringify(r.json));
  for (const how of ["page load", "in the app"]) {
    const { context, page, release } = await heldPage(1440);
    try {
      const errors = [];
      page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
      page.on("pageerror", (e) => errors.push(`page error: ${e}`));
      await context.route("**/admin/editor-type.css*", async (route) => {
        await new Promise((ok) => setTimeout(ok, 700));
        await route.abort("failed").catch(() => undefined);
      });
      await page.goto(at("/admin/"));
      await page.waitForSelector("a.row");
      await page.locator(`a.row[href$="/admin/posts/${r.json.id}"]`).first().click();
      await page.waitForTimeout(100);
      if (how === "page load") await page.goto(at("/admin/"));
      else await page.goBack();
      await page.waitForSelector("a.row");
      await page.waitForTimeout(1200); // the sheet's answer comes, and fails, after the writer left
      release();
      // The browser's own line for the request this test fails on purpose is not the editor's to hide.
      assert.deepEqual(errors.filter((e) => !/^Failed to load resource/.test(e)), [], how);
    } finally {
      await context.close();
    }
  }
});

test("the frame's click is not carried when the editor opens other text than the frame showed", async () => {
  const user = await userId();
  const r = await api("POST", "/api/v1/posts", { lang: "en", slug: `local-stale-${T}`, title: "Server title", markdown: "Server body." });
  const key = `${user}:post-${r.json.id}`;
  const draft = { title: LOCAL_TITLE, body: LOCAL_BODY, base: r.json.updated_at, version: r.json.version, rev: 1, savedAt: Date.now() };
  const { context, page, release } = await heldPage(1440);
  try {
    await page.goto(at("/admin/"));
    await seedDraft(page, key, draft);
    await page.goto(at(`/admin/posts/${r.json.id}`));
    await page.locator("[data-frame] .fr-content .cm-line").first().waitFor();
    await clickLocalParagraph(page);
    // Another tab saved on: the editor opens text the frame never showed.
    const next = `Newer first line, so the old offsets point at other words.\n\n${LOCAL_BODY}`;
    await seedDraft(page, key, { ...draft, body: next, rev: 2 });
    release();
    await page.locator(".cm-content .cm-line").first().waitFor();
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
    assert.deepEqual(await editorText(page), next.split("\n"));
    const sel = await editorSelection(page);
    assert.ok(sel.focused, "the editor takes focus as it does without a frame");
    assert.ok(sel.line?.startsWith("Newer first line"), `caret line: ${sel.line}`);
    assert.equal(sel.offset, 0, "the caret is at the start, not at the stale offset");
  } finally {
    await context.close();
  }
});

test("a draft that cannot be read in time: the frame draws no title and no body text, and no placeholder", async () => {
  const user = await userId();
  const post = (await api("GET", `/api/v1/posts/${ids.plain}`)).json;
  const draft = { title: "Draft title the server never saw", body: "Draft body.", base: post.updated_at, version: post.version, rev: 1, savedAt: Date.now() };
  const { context, page, release } = await heldPage(1440);
  try {
    // The frame's read never answers: whether a draft exists is not known.
    await page.addInitScript(() => {
      const open = indexedDB.open.bind(indexedDB);
      let hang = location.pathname.includes("/posts/"); // the page that seeds opens normally
      indexedDB.open = (...a) => (hang ? ((hang = false), {}) : open(...a));
    });
    await page.goto(at("/admin/"));
    await seedDraft(page, `${user}:post-${ids.plain}`, draft);
    await page.goto(at(`/admin/posts/${ids.plain}`));
    await page.locator("[data-frame] .title-in").waitFor();
    assert.equal((await frameText(page)).title, "", "no title that may be stale");
    assert.equal(await page.locator("[data-frame] .title-in").getAttribute("data-placeholder"), "", "no title placeholder");
    assert.equal(await page.locator("[data-frame] .fr-content").textContent(), "", "no body text of the server copy");
    assert.equal(await page.locator("[data-frame] .cm-placeholder").count(), 0, "no placeholder");
    release();
    await page.locator(".cm-content .cm-line").first().waitFor();
    assert.equal(await page.locator(".title-in").first().inputValue(), draft.title);
  } finally {
    await context.close();
  }
});

test("a stored record the editor would not read as a draft is not drawn: the frame draws the server copy", async () => {
  const user = await userId();
  const { context, page, release } = await heldPage(1440);
  try {
    await page.goto(at("/admin/"));
    await seedDraft(page, `${user}:post-${ids.plain}`, { title: "Malformed", body: "No rev, no savedAt.", base: null });
    await page.goto(at(`/admin/posts/${ids.plain}`));
    await page.locator("[data-frame] .fr-content .cm-line").first().waitFor();
    assert.equal((await frameText(page)).title, "Plain");
    assert.deepEqual((await frameText(page)).lines, ["Before the editor."]);
    release();
    await page.locator(".cm-content .cm-line").first().waitFor();
    assert.deepEqual(await editorText(page), ["Before the editor."]);
  } finally {
    await context.close();
  }
});

test("IndexedDB refused (private mode): the frame draws the server copy, as the editor reads no draft", async () => {
  const { context, page, release } = await heldPage(1440);
  try {
    await page.addInitScript(() => {
      indexedDB.open = () => {
        throw new DOMException("denied", "SecurityError");
      };
    });
    await page.goto(at(`/admin/posts/${ids.plain}`));
    await page.locator("[data-frame] .fr-content .cm-line").first().waitFor();
    assert.equal((await frameText(page)).title, "Plain");
    assert.deepEqual((await frameText(page)).lines, ["Before the editor."]);
    release();
    await page.locator(".cm-content .cm-line").first().waitFor();
    assert.deepEqual(await editorText(page), ["Before the editor."]);
  } finally {
    await context.close();
  }
});

test("a body with \\r\\n line ends: the click on line 3 lands at the same place in CodeMirror's document", async () => {
  const r = await api("POST", "/api/v1/posts", { lang: "en", slug: `crlf-${T}`, title: "Crlf", markdown: "Line one here\r\nLine two here\r\nLine three has the click spot." });
  assert.equal(r.status, 201, JSON.stringify(r.json));
  const { context, page, release } = await heldPage(1440);
  try {
    await page.goto(at(`/admin/posts/${r.json.id}`));
    await page.locator("[data-frame] .fr-content .cm-line").first().waitFor();
    const spot = await page.evaluate(() => {
      const line = [...document.querySelectorAll("[data-frame] .fr-content > .cm-line")].find((l) => l.textContent.startsWith("Line three"));
      const rg = document.createRange();
      rg.setStart(line.firstChild, 5);
      rg.setEnd(line.firstChild, 6);
      const b = rg.getBoundingClientRect();
      return { x: b.left + 1, y: b.top + b.height / 2 };
    });
    await page.mouse.click(spot.x, spot.y);
    release();
    await page.locator(".cm-content .cm-line").first().waitFor();
    await page.evaluate(() => new Promise((rf) => requestAnimationFrame(() => requestAnimationFrame(rf))));
    const sel = await editorSelection(page);
    assert.ok(sel.focused);
    assert.ok(sel.line?.startsWith("Line three"), `caret line: ${sel.line}`);
    assert.equal(sel.offset, 5, "the caret is 5 characters into line three");
  } finally {
    await context.close();
  }
});

// --- Preview (POST /api/preview, web/admin/src/editor/index.ts preview) ---

const previewForm = (fields) => new URLSearchParams(fields).toString();
async function previewPost(fields, { cookie = `__Host-plumblog_session=${session}`, origin = at() } = {}) {
  const headers = { "content-type": "application/x-www-form-urlencoded" };
  if (cookie) headers.cookie = cookie;
  if (origin) headers.origin = origin;
  return fetch(w.url + "/api/preview", { method: "POST", headers, body: previewForm(fields) });
}

test("POST /api/preview renders an unsaved draft with the theme, never cached or indexed", async () => {
  const body = "## Ch\u01b0\u01a1ng m\u1ed9t\n\nC\u00f3 $x^2$ v\u00e0 <b>raw</b>.\n";
  const res = await previewPost({ title: "B\u00e0i <m\u1edbi>", body, lang: "vi" });
  assert.equal(res.status, 200);
  assert.match(res.headers.get("content-type"), /^text\/html/);
  assert.match(res.headers.get("cache-control"), /no-store/);
  assert.equal(res.headers.get("x-robots-tag"), "noindex");
  assert.equal(res.headers.get("content-security-policy"), "sandbox allow-scripts; object-src 'none'; base-uri 'none'; connect-src 'self'; form-action 'none'; frame-ancestors 'self'", "opaque origin: scripts, never the site's origin");
  assert.equal(res.headers.get("x-frame-options"), null, "DENY would blank the editor's frame");
  assert.match(res.headers.get("server-timing"), /^render;dur=\d+$/);
  const html = await res.text();
  assert.match(html, /B\u00e0i &lt;m\u1edbi&gt;/, "the title, escaped");
  assert.match(html, /<h2[^>]*>Ch\u01b0\u01a1ng m\u1ed9t/, "markdown rendered");
  assert.match(html, /<math/, "math rendered");
  assert.doesNotMatch(html, /<b>raw/, "raw HTML stays text");
  assert.match(html, /href="\/theme\/[^"]+"/, "the theme's files");
  assert.match(html, /<html[^>]* lang="vi"/);
  assert.match(html, /spring\.js/, "the theme's script stays: it runs in the opaque-origin frame");
  assert.doesNotMatch(html, /plumblog-preview-channel|var N=/, "no channel without a nonce");
  // Nothing was saved: the draft exists only in the request.
  const list = await (await fetch(w.url + "/api/v1/posts?per_page=100", { headers: { cookie: `__Host-plumblog_session=${session}` } })).json();
  assert.ok(!JSON.stringify(list).includes("Ch\u01b0\u01a1ng m\u1ed9t"));
});

test("POST /api/preview: signed out is 401, another site's form is 403, both JSON and no-store", async () => {
  const anon = await previewPost({ title: "x", body: "y" }, { cookie: null });
  assert.equal(anon.status, 401);
  assert.match(anon.headers.get("content-type"), /application\/json/);
  assert.equal(anon.headers.get("cache-control"), "no-store");
  assert.doesNotMatch(await anon.text(), /<html/);
  const csrf = await previewPost({ title: "x", body: "y" }, { origin: "https://evil.example" });
  assert.equal(csrf.status, 403);
  assert.equal(csrf.headers.get("cache-control"), "no-store");
});

test("POST /api/preview takes a long Vietnamese post, whose form body is three times its text", async () => {
  // 150 KB of two-byte letters: under the 160 KB post cap as text, ~450 KB percent-encoded.
  const body = "\u01b0".repeat(75_000);
  const res = await previewPost({ title: "D\u00e0i", body, lang: "vi" });
  assert.equal(res.status, 200, await res.clone().text());
  assert.ok((await res.text()).includes("\u01b0".repeat(1000)));
});

test("POST /api/preview holds the decoded text to the post cap: 400 KB of ASCII is 413", async () => {
  const res = await previewPost({ title: "Big", body: "a".repeat(400_000) });
  assert.equal(res.status, 413);
  assert.equal((await res.json()).error, "api.body_too_large");
});

test("POST /api/preview: a read-only token is 403 (every role holds post.write; a token's scope can drop it)", async () => {
  const made = await api("POST", "/api/auth/tokens", { name: "Preview read", scope: "read", current_password: current() });
  assert.equal(made.status, 201, JSON.stringify(made.json));
  const res = await fetch(w.url + "/api/preview", {
    method: "POST",
    headers: { authorization: `Bearer ${made.json.token}`, "content-type": "application/x-www-form-urlencoded" },
    body: previewForm({ title: "x", body: "y" }),
  });
  assert.equal(res.status, 403);
  assert.match(res.headers.get("content-type"), /application\/json/);
  const writer = await api("POST", "/api/auth/tokens", { name: "Preview writer", scope: "writer", current_password: current() });
  const ok = await fetch(w.url + "/api/preview", {
    method: "POST",
    headers: { authorization: `Bearer ${writer.json.token}`, "content-type": "application/x-www-form-urlencoded" },
    body: previewForm({ title: "x", body: "y" }),
  });
  assert.equal(ok.status, 200);
});

test("POST /api/preview shows the post's settings as its published page will: excerpt, tags, series, cover, author, date", async () => {
  const tag = await api("POST", "/api/v1/tags", { slug: "rivers", name: "Rivers" });
  const series = await api("POST", "/api/v1/series", { slug: "autumn-walks", title: "Autumn walks" });
  w.exec(`INSERT INTO media (id, r2_key, mime, bytes, width, height, alt, created_at) VALUES (901, 'media/901/cover.png', 'image/png', 10, 1200, 800, 'A ferry', ${T});`);
  const auto = await previewPost({ title: "Settings", body: "First with $x^2$.\n\nSecond.\n", id: String(ids.preview), excerpt: "", tags: String(tag.json.id), series_id: String(series.json.id), cover_media_id: "901" });
  assert.equal(auto.status, 200);
  const html = await auto.text();
  assert.match(html, /<meta name="plumblog-preview"/);
  assert.match(html, /First with x\u00b2\. Second\./, "the automatic excerpt, math as it reads");
  assert.match(html, /<a href="\/tag\/rivers" rel="tag">[^<]*Rivers</);
  assert.match(html, /Autumn walks/);
  assert.match(html, /\/media\/901\//, "the cover");
  assert.match(html, /alt="A ferry"/);
  assert.match(html, new RegExp(OWNER.name), "the byline");
  const written = await (await previewPost({ title: "Settings", body: "Body.", id: String(ids.preview), excerpt: "Written by hand." })).text();
  assert.match(written, /Written by hand\./);
  // Repeats are one tag, read once; past one query's worth of ids it is refused before any read.
  const repeated = await previewPost({ title: "x", body: "y", tags: Array(5000).fill(tag.json.id).join(",") });
  assert.equal(repeated.status, 200);
  assert.equal((await repeated.text()).match(/rel="tag"/g).length, 1);
  const many = await previewPost({ title: "x", body: "y", tags: Array.from({ length: 91 }, (_, i) => i + 1).join(",") });
  assert.equal(many.status, 400);
  assert.equal((await many.json()).field, "tags");
  const bad = await previewPost({ title: "x", body: "y", tags: "999999" });
  assert.equal(bad.status, 404, "a tag that is gone is a JSON error, never a page without it");
});

/** A signed-in editor on `slug`, the editor chunk let in. */
async function openEditor(slug, width = 1440) {
  const held = await heldPage(width);
  await held.page.goto(at(`/admin/posts/${ids[slug]}`));
  held.release();
  await held.page.locator(".cm-content .cm-line").first().waitFor();
  return held;
}
const previewText = (page) => page.frameLocator(".ed-preview iframe.pv-frame:not([data-wait])").locator("body");
const modeButton = (page, m) => page.locator(".seg button", { hasText: tx(`admin.editor.mode.${m}`) });

test("Preview shows the unsaved text as the published page, and the newest edit wins", async () => {
  const { context, page } = await openEditor("preview");
  try {
    await page.locator(".cm-content").click();
    await page.keyboard.press("End");
    await page.keyboard.type(" Typed, not saved yet.");
    await modeButton(page, "preview").click();
    await assert.doesNotReject(previewText(page).getByText("Before the editor. Typed, not saved yet.").first().waitFor());
    assert.equal(await page.locator(".ed-preview [role=alert]").count(), 0);
    // A slow answer is dropped when a newer edit asks again: its frame is removed, which cancels it.
    let first = true;
    await page.route("**/api/preview", async (route) => {
      if (first) {
        first = false;
        await new Promise((r) => setTimeout(r, 3000));
      }
      await route.continue().catch(() => {});
    });
    await modeButton(page, "write").click();
    await page.locator(".cm-content").click();
    await page.keyboard.press("End");
    await page.keyboard.type(" One.");
    await modeButton(page, "preview").click();
    await page.waitForTimeout(600);
    await modeButton(page, "write").click();
    await page.locator(".cm-content").click();
    await page.keyboard.press("End");
    await page.keyboard.type(" Two.");
    await modeButton(page, "preview").click();
    await previewText(page).getByText("not saved yet. One. Two.").first().waitFor();
    // One frame shown. Another may be loading: a save that lands while Preview is open asks
    // for a fresh preview (CI run 47000653691 caught one), which is the editor's own behaviour.
    assert.equal(await page.locator(".ed-preview iframe.pv-frame:not([data-wait])").count(), 1, "one frame shown");
    await page.waitForTimeout(3000);
    assert.ok(await previewText(page).getByText("One. Two.").first().isVisible(), "the stale answer never replaces the newest");
  } finally {
    await context.close();
  }
});

test("Preview says so plainly when the render fails, and Try again brings it back", async () => {
  const { context, page } = await openEditor("preview");
  try {
    await page.route("**/api/preview", (route) => route.fulfill({ status: 500, contentType: "application/json; charset=utf-8", body: '{"error":"internal"}' }));
    const warned = [];
    page.on("console", (m) => m.type() === "warning" && warned.push(m.text()));
    await modeButton(page, "preview").click();
    const alert = page.locator(".ed-preview [role=alert]");
    await alert.waitFor();
    assert.match(await alert.innerText(), new RegExp(tx("admin.editor.preview_error_title")));
    assert.ok(warned.some((t) => /preview failed: the frame never said ready/.test(t)), warned.join("\n"));
    // Try again that fails again: focus stays on the new note's button, never the page.
    await page.route("**/api/preview", (route) => route.fulfill({ status: 502, contentType: "text/html", body: "<!doctype html><title>502</title><h1>Bad gateway</h1>" }));
    const again = page.waitForEvent("console", (m) => /preview failed: the frame never said ready/.test(m.text()));
    await alert.getByRole("button", { name: tx("admin.state.retry") }).click();
    await again;
    await page.locator(".ed-preview [role=alert]").waitFor();
    assert.equal(await page.evaluate(() => !!document.activeElement?.closest(".ed-preview [role=alert]")), true, "focus on the new note's Try again");
    await page.unroute("**/api/preview");
    await page.locator(".ed-preview [role=alert]").getByRole("button", { name: tx("admin.state.retry") }).click();
    await previewText(page).getByText("Before the editor.").first().waitFor();
    assert.equal(await page.locator(".ed-preview [role=alert]").count(), 0);
    assert.equal(await page.evaluate(() => document.activeElement?.className), "pv-frame", "focus moves to the preview, not the page");
  } finally {
    await context.close();
  }
});

test("Preview offline keeps its offline note, with no request sent", async () => {
  const { context, page } = await openEditor("preview");
  try {
    const asked = [];
    page.on("request", (r) => r.url().endsWith("/api/preview") && asked.push(r.url()));
    // The browser says it is offline (no event: this test has no service worker, so the shell's
    // own offline handling would replace the screen; the preview reads `navigator.onLine`).
    await page.evaluate(() => Object.defineProperty(navigator, "onLine", { get: () => false }));
    await modeButton(page, "preview").click();
    await page.locator(".ed-preview [role=status]", { hasText: tx("admin.editor.preview_offline_title") }).waitFor();
    assert.deepEqual(asked, []);
  } finally {
    await context.close();
  }
});

// --- The exact preview: devices, colors, theme scripts, the message channel (decision 2026-12-09-exact-preview) ---
const frameHtml = (page) => page.frameLocator(".ed-preview iframe.pv-frame:not([data-wait])").locator("html");
const until = async (fn, what) => {
  for (let i = 0; i < 100; i++) {
    if (await fn()) return;
    await new Promise((r) => setTimeout(r, 50));
  }
  assert.fail(what);
};
/** Serves the real preview with `extra` before </body>, as a theme script would be. */
const withScript = (page, extra) =>
  page.route("**/api/preview", async (route) => {
    const res = await route.fetch();
    const headers = { ...res.headers() };
    delete headers["content-length"];
    await route.fulfill({ status: res.status(), headers, body: (await res.text()).replace("</body>", `${extra}</body>`) });
  });

test("Preview: the frame is as wide as the device and scaled into the pane, and the choice is remembered", async () => {
  const { context, page } = await openEditor("preview", 1440);
  try {
    await modeButton(page, "split").click();
    await previewText(page).getByText("Before the editor.").first().waitFor();
    const pane = () => page.evaluate(() => ({ frame: document.querySelector(".pv-frame:not([data-wait])").offsetWidth, shown: document.querySelector(".pv-frame:not([data-wait])").getBoundingClientRect().width, stage: document.querySelector(".pv-stage").clientWidth }));
    const key = (n) => page.locator(".pv-bar button", { hasText: tx(`admin.editor.preview_${n}`) });
    let g = await pane();
    assert.equal(g.frame, g.stage, "fit is the default: laid out at the pane's width");
    assert.equal(g.shown, g.stage, "and never scaled");
    assert.equal(await key("fit").getAttribute("aria-pressed"), "true");
    await key("desktop").click();
    g = await pane();
    assert.equal(g.frame, 1440);
    assert.ok(g.shown <= g.stage + 1 && g.shown > g.stage * 0.9, `scaled to fill the pane: ${JSON.stringify(g)}`);
    assert.equal(await key("desktop").getAttribute("aria-pressed"), "true");
    await key("phone").click();
    g = await pane();
    assert.equal(g.frame, 390);
    assert.equal(g.shown, 390, "a phone fits the pane, so it is not scaled");
    assert.equal(await frameHtml(page).evaluate(() => innerWidth), 390, "the page itself lays out at 390");
    await key("tablet").click();
    assert.equal((await pane()).frame, 768);
    await key("phone").click();
    await key("phone").focus();
    await page.keyboard.press("Tab");
    assert.equal(await page.evaluate(() => document.activeElement?.textContent), tx("admin.editor.preview_tablet"), "the keys are reachable with Tab");
    // Remembered for this user: a reload shows the phone again.
    await page.reload();
    await page.locator(".cm-content .cm-line").first().waitFor();
    await modeButton(page, "split").click();
    await previewText(page).getByText("Before the editor.").first().waitFor();
    assert.equal((await pane()).frame, 390);
    assert.equal(await key("phone").getAttribute("aria-pressed"), "true");
  } finally {
    await context.close();
  }
});

test("Preview: the light and dark switch is the page's own, applied live and to the next frame", async () => {
  const { context, page } = await openEditor("preview", 1440);
  try {
    await modeButton(page, "split").click();
    await previewText(page).getByText("Before the editor.").first().waitFor();
    const key = (n) => page.locator(".pv-bar button", { hasText: tx(`admin.editor.preview_${n}`) });
    await key("dark").click();
    await until(async () => (await frameHtml(page).getAttribute("data-theme")) === "dark", "the page turns dark");
    assert.equal(await frameHtml(page).evaluate(() => getComputedStyle(document.body).colorScheme), "dark");
    await key("light").click();
    await until(async () => (await frameHtml(page).getAttribute("data-theme")) === "light", "and light again");
    // A new frame starts in the chosen scheme, before it is shown.
    await key("dark").click();
    await page.locator(".cm-content").click();
    await page.keyboard.press("End");
    await page.keyboard.type(" Newer.");
    await previewText(page).getByText("Newer.").first().waitFor();
    assert.equal(await frameHtml(page).getAttribute("data-theme"), "dark");
  } finally {
    await context.close();
  }
});

test("Preview runs the theme's scripts with an opaque origin: no cookie, no reach into the admin", async () => {
  const { context, page } = await openEditor("preview", 1440);
  try {
    await withScript(page, `<script>const d = document.documentElement.dataset; d.origin = String(self.origin);
      try { document.cookie; d.cookie = "read"; } catch (e) { d.cookie = "blocked"; }
      try { parent.document.title; d.parent = "read"; } catch (e) { d.parent = "blocked"; }
      try { localStorage.length; d.store = "read"; } catch (e) { d.store = "blocked"; }
      fetch("/api/v1/me", { mode: "no-cors", credentials: "include" }).catch(() => {});
      fetch("/api/v1/posts", { method: "POST", mode: "no-cors", credentials: "include", headers: { "content-type": "text/plain" }, body: "{}" }).catch(() => {});</script>`);
    const sent = [];
    page.on("request", async (r) => {
      if (!/\/api\/v1\/(me|posts)$/.test(r.url()) || r.frame() === page.mainFrame()) return;
      const headers = await r.allHeaders();
      sent.push({ m: r.method(), url: r.url(), headers, body: r.postData(), cookie: headers.cookie ?? null });
    });
    await modeButton(page, "preview").click();
    await previewText(page).getByText("Before the editor.").first().waitFor();
    const d = await frameHtml(page).evaluate((el) => ({ ...el.dataset }));
    assert.equal(d.origin, "null", `an opaque origin (sandbox attribute: ${await page.locator(".pv-frame:not([data-wait])").getAttribute("sandbox")})`);
    assert.deepEqual([d.cookie, d.parent, d.store], ["blocked", "blocked", "blocked"]);
    assert.equal(await page.locator(".pv-warn").isVisible(), false, "no script failed");
    // The theme's script cannot act as the signed-in owner: the requests it makes carry no session.
    await until(async () => sent.length >= 2, "the script's two requests went out");
    assert.deepEqual(sent.map((x) => x.cookie), [null, null], `no session cookie rides along: ${JSON.stringify(sent)}`);
    // Chrome blocks the frame from reading the answers (CORS, and for `no-cors` ORB), so Playwright sees them fail. What
    // the API says to the frame's own requests is therefore asked by replaying exactly the headers the frame sent.
    const skip = new Set(["host", "content-length", "connection", "accept-encoding"]);
    const replies = [];
    for (const x of sent) {
      const headers = Object.fromEntries(Object.entries(x.headers).filter(([k]) => !skip.has(k.toLowerCase()) && !k.startsWith(":")));
      replies.push((await fetch(x.url, { method: x.m, headers, body: x.body ?? undefined })).status);
    }
    assert.deepEqual(replies.map((c) => c === 401 || c === 403), [true, true], `refused as anonymous: ${replies}`);
  } finally {
    await context.close();
  }
});

test("Preview: the page cannot send the draft elsewhere (connect-src is enforced, a same-origin call is not blocked)", async () => {
  const { context, page } = await openEditor("preview", 1440);
  try {
    await withScript(page, `<script>const d = document.documentElement.dataset; d.v = "";
      document.addEventListener("securitypolicyviolation", (e) => { d.v += e.violatedDirective + ";"; });
      fetch("https://elsewhere.example/x", { mode: "no-cors" }).catch(() => {});
      fetch("/healthz").catch(() => {});</script>`);
    await modeButton(page, "preview").click();
    await previewText(page).getByText("Before the editor.").first().waitFor();
    await until(async () => /connect-src/.test((await frameHtml(page).getAttribute("data-v")) ?? ""), "the cross-origin fetch is blocked");
    await page.waitForTimeout(300);
    const v = (await frameHtml(page).getAttribute("data-v")).split(";").filter(Boolean);
    assert.equal(v.filter((x) => x === "connect-src").length, 1, `only the cross-origin fetch is blocked, not /healthz: ${v}`);
  } finally {
    await context.close();
  }
});

test("Preview: a failing theme script is said once and the page still shows", async () => {
  const { context, page } = await openEditor("preview", 1440);
  try {
    const warned = [];
    page.on("console", (m) => m.type() === "warning" && warned.push(m.text()));
    await withScript(page, "<script>notDefinedAnywhere();</script>");
    await modeButton(page, "preview").click();
    await previewText(page).getByText("Before the editor.").first().waitFor();
    await page.locator(".pv-warn").waitFor({ state: "visible" });
    assert.equal(await page.locator(".pv-warn").innerText(), tx("admin.editor.preview_script_error"));
    assert.equal(await page.locator(".ed-preview [role=alert]").count(), 0, "not the failed-preview note: the page is fine");
    assert.ok(warned.some((t) => /a script of the theme failed/.test(t)), warned.join("\n"));
  } finally {
    await context.close();
  }
});

test("Preview believes only its own frame: forged messages change nothing", async () => {
  const { context, page } = await openEditor("preview", 1440);
  try {
    await modeButton(page, "preview").click();
    await previewText(page).getByText("Before the editor.").first().waitFor();
    // The real nonce, from the admin window itself: wrong origin (not "null") and wrong source.
    const nonce = await page.locator(".ed-preview form input[name=nonce]").first().inputValue();
    assert.match(nonce, /^[0-9a-f]{32}$/);
    await page.evaluate((n) => window.postMessage({ pb: "preview", n, k: "script-error", m: "forged" }, "*"), nonce);
    await page.waitForTimeout(300);
    assert.equal(await page.locator(".pv-warn").isVisible(), false, "the admin window is not the frame");
    // The real nonce from another opaque-origin frame (origin "null" is right, the source is not).
    await page.evaluate(() => {
      window.__seen = [];
      addEventListener("message", (e) => window.__seen.push({ origin: e.origin, k: e.data?.k, from: e.source === window ? "admin" : "frame" }));
    });
    await page.route("**/api/preview", async (route) => {
      const res = await route.fetch();
      const headers = { ...res.headers() };
      delete headers["content-length"];
      const body = await res.text();
      await route.fulfill({ status: res.status(), headers, body: body.includes("OTHERFRAME") ? body.replace("</body>", "<script>notDefinedAnywhere();</script></body>") : body });
    });
    await page.evaluate((n) => {
      const f = document.createElement("iframe");
      f.name = "other";
      f.setAttribute("sandbox", "allow-scripts");
      f.hidden = true;
      document.body.append(f);
      const form = document.createElement("form");
      form.method = "post";
      form.action = "/api/preview";
      form.target = "other";
      for (const [k, v] of Object.entries({ title: "OTHERFRAME", body: "x", nonce: n })) {
        const i = document.createElement("input");
        i.name = k;
        i.value = v;
        form.append(i);
      }
      document.body.append(form);
      form.submit();
    }, nonce);
    await until(async () => (await page.frames().find((f) => f !== page.mainFrame() && f.name() === "other")?.evaluate(() => document.title).catch(() => ""))?.includes("OTHERFRAME"), "the other frame rendered");
    // Positive control: the other frame's script did run, and its message (right nonce, origin "null") did reach the admin window.
    await until(async () => (await page.evaluate(() => window.__seen)).some((m) => m.k === "script-error" && m.origin === "null"), "the other frame's script-error reached the admin window");
    await page.waitForTimeout(300);
    assert.equal(await page.locator(".pv-warn").isVisible(), false, "and was rejected: it is not the preview's frame");
  } finally {
    await context.close();
  }
});

test("Preview: a scheme chosen after a frame said ready and before it is shown is the scheme it commits", async () => {
  const { context, page } = await openEditor("preview", 1440);
  try {
    await modeButton(page, "split").click();
    await previewText(page).getByText("Before the editor.").first().waitFor();
    // The new page answers `applied` only once its fonts are in: hold them back, so there is a window
    // between `ready` (it has taken `init` and its scheme) and the swap.
    await page.route("**/*.woff2", async (route) => {
      await new Promise((r) => setTimeout(r, 1200));
      await route.continue().catch(() => {});
    });
    await page.locator(".cm-content").click();
    await page.keyboard.press("End");
    await page.keyboard.type(" Racing.");
    const pendingTheme = () => page.frameLocator(".ed-preview iframe.pv-frame[data-wait]").locator("html").getAttribute("data-theme", { timeout: 200 }).catch(() => null);
    await until(async () => (await pendingTheme()) === "light", "the new frame took its init (light)");
    await page.locator(".pv-bar button", { hasText: tx("admin.editor.preview_dark") }).click();
    await previewText(page).getByText("Racing.").first().waitFor();
    await until(async () => (await frameHtml(page).getAttribute("data-theme")) === "dark", "the shown frame is dark");
  } finally {
    await context.close();
  }
});

test("Preview: a slow good render (3 s) is not called failed", async () => {
  const { context, page } = await openEditor("preview", 1440);
  try {
    await page.route("**/api/preview", async (route) => {
      await new Promise((r) => setTimeout(r, 3000));
      await route.continue().catch(() => {});
    });
    await modeButton(page, "preview").click();
    await previewText(page).getByText("Before the editor.").first().waitFor({ timeout: 15_000 });
    assert.equal(await page.locator(".ed-preview [role=alert]").count(), 0, "three seconds is slow, not broken");
  } finally {
    await context.close();
  }
});

test("Preview: a request that outlives the bound is called failed, and its answer, when it comes, still wins", async () => {
  const { context, page } = await openEditor("preview", 1440);
  try {
    let release;
    const gate = new Promise((r) => (release = r));
    let held = 0;
    await page.route("**/api/preview", async (route) => {
      held++;
      await gate;
      await route.continue().catch(() => {});
    });
    await page.clock.install();
    await modeButton(page, "preview").click();
    await page.clock.fastForward(500);
    await until(async () => held === 1, "the request is held");
    assert.equal(await page.locator(".ed-preview [role=alert]").count(), 0, "not failed at once");
    await page.clock.fastForward(29_000);
    assert.equal(await page.locator(".ed-preview [role=alert]").count(), 0, "still waiting at 29 s");
    await page.clock.fastForward(2_000);
    await page.locator(".ed-preview [role=alert]").waitFor();
    // The same frame answers after all: it is shown, and the note goes.
    release();
    await previewText(page).getByText("Before the editor.").first().waitFor();
    assert.equal(await page.locator(".ed-preview [role=alert]").count(), 0, "the late answer clears the note");
    assert.equal(await page.locator(".pv-warn").isVisible(), false);
  } finally {
    await context.close();
  }
});

test("Preview: a theme script that needs browser storage gets its own notice", async () => {
  const { context, page } = await openEditor("preview", 1440);
  try {
    await withScript(page, "<script>localStorage.setItem('x', '1');</script>");
    await modeButton(page, "preview").click();
    await previewText(page).getByText("Before the editor.").first().waitFor();
    await page.locator(".pv-warn").waitFor({ state: "visible" });
    assert.equal(await page.locator(".pv-warn").innerText(), tx("admin.editor.preview_storage_blocked"));
  } finally {
    await context.close();
  }
});

test("POST /api/preview: a nonce is echoed into the page's channel, and a bad one is 400", async () => {
  const nonce = "0123456789abcdef0123456789abcdef";
  const html = await (await previewPost({ title: "T", body: "B", nonce })).text();
  assert.match(html, /var N="0123456789abcdef0123456789abcdef"/);
  assert.ok(html.indexOf("plumblog-preview") < html.indexOf("var N="), "after the mark, first in the head");
  assert.ok(html.indexOf("var N=") < html.indexOf("spring.js"), "before any script of the theme");
  const bad = await previewPost({ title: "T", body: "B", nonce: 'x"</script><script>alert(1)' });
  assert.equal(bad.status, 400);
  assert.equal((await bad.json()).field, "nonce");
  const asset = await fetch(w.url + /href="(\/theme\/[^"]+)"/.exec(html)[1]);
  assert.equal(asset.headers.get("access-control-allow-origin"), "*", "the theme's files pass the opaque frame's CORS check");
});
