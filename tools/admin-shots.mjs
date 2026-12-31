// Screenshots of every admin state at every checked width (docs/ARCHITECTURE.md, Design
// language), in light and dark, English and Vietnamese, plus a contact sheet (index.html).
// Runs the system Chrome through playwright-core: no browser download.
//
//   node tools/admin-shots.mjs http://localhost:8790 OUT_DIR [LAYOUT_AUDIT_JS]
//
// ONLY=state,state and WIDTHS=375,1440 narrow a run while working on one screen; WIDTHS may
// name a width not in SIZES (320), shot 812 px tall.
// DSF=2 takes the shots at a device scale factor of 2, to zoom.
// CLS=1 prints each shot's layout shift (load, the state's action, then 1.5 s of quiet).
// LAYOUT_AUDIT_JS, when given, is evaluated on each page and must define
// globalThis.doGiaoDien() returning { tong: {kind: count}, ... }; the counts go into
// OUT_DIR/audit.json and the sheet. Serve the admin first: scripts/admin-dev.
import { chromium } from "playwright-core";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { crc32, deflateSync } from "node:zlib";
import { TWINS, importSample } from "./import-sample.mjs";

const [base, out, auditFile] = process.argv.slice(2);
if (!base || !out) {
  console.error("usage: node tools/admin-shots.mjs BASE_URL OUT_DIR [LAYOUT_AUDIT_JS]");
  process.exit(2);
}
mkdirSync(out, { recursive: true });
const audit = auditFile ? readFileSync(auditFile, "utf8") : null;

// Folded phone cover, phone, open foldable, tablet, open foldable landscape, desktop.
const SIZES = [
  [344, 882],
  [375, 812],
  [673, 841],
  [768, 1024],
  [884, 1104],
  [1440, 900],
];
const EDITOR = ".cm-content";
const settle = (page, sel) =>
  page.waitForFunction((q) => [...document.querySelectorAll(q)].every((el) => el.getAnimations().every((a) => a.playState === "finished")), sel);
// Pictures in the post must have loaded before the shot.
const pictures = (page) => page.waitForFunction(() => [...document.querySelectorAll(".cm-img img, .cm-album img")].every((i) => i.complete));
// Each preview refresh loads into a new frame (pb-preview-N) that replaces the shown one.
const previewIn = async (page, click) => {
  const nav = page.waitForEvent("framenavigated", (f) => f.name().startsWith("pb-preview") && f.url() !== "about:blank");
  await click();
  const frame = await nav;
  await frame.waitForSelector("h1");
};
// CodeMirror draws only the lines near the viewport: scroll the writing pane down until the
// line is drawn, then centre it.
const line = async (page, text) => {
  await page.evaluate(async (t) => {
    const pane = document.querySelector(".ed-write");
    const find = () => [...document.querySelectorAll(".cm-line")].find((l) => l.textContent.includes(t));
    for (let i = 0; i < 60 && !find(); i++) {
      pane.scrollTop += pane.clientHeight / 2;
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    }
    find()?.scrollIntoView({ block: "center" });
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
  }, text);
  return page.locator(".cm-line", { hasText: text }).first();
};
// Signed-out pages: type into the form, press the key, wait for the answer in the alert region.
const typed = async (page, values) => {
  for (const [id, v] of Object.entries(values)) await page.fill(`#${id}`, v);
};
const answered = (page) => page.waitForFunction(() => document.querySelector(".auth-alert")?.textContent);
const SIGN = { login: "lan", password: "correct horse battery" };
const ACCOUNT = { login: "lan", slug: "lan", "display-name": "Lan Nguyen", password: "correct horse battery", "password-repeat": "correct horse battery" };
const RESET = { login: "lan", password: "correct horse battery", "password-repeat": "correct horse battery" };
// The bot check's one button; with a password, its question answered, until `until` shows.
const botAsk = ({ password } = {}, until = "#set-bot-ask-password") => async (page) => {
  await page.locator("[aria-labelledby=set-bot] .btn-row button").click();
  await page.waitForSelector("#set-bot-ask-password");
  if (password) {
    await page.fill("#set-bot-ask-password", password);
    await page.press("#set-bot-ask-password", "Enter");
  }
  await page.waitForSelector(until, { timeout: 20_000 });
};
// A change to a person: pick an item of the row's menu, then (with a password) answer the question it opens.
const personAsk = (id, item, { role, password } = {}) => async (page) => {
  await page.locator(`.usr[data-id="${id}"] [data-act=more]`).click();
  await page.getByRole("menuitem").nth(item).click();
  if (role) {
    await page.locator(".usr-pick").selectOption(role);
    await page.locator(".usr-pick-act .primary").click();
  }
  await page.waitForSelector(".confirm.inline");
  if (password) {
    await page.fill("#usr-ask-password", password);
    await page.locator(".confirm.inline button[type=submit]").click();
    await page.waitForSelector(".confirm.inline .auth-alert:not(:empty)");
  }
};
const submitWith = (values, click = "button[type=submit]") => async (page) => {
  await typed(page, values);
  await page.click(click);
  await answered(page);
};
// Account screen: open the add form, or the remove confirm of the first passkey; `send` types the
// password and waits for the answer in the form's alert region.
const PASSKEYS = ".pk-list .pk";
const addForm = async (page) => {
  await page.click(".acct-add button");
  await page.waitForSelector(".acct-panel");
};
const nameForm = async (page) => {
  await page.click(".acct-name-edit button");
  await page.waitForSelector(".acct-name-edit .acct-panel");
};
const removeConfirm = async (page) => {
  await page.click(".pk .btn");
  await page.waitForSelector(".confirm");
  await settle(page, ".pop");
};
const TOKENS = ".tok";
// The anonymity switch's hint, centred so the phone nav bar does not cover it.
const toCommentsSwitch = (page) =>
  page.evaluate(() => document.querySelector("#set-anonymity-hint").scrollIntoView({ block: "center" }));
// The anonymity switch flipped: its question stands in the switch's row.
const flipAnon = async (page) => {
  await page.locator("label.sw-hit[for=set-anonymity]").evaluate((el) => (el.scrollIntoView({ block: "center" }), el.click()));
  await page.waitForSelector(".confirm.inline");
  await page.locator(".confirm.inline").evaluate((el) => el.scrollIntoView({ block: "center" }));
};
const flipAnonPasskey = async (page) => {
  await flipAnon(page);
  await page.click(".confirm.inline .reauth .seg button:nth-of-type(2)");
  // The key fades over: shoot it once it has.
  await page.evaluate(() => Promise.all(document.getAnimations().map((x) => x.finished.catch(() => undefined))));
};
const flipAnonWrong = async (page) => {
  await flipAnon(page);
  await page.fill(".confirm.inline input[type=password]", "wrong password");
  await page.click(".confirm.inline button[type=submit]");
  await page.waitForFunction(() => document.querySelector(".confirm.inline [role=alert]")?.textContent);
};
// The phone nav bar is fixed over the bottom of the screen: centre a control before using it, as a person would scroll to it.
const centred = async (loc) => {
  await loc.evaluate((el) => el.scrollIntoView({ block: "center" }));
  return loc;
};
// The daily upload limit field and today's use under it.
const toUploadLimit = (page) => page.evaluate(() => document.querySelector("#set-upload-usage").scrollIntoView({ block: "center" }));
// The Cloudflare plan block: its field with the notes and the table under it.
// The "?" of one option opened, and the option put in the middle of the screen.
const openHelp = (btn) => async (page) => {
  await page.click(btn);
  await page.locator(btn).evaluate((el) => el.scrollIntoView({ block: "center" }));
};
const toPlan = (page) =>
  page.evaluate(() => {
    const el = document.querySelector("#set-cf");
    el.scrollIntoView({ block: "start" });
    // Clear of the sticky header: the section's title and its field are the first thing seen.
    let p = el.parentElement;
    while (p && p.scrollHeight <= p.clientHeight) p = p.parentElement;
    p?.scrollBy(0, -84);
  });
const toTokens = (page) => page.evaluate(() => document.querySelector("#acct-tok").scrollIntoView({ block: "start" }));
const tokForm = async (page) => {
  await page.click(".tok-add button");
  await page.waitForSelector("#tok-name");
  await toTokens(page);
};
const tokCreate = async (page) => {
  await tokForm(page);
  await page.fill("#tok-name", "Claude agent for the blog");
  await page.click(".tok-add button[type=submit]");
  await page.waitForSelector(".tok-secret");
  await toTokens(page);
};
const tokRevoke = async (page) => {
  await toTokens(page);
  await page.click(".tok .btn.danger");
  await page.waitForSelector(".confirm");
  await settle(page, ".pop");
};
const send = (form) => async (page) => {
  await page.fill(`${form} input[type=password]`, "correct horse battery");
  await page.click(`${form} button[type=submit]`);
  await page.waitForFunction((f) => document.querySelector(`${f} .auth-alert`)?.textContent, form);
};
// Two-step sign-in (mock: `?auth=two_step*` asks for a code; `?twostep=on|off|nopw` sets the account's state).
const TWO = ".ts .btn-row button, .ts-status";
const toCodeStep = async (page) => {
  await typed(page, SIGN);
  await page.click("button[type=submit]");
  await page.waitForSelector("#two-step-code");
};
const wrongCode = async (page) => {
  await toCodeStep(page);
  await page.fill("#two-step-code", "123456");
  await page.click("button[type=submit]");
  await answered(page);
};
const setupQr = async (page) => {
  await page.click(".ts .btn-row button");
  await page.fill("#ts-setup-password", "correct horse battery");
  await page.click(".ts-slot button[type=submit]");
  await page.waitForSelector("svg.qr");
};
const setupCodes = async (page) => {
  await setupQr(page);
  await page.fill("#ts-enable-code", "123456");
  await page.click(".ts-slot button[type=submit]");
  await page.waitForSelector(".ts-codes");
};
// Two drafts for user 1 (the mock's user), under keys no editor state opens (editor/drafts.ts).
const seedDrafts = (page) =>
  page.evaluate(
    () =>
      new Promise((resolve, reject) => {
        const req = indexedDB.open("plumblog-admin", 2);
        req.onupgradeneeded = () => {
          if (req.result.objectStoreNames.contains("drafts")) req.result.deleteObjectStore("drafts");
          req.result.createObjectStore("drafts");
        };
        req.onerror = () => reject(req.error);
        req.onsuccess = () => {
          const db = req.result;
          const tx = db.transaction("drafts", "readwrite");
          const draft = { title: "A draft", body: "Words kept on this device.", base: null, rev: 1, savedAt: Date.now() };
          tx.objectStore("drafts").put(draft, "1:new-shota0000001");
          tx.objectStore("drafts").put(draft, "1:new-shotb0000002");
          tx.oncomplete = () => (db.close(), resolve());
          tx.onerror = () => reject(tx.error);
        };
      }),
  );

// Drafts for user 1 that the posts list shows on its "on this device" strip: two new posts and
// one edit of post 2, with the ids and saved times the editor writes (editor/drafts.ts).
const seedKept = (page) =>
  page.evaluate(
    () =>
      new Promise((resolve, reject) => {
        const req = indexedDB.open("plumblog-admin", 2);
        req.onupgradeneeded = () => {
          if (req.result.objectStoreNames.contains("drafts")) req.result.deleteObjectStore("drafts");
          req.result.createObjectStore("drafts");
        };
        req.onerror = () => reject(req.error);
        req.onsuccess = () => {
          const db = req.result;
          const tx = db.transaction("drafts", "readwrite");
          const at = (min) => Date.now() - min * 60000;
          const put = (key, title, min) => tx.objectStore("drafts").put({ title, body: "Words kept on this device.", base: null, rev: 1, savedAt: at(min) }, key);
          put("1:new-shotkeptaaaa0001", "M\u1ed9t bu\u1ed5i chi\u1ec1u \u1edf H\u1ed9i An", 5);
          put("1:post-2", "V\u00ec sao t\u00f4i b\u1ecf th\u00f3i quen \u0111\u1ecdc tin bu\u1ed5i s\u00e1ng", 190);
          put("1:new-shotkeptbbbb0002", "", 2900);
          tx.oncomplete = () => (db.close(), resolve());
          tx.onerror = () => reject(tx.error);
        };
      }),
  );
const ROWS = ".rows .row .row-title";
// The list is drawn once its rows (or its empty or error state) are.
const listed = (page) => page.waitForSelector(`${ROWS}, main .empty`);

// [name, path, element to wait for, action before the shot, widths it applies to]
// Pastes into the writing column what a clipboard would hold: a picture made on a canvas, or
// HTML as Google Docs puts it there.
const paste = (page, what) =>
  page.evaluate(async (w) => {
    const cm = document.querySelector(".cm-content");
    cm.focus();
    const dt = new DataTransfer();
    if (w === "picture" || w === "album") {
      // An album is four pictures picked at once (editor/album.ts).
      const tones = w === "album" ? [["#c9b79c", "#4f6b5a"], ["#9fb4c9", "#3d4f6b"], ["#d9a88c", "#6b3d3d"], ["#b9c99f", "#4f5a3d"]] : [["#c9b79c", "#4f6b5a"]];
      for (const [i, [from, to]] of tones.entries()) {
        const c = document.createElement("canvas");
        c.width = 1200;
        c.height = 800;
        const g = c.getContext("2d");
        const grad = g.createLinearGradient(0, 0, 1200, 800);
        grad.addColorStop(0, from);
        grad.addColorStop(1, to);
        g.fillStyle = grad;
        g.fillRect(0, 0, 1200, 800);
        const blob = await new Promise((r) => c.toBlob(r, "image/png"));
        dt.items.add(new File([blob], i ? `doi-thong-${i + 1}.png` : "doi-thong-buoi-sang.png", { type: "image/png" }));
      }
    } else {
      dt.setData("text/plain", "x");
      dt.setData("text/html", w);
    }
    cm.dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));
  }, what);
const DOCS_HTML =
  '<b style="font-weight:normal" id="docs-internal-guid-1"><h1><span style="font-weight:400">K\u1ebf ho\u1ea1ch chuy\u1ebfn \u0111i</span></h1>' +
  '<p><span>Ch\u00fang t\u00f4i \u0111i l\u00fac </span><span style="font-weight:700">s\u00e1u gi\u1edd</span><span>, </span><span style="font-style:italic">tr\u01b0\u1edbc c\u01a1n m\u01b0a</span><span>. Xem </span>' +
  '<a href="https://www.google.com/url?q=https://example.com/ban-do&amp;sa=D"><span>b\u1ea3n \u0111\u1ed3</span></a><span>.</span></p>' +
  "<ul><li><p><span>Tr\u00e0 n\u00f3ng</span></p></li><li><p><span>\u00c1o m\u01b0a</span></p></li></ul>" +
  "<table><tr><td><p>Ng\u00e0y</p></td><td><p>N\u01a1i</p></td></tr><tr><td><p>1</p></td><td><p>Ch\u1ee3 s\u1edbm</p></td></tr></table></b>";

// The media library: every picture has loaded before the shot; `openDetails(n)` clicks the nth tile.
const MEDIA_GRID = ".media .tile";
const mediaLoaded = (page) => page.waitForFunction(() => [...document.querySelectorAll(".media img")].every((i) => i.complete));
const openDetails = (n) => async (page) => {
  await mediaLoaded(page);
  await page.locator(".tile").nth(n).click();
  await page.waitForSelector(".insp-card .kv dd");
  await mediaLoaded(page);
  // Where it is used arrives with its own request (the mock answers in 150 ms).
  await page.waitForTimeout(500);
};
// Upload states of the library, on the mock API: `?upload=slow` holds each file for seconds, `dup`
// answers with a picture the caller already has, `refuse` is a server 400 on a field.
const solidPng = (w, h, [r, g, b]) => {
  const chunk = (type, data) => {
    const head = Buffer.alloc(8);
    head.writeUInt32BE(data.length);
    head.write(type, 4, "latin1");
    const crc = Buffer.alloc(4);
    crc.writeUInt32BE(crc32(Buffer.concat([head.subarray(4), data])));
    return Buffer.concat([head, data, crc]);
  };
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(w, 0);
  ihdr.writeUInt32BE(h, 4);
  ihdr.set([8, 2, 0, 0, 0], 8);
  const row = Buffer.concat([Buffer.from([0]), Buffer.from(Array.from({ length: w }, () => [r, g, b]).flat())]);
  const raw = Buffer.concat(Array.from({ length: h }, () => row));
  return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk("IHDR", ihdr), chunk("IDAT", deflateSync(raw)), chunk("IEND", Buffer.alloc(0))]);
};
const pic = (name, rgb) => ({ name, mimeType: "image/png", buffer: solidPng(64, 48, rgb) });
const TRAY_FILES = ["harbour-at-dawn", "quiet-street", "lamp", "market-stall", "old-bridge-at-the-end-of-a-very-long-afternoon-walk", "chimney"].map((n, i) => pic(`${n}.png`, [196 - i * 20, 86 + i * 10, 31 + i * 25]));
// The uploaded plugins block in view (the shot is the viewport): its heading clear of the sticky top bar, or, with `at`,
// that part of it (a question, the upload's note) in the middle. `then` acts on the page first.
const PKG_PLUGINS = "#pk-p-installed section:has(input[type=file])";
const toPkg = (then, at) => async (page) => {
  await then?.(page);
  const el = page.locator(at ?? "#pk-p-installed [role=alert]:not([hidden]), " + PKG_PLUGINS).first();
  await el.evaluate((e, middle) => {
    e.style.scrollMarginTop = "88px";
    e.scrollIntoView({ block: middle ? "center" : "start" });
  }, Boolean(at));
};
const pkgUpload = async (page, name, until) => {
  await page.locator(PKG_PLUGINS + " input[type=file]").setInputFiles({ name, mimeType: "application/zip", buffer: Buffer.from("PK") });
  await page.waitForSelector(PKG_PLUGINS + " [role=status] " + until);
};
const pick = (page, ...files) => page.locator(".up-add input[type=file]").setInputFiles(files);
// A comment row, loaded.
const CM = ".cmt";
// Sample code for the plugin code fields (options/code.ts): every token kind, and a long line.
const CODE_CSS = `/* Brand colors */
:root { --brand: #e11d48; }
.site-name::after { content: " \\2014 notes"; color: var(--brand) !important; }
@media (max-width: 600px) {
  main > p:first-child { font-size: 1.125rem; margin-block: 0 1.5em; padding-inline: calc(4px + 1vw); }
}
`;
const CODE_HTML = `<meta name="theme-color" content="#e11d48">
<!-- Analytics -->
<script async src="https://stats.example.org/a.js" data-site="notes"></script>
<script>
  window.dataLayer = window.dataLayer || []; // queue until loaded
  dataLayer.push({ event: "view", path: location.pathname, at: Date.now() });
</script>
<style>.banner { background: #fde68a; padding: 8px 12px; }</style>
`;
const IMP_READY = ".settings-main .btn.primary";
const IMP_FILE = ".settings-main input[type=file]";
/** The import up to its preview, or, with `stop`, begun and past that many posts (or halted by `?import=`); then `act`. */
const imported = (stop, act, posts = 14, more = []) => async (page) => {
  // The state before this one may have left an import part of the way.
  await page.evaluate(async () => {
    for (const { name } of await indexedDB.databases()) indexedDB.deleteDatabase(name);
  });
  await page.reload({ waitUntil: "networkidle" });
  await page.setInputFiles(IMP_FILE, importSample(posts, more));
  await page.waitForSelector(".settings-main .sw", { timeout: 60_000 });
  if (stop !== null) {
    await page.locator(".settings-main .btn.primary").click();
    await page.waitForFunction((n) => Number(document.querySelector("[role=progressbar]")?.getAttribute("aria-valuetext")?.match(/\d+/)?.[0]) >= n, stop, { timeout: 30_000 });
    if (new URL(page.url()).searchParams.has("import")) await page.waitForSelector(".settings-main .btn-row .btn.primary");
  }
  await act?.(page);
};
const finished = async (page) => {
  await page.locator(".settings-main .btn.primary").click();
  await page.waitForSelector('.settings-main a.btn.primary[href="/admin/"]', { timeout: 60_000 });
};
const back = async (page) => {
  await page.reload({ waitUntil: "networkidle" });
  await page.waitForSelector(".settings-main .btn.primary + input[type=file] + .btn, .settings-main .btn-row .btn:not(.primary)");
};
const STATES = [
  ["posts", "/admin/", ROWS],
  ["posts-draft", "/admin/?status=draft", ROWS],
  ["posts-scheduled", "/admin/?status=scheduled", ROWS],
  ["posts-published", "/admin/?status=published", ROWS],
  ["posts-trash", "/admin/?status=trashed", ROWS],
  ["posts-filter-empty", "/admin/?status=scheduled&mock=empty", "main .empty"],
  ["posts-search", "/admin/?q=notes", ROWS],
  ["posts-search-draft", "/admin/?status=draft&q=da%20lat", ROWS],
  ["posts-search-empty", "/admin/?q=walrus", "main .empty"],
  ["posts-search-error", "/admin/?q=notes&mock=error", "main [role=alert]"],
  ["posts-search-offline", "/admin/?q=notes&mock=offline", "main [role=alert]"],
  ["pages-search", "/admin/pages?q=about", ROWS],
  // Phones: the search key opened over the header, before typing.
  ["posts-search-key", "/admin/", ROWS, (page) => page.click(".q-toggle"), (w) => w < 600],
  // Sidebar sub-items and tags (sidenav.ts); the filter row carries the same counts below 1100 px.
  ["posts-tag", "/admin/?tag=10", ROWS],
  ["posts-tags-many", "/admin/?tags=many", ROWS],
  ["posts-tags-none", "/admin/?tags=none", ROWS],
  ["posts-tags-error", "/admin/?tags=error", ROWS],
  ["posts-counts-cap", "/admin/?counts=cap", ROWS],
  ["posts-writer", "/admin/?role=writer", ROWS],
  [
    "posts-more",
    "/admin/",
    ROWS,
    async (page) => {
      await page.locator(".more .btn").scrollIntoViewIfNeeded();
    },
  ],
  [
    "posts-strip",
    "/admin/",
    ROWS,
    async (page) => {
      await seedKept(page);
      await page.reload({ waitUntil: "networkidle" });
      await page.waitForSelector(".device .row");
      await listed(page);
    },
  ],
  ["pages", "/admin/pages", ROWS],
  ["pages-empty", "/admin/pages?mock=empty", "main .empty"],
  ["media", "/admin/media", MEDIA_GRID, mediaLoaded],
  ["media-nodesc", "/admin/media?show=missing_alt", MEDIA_GRID, mediaLoaded],
  ["media-unused", "/admin/media?show=unused", MEDIA_GRID, mediaLoaded],
  ["media-empty", "/admin/media?mock=empty", ".media .empty"],
  ["media-error", "/admin/media?media=error", ".media [role=alert]"],
  ["media-details", "/admin/media", MEDIA_GRID, openDetails(0)],
  ["media-details-nodesc", "/admin/media", MEDIA_GRID, openDetails(1)],
  ["media-viewer", "/admin/media", MEDIA_GRID, async (page) => {
    await mediaLoaded(page);
    await page.locator(".peek").first().click();
    await page.waitForSelector(".lb img");
    await settle(page, ".lb");
  }],
  ["media-delete-confirm", "/admin/media", MEDIA_GRID, async (page) => {
    await openDetails(1)(page);
    await page.locator(".insp-card .btn.danger").click();
    await page.waitForSelector(".confirm");
    await settle(page, ".pop");
  }],
  ["media-in-use", "/admin/media", MEDIA_GRID, async (page) => {
    await openDetails(0)(page);
    await page.locator(".insp-card .btn.danger").click();
    await page.waitForSelector(".confirm");
    await page.locator(".confirm .btn.danger").click();
    await page.waitForSelector(".del-note .chip");
  }],
  ["media-writer", "/admin/media?role=writer", MEDIA_GRID, openDetails(1)],
  ["media-upload-progress", "/admin/media?upload=slow", MEDIA_GRID, async (page) => {
    await mediaLoaded(page);
    await pick(page, pic("harbour-at-dawn.png", [196, 86, 31]), pic("quiet-street.png", [95, 122, 98]), pic("lamp.png", [154, 166, 173]));
    // Two are out, the third waits; the bars have moved a little.
    await page.waitForFunction(() => [...document.querySelectorAll(".up-state")].filter((s) => s.textContent.includes("%")).length === 2 && document.querySelectorAll(".up-row").length === 3);
    await page.waitForTimeout(3600);
  }],
  ["media-upload-drop", "/admin/media", MEDIA_GRID, async (page) => {
    await mediaLoaded(page);
    await page.evaluate(() => {
      const dt = new DataTransfer();
      dt.items.add(new File([new Uint8Array(4)], "x.png", { type: "image/png" }));
      document.querySelector(".media-main").dispatchEvent(new DragEvent("dragenter", { dataTransfer: dt, bubbles: true, cancelable: true }));
    });
    await page.waitForSelector(".media-main.over");
  }],
  ["media-upload-exists", "/admin/media?upload=dup", MEDIA_GRID, async (page) => {
    await mediaLoaded(page);
    await pick(page, pic("harbour.png", [196, 86, 31]));
    // On a phone the details cover the row, and the toast says it.
    await page.waitForSelector(".up-row.is-dup", { state: "attached" });
    await page.waitForSelector(".toast");
    await page.waitForSelector(".insp-card .kv dd");
    await mediaLoaded(page);
    await page.waitForTimeout(500);
  }],
  ["media-upload-error", "/admin/media?upload=refuse", MEDIA_GRID, async (page) => {
    await mediaLoaded(page);
    await pick(page, pic("lies.png", [196, 86, 31]), { name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("hello") });
    await page.waitForFunction(() => document.querySelectorAll(".up-row.is-err").length === 2);
    await settle(page, ".tray");
  }],
  // A large file the Worker ran out of CPU on (Free plan): the row names the size that works.
  ["media-upload-heavy", "/admin/media?upload=heavy", MEDIA_GRID, async (page) => {
    await mediaLoaded(page);
    await pick(page, { name: "panorama.pdf", mimeType: "application/pdf", buffer: Buffer.alloc(9_000_000, "%PDF-1.7 ") });
    await page.waitForSelector(".up-row.is-err");
    await settle(page, ".tray");
  }],
  // The daily upload cap is reached: the row says so and has no Retry button.
  ["media-daily-quota", "/admin/media?upload=quota", MEDIA_GRID, async (page) => {
    await mediaLoaded(page);
    await pick(page, pic("harbour-at-dawn.png", [196, 86, 31]));
    await page.waitForSelector(".up-row.is-err");
  }],
  // Sizes after an upload (mock encoder): `?sizes=slow` is still making them, `none` finds no encoder, `part` makes WebP only.
  ["media-sizes-progress", "/admin/media?sizes=slow", MEDIA_GRID, async (page) => {
    await mediaLoaded(page);
    await pick(page, pic("harbour-at-dawn.png", [196, 86, 31]));
    await page.waitForFunction(() => [...document.querySelectorAll(".up-state")].some((s) => /\d of \d|\d\/\d/.test(s.textContent)));
    await page.waitForTimeout(500);
  }],
  ["media-sizes-fallback", "/admin/media?sizes=none", MEDIA_GRID, async (page) => {
    await mediaLoaded(page);
    await pick(page, pic("harbour-at-dawn.png", [196, 86, 31]));
    await page.waitForSelector(".up-row.is-note");
    await settle(page, ".tray");
  }],
  ["media-sizes-partial", "/admin/media?sizes=part", MEDIA_GRID, async (page) => {
    await mediaLoaded(page);
    await pick(page, pic("harbour-at-dawn.png", [196, 86, 31]));
    await page.waitForSelector(".up-row.is-note");
    await settle(page, ".tray");
  }],
  // The upload tray: one file, six files (two out, four waiting), an error row, and collapsed to its header.
  ["media-tray-one", "/admin/media?upload=slow", MEDIA_GRID, async (page) => {
    await mediaLoaded(page);
    await pick(page, pic("harbour-at-dawn.png", [196, 86, 31]));
    await page.waitForFunction(() => [...document.querySelectorAll(".tray .up-state")].some((s) => s.textContent.includes("%")));
    await settle(page, ".tray");
    await page.waitForTimeout(1500);
  }],
  ["media-tray-six", "/admin/media?upload=slow", MEDIA_GRID, async (page) => {
    await mediaLoaded(page);
    await pick(page, ...TRAY_FILES);
    await page.waitForFunction(() => document.querySelectorAll(".tray .up-row").length === 6 && [...document.querySelectorAll(".tray .up-state")].filter((s) => s.textContent.includes("%")).length === 2);
    await settle(page, ".tray");
    await page.waitForTimeout(1500);
  }],
  ["media-tray-error", "/admin/media?upload=refuse", MEDIA_GRID, async (page) => {
    await mediaLoaded(page);
    await pick(page, pic("lies.png", [196, 86, 31]), { name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("hello") });
    await page.waitForFunction(() => document.querySelectorAll(".tray .up-row.is-err").length === 2);
    await settle(page, ".tray");
  }],
  ["media-tray-collapsed", "/admin/media?upload=slow", MEDIA_GRID, async (page) => {
    await mediaLoaded(page);
    await pick(page, ...TRAY_FILES);
    await page.waitForFunction(() => document.querySelectorAll(".tray .up-row").length === 6);
    await page.locator(".tray-toggle").click();
    await page.waitForSelector(".tray-list", { state: "hidden" });
    await settle(page, ".tray");
  }],
  ["empty", "/admin/?mock=empty", "main .empty"],
  ["loading", "/admin/?mock=loading"],
  ["error", "/admin/?mock=error", "main [role=alert]"],
  ["offline", "/admin/?mock=offline", "main [role=alert]"],
  ["no-permission", "/admin/settings?role=writer"],
  ["settings", "/admin/settings", "#set-site_title", toCommentsSwitch],
  ["settings-upload-limit", "/admin/settings", "#set-upload-usage", toUploadLimit],
  ["settings-upload-limit-error", "/admin/settings", "#set-upload_daily_bytes", async (page) => {
    await (await centred(page.locator("#set-upload_daily_bytes"))).fill("0.25");
    await (await centred(page.locator("button[type=submit]"))).click();
    await page.waitForSelector("#set-upload_daily_bytes-err:not([hidden])");
    await toUploadLimit(page);
  }],
  ["settings-upload-limit-unavailable", "/admin/settings?usage=error", "#set-upload-usage", toUploadLimit],
  // The Cloudflare plan: detected free (Paid cannot be chosen), detected paid, nothing detected, the owner's override, and anonymity with Paid.
  ["settings-plan-free", "/admin/settings?plan=free", "#set-plan-note", toPlan],
  ["settings-plan-paid", "/admin/settings?plan=paid", "#set-plan-note", toPlan],
  ["settings-plan-unknown", "/admin/settings?plan=unknown", "#set-plan-note", toPlan],
  ["settings-plan-override", "/admin/settings?plan=override", "#set-plan-note", toPlan],
  ["settings-plan-anon-paid", "/admin/settings?plan=paid&settings=anon", "#set-plan-anon", toPlan],
  ["settings-plan-anon-free", "/admin/settings?plan=free&settings=anon", "#set-plan-anon-free", toPlan],
  ["settings-help-general", "/admin/settings", "#set-site_title-help-btn", openHelp("#set-site_title-help-btn")],
  ["settings-help-language", "/admin/settings", "#set-multilang-help-btn", openHelp("#set-multilang-help-btn")],
  ["settings-anon-on", "/admin/settings", "#set-anonymity", flipAnon],
  ["settings-anon-refused", "/admin/settings?settings=anon_wrong", "#set-anonymity", flipAnonWrong],
  ["settings-anon-passkey", "/admin/settings", "#set-anonymity", flipAnonPasskey],
  ["settings-anon-off", "/admin/settings?settings=anon", "#set-anonymity", flipAnon],
  ["settings-help-anonymity", "/admin/settings", "#set-anonymity-help-btn", openHelp("#set-anonymity-help-btn")],
  ["settings-help-cloudflare", "/admin/settings?plan=free", "#set-cloudflare_plan-help-btn", openHelp("#set-cloudflare_plan-help-btn")],
  // The first-run checklist on Posts: a new owner (nothing done), a site that has a title, a language and posts, and one step skipped.
  ["onboarding-new", "/admin/?mock=empty", ".onb"],
  ["onboarding-partial", "/admin/", ".onb"],
  [
    "onboarding-skipped",
    "/admin/",
    ".onb",
    async (page) => {
      await page.evaluate(() => document.querySelector(".onb-act button.ib").click());
    },
  ],
  ["settings-empty", "/admin/settings?mock=empty", "#set-site_title"],
  ["settings-loading", "/admin/settings?mock=loading"],
  ["settings-error", "/admin/settings?mock=error", "main [role=alert]"],
  // Settings > People: the list, its states, a confirm, the server's refusal, and the invitations.
  ["users", "/admin/settings/users", ".usr"],
  [
    "users-help",
    "/admin/settings/users",
    ".inv",
    async (page) => {
      await page.evaluate(() => document.querySelector("button.btn.primary[aria-expanded]").click());
      await openHelp("#inv-role-help-btn")(page);
    },
  ],
  ["users-empty", "/admin/settings/users?mock=empty", ".settings-main .empty"],
  ["users-loading", "/admin/settings/users?mock=loading"],
  ["users-error", "/admin/settings/users?users=error", ".settings-main [role=alert] .empty"],
  [
    "users-offline",
    "/admin/settings/users",
    ".usr",
    async (page) => {
      await page.evaluate(() => {
        Object.defineProperty(navigator, "onLine", { get: () => false });
        dispatchEvent(new Event("offline"));
      });
      await page.waitForSelector(".usr [data-act=more]:disabled");
    },
  ],
  [
    "users-confirm-delete",
    "/admin/settings/users",
    ".usr",
    personAsk(4, 2),
  ],
  ["users-confirm-role", "/admin/settings/users", ".usr", personAsk(4, 0, { role: "owner" })],
  ["users-locked", "/admin/settings/users?auth=locked", ".usr", personAsk(7, 2, { password: "correct horse battery" })],
  ["users-wrong-password", "/admin/settings/users?auth=reauth_wrong", ".usr", personAsk(4, 1, { password: "not my password" })],
  [
    "users-last-owner",
    "/admin/settings/users?users=last_owner",
    ".usr",
    personAsk(2, 0, { role: "writer", password: "correct horse battery" }),
  ],
  [
    "users-invites",
    "/admin/settings/users",
    ".inv",
    async (page) => {
      await page.locator("#inv-h").scrollIntoViewIfNeeded();
    },
  ],
  [
    "users-invite-form",
    "/admin/settings/users",
    ".inv",
    async (page) => {
      await page.evaluate(() => document.querySelector("button.btn.primary[aria-expanded]").click());
      await page.locator(".usr-add .seg button").nth(1).click();
      await page.locator("#inv-h").scrollIntoViewIfNeeded();
      await page.locator(".usr-add").scrollIntoViewIfNeeded();
    },
  ],
  [
    "users-invite-created",
    "/admin/settings/users",
    ".inv",
    async (page) => {
      await page.evaluate(() => document.querySelector("button.btn.primary[aria-expanded]").click());
      await page.fill("#inv-ask-password", "correct horse battery");
      await page.locator(".usr-add button[type=submit]").click();
      await page.waitForSelector("input[readonly]");
      await page.locator("#inv-h").scrollIntoViewIfNeeded();
    },
  ],
  // Settings > Webhooks: the list, every state, the create form, its refusals, and the one-time secret.
  ["tags", "/admin/tags", ROWS],
  ["tags-sections", "/admin/tags?sections=some", ROWS],
  ["tags-sections-full", "/admin/tags?sections=full&tags=many", ROWS],
  ["tags-sections-empty", "/admin/tags?sections=none", ROWS],
  ["tags-sections-writer", "/admin/tags?sections=some&role=writer", ROWS],
  ["tags-empty", "/admin/tags?mock=empty", ".main .empty"],
  ["tags-offline", "/admin/tags?mock=offline", ".main [role=alert] .empty"],
  ["series", "/admin/series", ROWS],
  ["tags-menu", "/admin/tags", ROWS, async (page) => page.locator(".row-act .ib").nth(1).click()],
  [
    "tags-delete-confirm",
    "/admin/tags",
    ROWS,
    async (page) => {
      await page.locator(".row-act .ib").nth(1).click();
      await page.locator(".pop .menu-item").nth(2).click();
      await page.waitForFunction(() => /\d/.test(document.querySelector(".confirm-q .hint")?.textContent ?? ""));
    },
  ],
  [
    "tags-rename-taken",
    "/admin/tags",
    ROWS,
    async (page) => {
      await page.locator(".row-act .ib").nth(1).click();
      await page.locator(".pop .menu-item").nth(0).click();
      await page.fill("#tx-slug", "notes");
      await page.locator("form.confirm button[type=submit]").click();
      await page.waitForSelector("#tx-slug[aria-invalid=true]");
    },
  ],
  [
    "tags-merge",
    "/admin/tags",
    ROWS,
    async (page) => {
      await page.locator(".row-act .ib").nth(1).click();
      await page.locator(".pop .menu-item").nth(1).click();
      await page.fill("#tx-into", "ha noi");
      await page.waitForSelector("#tx-into-list [role=option]");
      await page.keyboard.press("Enter");
      await page.waitForFunction(() => /\d/.test(document.querySelector(".confirm-q > .hint")?.textContent ?? ""));
    },
  ],
  ["posts-menu", "/admin/", ROWS, async (page) => page.locator(".head .ib.rail-only").click(), (w) => w < 1100],
  ["redirects", "/admin/settings/redirects", ROWS],
  [
    "redirects-help",
    "/admin/settings/redirects",
    ROWS,
    async (page) => {
      await page.evaluate(() => document.querySelector(".rd-add button[aria-expanded], button.btn[aria-expanded]").click());
      await openHelp("#rd-from-help-btn")(page);
    },
  ],
  ["redirects-empty", "/admin/settings/redirects?redirects=0", ".settings-main .empty"],
  [
    "redirects-loop",
    "/admin/settings/redirects",
    ROWS,
    async (page) => {
      await page.evaluate(() => document.querySelector(".rd-add button[aria-expanded], button.btn[aria-expanded]").click());
      await page.fill("#rd-from", "/tag/cooking");
      await page.fill("#rd-to", "/tag/food");
      await page.locator(".rd-add button[type=submit]").click();
      await page.waitForSelector("#rd-to[aria-invalid=true]");
      await page.locator(".rd-add").scrollIntoViewIfNeeded();
    },
  ],
  [
    "redirects-edit",
    "/admin/settings/redirects",
    ROWS,
    async (page) => {
      await page.locator(".row-act .ib").nth(1).click();
      await page.locator(".pop .menu-item").first().click();
      await page.locator(".rd-add").scrollIntoViewIfNeeded();
    },
  ],
  ["import", "/admin/settings/import", IMP_READY],
  ["import-bad-file", "/admin/settings/import", IMP_READY, async (page) => {
    await page.setInputFiles(IMP_FILE, { name: "holiday.xml", mimeType: "text/xml", buffer: Buffer.from("hello") });
    await page.waitForSelector(".settings-main [role=alert]:not(:empty)");
  }],
  ["import-preview", "/admin/settings/import", IMP_READY, imported(null)],
  ["import-preview-open", "/admin/settings/import", IMP_READY, imported(null, async (page) => {
    await page.locator(".imp-grp > summary").nth(1).click();
    await page.locator(".imp-grp").nth(1).evaluate((el) => el.scrollIntoView({ block: "start" }));
    await page.waitForTimeout(300);
  })],
  ["import-preview-twins", "/admin/settings/import", IMP_READY, imported(null, async (page) => {
    const it = page.locator(".imp-grp", { hasText: /May be here already|C\u00f3 th\u1ec3 \u0111\u00e3 c\u00f3 s\u1eb5n/ });
    await it.locator("summary").click();
    await it.evaluate((el) => el.scrollIntoView({ block: "center" }));
    await page.waitForTimeout(300);
  }, 3, TWINS)],
  // Nothing but drafts, and those switched off.
  ["import-preview-off", "/admin/settings/import", IMP_READY, async (page) => {
    await page.setInputFiles(IMP_FILE, importSample(0, [], TWINS));
    await page.waitForSelector(".settings-main .sw");
    await page.locator('label.sw-hit[for="imp-keep-drafts"]').click();
    await settle(page, ".sw");
    await page.waitForTimeout(300);
  }],
  ["import-cut-file", "/admin/settings/import", IMP_READY, async (page) => {
    const whole = importSample(3);
    await page.setInputFiles(IMP_FILE, { ...whole, buffer: whole.buffer.subarray(0, whole.buffer.indexOf("<item>") + 80) });
    await page.waitForSelector(".settings-main [role=alert]:not(:empty)");
  }],
  ["import-preview-large", "/admin/settings/import?webhooks=1", IMP_READY, imported(null, undefined, 1500)],
  ["import-running", "/admin/settings/import", IMP_READY, imported(5)],
  ["import-stopped", "/admin/settings/import", IMP_READY, imported(5, (page) => page.locator(".settings-main .btn").first().click().then(() => page.waitForSelector(".btn.primary")))],
  ["import-over-ask", "/admin/settings/import?import=auth.forbidden", IMP_READY, imported(5, async (page) => {
    await page.locator(".settings-main .btn-row .btn:not(.primary)").click();
    await page.waitForSelector(".confirm");
    await settle(page, ".pop");
  })],
  // Closed part of the way: what the next visit says first, then what it says to another file.
  ["import-saved", "/admin/settings/import?import=auth.forbidden", IMP_READY, imported(5, back)],
  ["import-other-file", "/admin/settings/import?import=auth.forbidden", IMP_READY, imported(5, async (page) => {
    await back(page);
    await page.setInputFiles(IMP_FILE, importSample(3));
    await page.waitForSelector(".btn.primary + input[type=file] + .btn");
  })],
  ...["network", "auth.unauthenticated", "auth.forbidden", "demo.read_only", "store.daily_limit"].map((code) => [`import-${code.split(".").at(-1).replaceAll("_", "-")}`, `/admin/settings/import?import=${code}`, IMP_READY, imported(5)]),
  ["import-done", "/admin/settings/import", IMP_READY, imported(null, finished)],
  ["import-done-open", "/admin/settings/import?import=api.body_too_large", IMP_READY, imported(null, async (page) => {
    await finished(page);
    await page.locator(".imp-grp > summary").first().click();
    await page.locator(".imp-grp").first().evaluate((el) => el.scrollIntoView({ block: "start" }));
    await page.waitForTimeout(300);
  })],
  ["webhooks", "/admin/settings/webhooks", ".item"],
  [
    "webhooks-help",
    "/admin/settings/webhooks",
    ".item",
    async (page) => {
      await page.evaluate(() => document.querySelector("button.btn.primary[aria-expanded]").click());
      await openHelp("#wh-new-url-help-btn")(page);
    },
  ],
  ["webhooks-long-error", "/admin/settings/webhooks?webhooks=long", ".item"],
  // A webhook saved on a port the server no longer sends to: its note, centred above the phone nav.
  ["webhooks-port", "/admin/settings/webhooks", ".wh-port", (page) => page.locator(".wh-port").evaluate((el) => el.scrollIntoView({ block: "center" }))],
  [
    "webhooks-port-confirm",
    "/admin/settings/webhooks",
    ".wh-port",
    async (page) => {
      await page.locator('.item[data-id="6"] [data-act=fix-port]').click();
      await page.waitForSelector(".confirm.inline");
    },
  ],
  [
    "webhooks-port-done",
    "/admin/settings/webhooks",
    ".wh-port",
    async (page) => {
      await page.locator('.item[data-id="6"] [data-act=fix-port]').click();
      await page.waitForSelector(".confirm");
      await page.locator(".confirm .btn.primary").click();
      await page.waitForSelector("input[readonly]");
    },
  ],
  ["webhooks-empty", "/admin/settings/webhooks?webhooks=0", ".settings-main .empty"],
  ["webhooks-loading", "/admin/settings/webhooks?mock=loading"],
  ["webhooks-error", "/admin/settings/webhooks?webhooks=error", ".settings-main [role=alert] .empty"],
  ["webhooks-writer", "/admin/settings/webhooks?role=writer"],
  [
    "webhooks-offline",
    "/admin/settings/webhooks",
    ".item",
    async (page) => {
      await page.evaluate(() => {
        Object.defineProperty(navigator, "onLine", { get: () => false });
        dispatchEvent(new Event("offline"));
      });
      await page.waitForSelector(".item .sw:disabled");
    },
  ],
  [
    "webhooks-form",
    "/admin/settings/webhooks",
    ".item",
    async (page) => {
      await page.evaluate(() => document.querySelector("button.btn.primary[aria-expanded]").click());
      await page.locator(".wh-add").scrollIntoViewIfNeeded();
    },
  ],
  [
    "webhooks-created",
    "/admin/settings/webhooks",
    ".item",
    async (page) => {
      await page.evaluate(() => document.querySelector("button.btn.primary[aria-expanded]").click());
      await page.fill("#wh-new-url", "https://hooks.example.com/new");
      await (await centred(page.locator(".wh-add input.cb").first())).check();
      await (await centred(page.locator(".wh-add button[type=submit]"))).click();
      await page.waitForSelector("input[readonly]");
    },
  ],
  [
    "webhooks-field-errors",
    "/admin/settings/webhooks",
    ".item",
    async (page) => {
      await page.evaluate(() => document.querySelector("button.btn.primary[aria-expanded]").click());
      await page.fill("#wh-new-url", "http://insecure.example.com");
      await (await centred(page.locator(".wh-add button[type=submit]"))).click();
      await page.waitForSelector("#wh-ev-err:not([hidden])");
      await (await centred(page.locator(".wh-add input.cb").nth(1))).check();
      await (await centred(page.locator(".wh-add button[type=submit]"))).click();
      await page.waitForSelector("#wh-url-err:not([hidden])");
      await page.locator(".wh-add").scrollIntoViewIfNeeded();
    },
  ],
  ...[
    ["webhooks-key-invalid", "key"],
    ["webhooks-limit", "limit"],
  ].map(([name, flag]) => [
    name,
    `/admin/settings/webhooks?webhooks=${flag}`,
    ".item",
    async (page) => {
      await page.evaluate(() => document.querySelector("button.btn.primary[aria-expanded]").click());
      await page.fill("#wh-new-url", "https://hooks.example.com/new");
      await (await centred(page.locator(".wh-add input.cb").first())).check();
      await (await centred(page.locator(".wh-add button[type=submit]"))).click();
      await page.waitForSelector(".wh-add .auth-alert:not(:empty)");
      await page.locator(".wh-add").scrollIntoViewIfNeeded();
    },
  ]),
  [
    "webhooks-confirm-delete",
    "/admin/settings/webhooks",
    ".item",
    async (page) => {
      await page.locator('.item[data-id="2"] [data-act=delete]').click();
      await page.waitForSelector(".confirm");
      await settle(page, ".pop");
    },
  ],
  [
    "webhooks-rotate-confirm",
    "/admin/settings/webhooks",
    ".item",
    async (page) => {
      await (await centred(page.locator('.item[data-id="2"] [data-act=rotate]'))).click();
      await page.waitForSelector(".confirm");
      await settle(page, ".pop");
    },
  ],
  [
    "webhooks-rotated",
    "/admin/settings/webhooks",
    ".item",
    async (page) => {
      await (await centred(page.locator('.item[data-id="2"] [data-act=rotate]'))).click();
      await page.waitForSelector(".confirm");
      await (await centred(page.locator(".confirm .btn.danger"))).click();
      await page.waitForSelector("input[readonly]");
      await page.locator("input[readonly]").scrollIntoViewIfNeeded();
    },
  ],
  [
    "webhooks-gone",
    "/admin/settings/webhooks?webhooks=gone",
    ".item",
    async (page) => {
      await page.locator('.item[data-id="3"] .sw').click({ force: true });
      await page.waitForSelector(".toast");
      await settle(page, ".toast");
    },
  ],
  [
    "settings-offline",
    "/admin/settings",
    "#set-site_title",
    async (page) => {
      await page.context().setOffline(true);
      await page.waitForSelector(".banner");
      await page.waitForSelector("#set-site_title");
      await page.context().setOffline(false);
    },
  ],
  // The questions the admin asks in place of the row's buttons (#338): one block per confirm, shot with the row it is about.
  [
    "settings-multilang-off",
    "/admin/settings",
    "#set-multilang",
    async (page) => {
      await page.evaluate(() => document.querySelector("#set-multilang").click());
      await page.click("button[type=submit]");
      await page.waitForSelector(".confirm.inline");
    },
  ],
  // A turn-off refused for the day's writes: the message sits under the switch, the switch is back on.
  ...[
    ["settings-multilang-off-refused", "off_over_d1"],
    ["settings-multilang-off-refused-never", "off_over_d1_never"],
  ].map(([name, flag]) => [
    name,
    `/admin/settings?settings=${flag}`,
    "#set-multilang",
    async (page) => {
      await page.evaluate(() => document.querySelector("#set-multilang").click());
      await page.click("button[type=submit]");
      await page.waitForSelector(".confirm.inline");
      await page.locator(".confirm.inline .btn-row button").nth(1).click();
      await page.waitForSelector("#set-multilang-err:not([hidden])");
      await page.locator("#set-multilang-err").scrollIntoViewIfNeeded();
    },
  ]),
  [
    "redirects-delete-confirm",
    "/admin/settings/redirects",
    ROWS,
    async (page) => {
      await page.locator(".row-act .ib").nth(1).click();
      await page.locator(".pop .menu-item").nth(1).click();
      await page.waitForSelector(".confirm.inline");
    },
  ],
  [
    "users-invite-revoke-confirm",
    "/admin/settings/users",
    ".inv",
    async (page) => {
      await page.locator("#inv-h").scrollIntoViewIfNeeded();
      await page.locator(".inv [data-act=revoke]").first().click();
      await page.waitForSelector(".confirm.inline");
    },
  ],
  [
    "settings-saved",
    "/admin/settings",
    "#set-site_title",
    async (page) => {
      await page.fill("#set-site_title", "B\u1ebfp nh\u00e0 Lan");
      await page.fill("#set-site_per_page", "20");
      await page.click("button[type=submit]");
      await page.waitForFunction(() => document.querySelector("[role=status]")?.textContent?.trim());
      await page.waitForTimeout(900);
    },
  ],
  [
    "settings-comments-off",
    "/admin/settings/comments",
    "#set-site_comments",
    async (page) => {
      await page.click("label[for=set-site_comments]");
      await page.waitForFunction(() => !document.querySelector("#set-site_comments").checked);
      await settle(page, ".sw");
    },
  ],
  ["bot-off", "/admin/settings/comments?bot=off", "#set-bot"],
  ["bot-no-token", "/admin/settings/comments?bot=neither", "#set-bot"],
  ["bot-no-switch", "/admin/settings/comments?bot=noswitch", "#set-bot"],
  ["bot-on", "/admin/settings/comments?bot=on", "#set-bot"],
  ["bot-origin", "/admin/settings/comments?bot=origin", "#set-bot"],
  ["bot-ask", "/admin/settings/comments?bot=off", "#set-bot", botAsk()],
  ["bot-busy", "/admin/settings/comments?bot=off&botslow", "#set-bot", botAsk({ password: "correct horse battery" }, "[aria-labelledby=set-bot] [role=status]:not([hidden])")],
  ["bot-done", "/admin/settings/comments?bot=off", "#set-bot", botAsk({ password: "correct horse battery" }, "[aria-labelledby=set-bot] .st.published")],
  ["bot-elsewhere", "/admin/settings/comments?bot=on&botfail=update.turnstile_elsewhere", "#set-bot", botAsk({ password: "correct horse battery" }, "[aria-labelledby=set-bot] .err")],
  ["bot-needs-permission", "/admin/settings/comments?bot=off&botfail=update.token_needs_turnstile", "#set-bot", botAsk({ password: "correct horse battery" }, "[aria-labelledby=set-bot] .err")],
  ["update-for-comments", "/admin/settings/update?for=comments", "#upd-h"],
  [
    "settings-comments-replies",
    "/admin/settings/comments",
    "#set-mail_replies",
    async (page) => {
      await page.locator("#set-mail_replies").scrollIntoViewIfNeeded();
      await settle(page, ".sw");
    },
  ],
  [
    "settings-field-error",
    "/admin/settings?settings=invalid",
    "#set-site_title",
    async (page) => {
      await page.fill("#set-site_per_page", "30");
      await page.click("button[type=submit]");
      await page.waitForSelector("#set-site_per_page-err:not([hidden])");
    },
  ],
  [
    "settings-invalid",
    "/admin/settings",
    "#set-site_title",
    async (page) => {
      await page.fill("#set-site_per_page", "99");
      await page.click("button[type=submit]");
      await page.waitForSelector("#set-site_per_page-err:not([hidden])");
    },
  ],
  // Appearance and Plugins (generated from declarations; the mock's flags force each state).
  // Two tabs each: Installed (the list) and Options (`?tab=options`, the form).
  ["themes", "/admin/settings/appearance", "section[aria-label] .pk-list"],
  // The Remove question on an installed uploaded theme (packages/index.ts, kind theme).
  ["themes-remove", "/admin/settings/appearance", "#th-p-installed section:has(input[type=file]) [data-pkg]", toPkg(async (page) => {
    await page.locator("#th-p-installed section:has(input[type=file]) [data-pkg^='studio/'] .btn.quiet").click();
    await page.waitForSelector(".confirm");
  }, ".confirm")],
  // Before a package's code first runs (packages/consent.ts): the first Use of a theme, an uploaded plugin's switch, an update.
  ["themes-code", "/admin/settings/appearance", "#th-p-installed [data-pkg^='ink/paper@1.1.0']", toPkg(async (page) => {
    await page.locator("#th-p-installed [data-pkg^='ink/paper@1.1.0'] .pk-end button").first().click();
    await page.waitForSelector(".confirm");
  }, ".confirm")],
  ["themes-code-unsigned", "/admin/settings/appearance", "#th-p-installed [data-pkg^='studio/']", toPkg(async (page) => {
    await page.locator("#th-p-installed [data-pkg^='studio/'] .pk-end button").first().click();
    await page.waitForSelector(".confirm");
  }, ".confirm")],
  ["themes-update", "/admin/settings/appearance?packages=active", "#th-p-installed [data-pkg^='ink/paper@1.2.0'] input.sw", toPkg(async (page) => {
    await page.locator("#th-p-installed [data-pkg^='ink/paper@1.2.0'] .btn").filter({ hasText: "1.3.0" }).click();
    await page.waitForSelector(".confirm");
  }, ".confirm")],
  ["plugins-code", "/admin/settings/plugins?server=on", "#pkn-mailer", toPkg(async (page) => {
    await page.locator("#pk-p-installed .pk:has(#pkn-mailer) label.sw-hit").click();
    await page.waitForSelector(".confirm");
  }, ".confirm")],
  // The same switch on the theme in use (an update is offered too), off, as the owner first sees it.
  ["themes-auto", "/admin/settings/appearance?packages=active", "#th-p-installed [data-pkg^='ink/paper@1.2.0'] input.sw", toPkg(undefined, "#th-p-installed [data-pkg^='ink/paper@1.2.0']")],
  ["themes-list-error", "/admin/settings/appearance?options=list-error", "#th-p-installed [role=alert]"],
  ["appearance", "/admin/settings/appearance?tab=options", "#app-excerpt_words"],
  ["appearance-help", "/admin/settings/appearance?tab=options", "#app-style-help-btn", openHelp("#app-style-help-btn")],
  ["appearance-bare", "/admin/settings/appearance?options=bare&tab=options", "#th-p-options .empty"],
  ["appearance-unavailable", "/admin/settings/appearance?options=unavailable&tab=options", "#th-p-options [role=alert]"],
  ["appearance-error", "/admin/settings/appearance?mock=error", "main [role=alert]"],
  [
    "appearance-saved",
    "/admin/settings/appearance?tab=options",
    "#app-excerpt_words",
    async (page) => {
      await page.fill("#app-excerpt_words", "60");
      await page.click("button[type=submit]");
      await page.waitForFunction(() => document.querySelector("[role=status]")?.textContent?.trim());
      await page.waitForTimeout(900);
    },
  ],
  [
    "appearance-field-error",
    "/admin/settings/appearance?options=invalid&tab=options",
    "#app-excerpt_words",
    async (page) => {
      await page.fill("#app-excerpt_words", "60");
      await page.click("button[type=submit]");
      await page.waitForSelector("#app-excerpt_words-err:not([hidden])");
    },
  ],
  [
    "appearance-invalid",
    "/admin/settings/appearance?tab=options",
    "#app-excerpt_words",
    async (page) => {
      await page.fill("#app-excerpt_words", "500");
      await page.click("button[type=submit]");
      await page.waitForSelector("#app-excerpt_words-err:not([hidden])");
    },
  ],
  [
    "appearance-reset-all",
    "/admin/settings/appearance?tab=options",
    "#app-excerpt_words",
    async (page) => {
      await page.getByRole("button", { name: "Reset all to defaults" }).or(page.getByRole("button", { name: "\u0110\u1eb7t l\u1ea1i t\u1ea5t c\u1ea3 v\u1ec1 m\u1eb7c \u0111\u1ecbnh" })).click();
      await page.waitForSelector("form .btn-row[role=group]:not([hidden])");
    },
  ],
  [
    "appearance-offline",
    "/admin/settings/appearance?tab=options",
    "#app-excerpt_words",
    async (page) => {
      await page.evaluate(() => {
        Object.defineProperty(navigator, "onLine", { get: () => false });
        dispatchEvent(new Event("offline"));
      });
      await page.waitForSelector(".banner");
    },
  ],
  ["plugins", "/admin/settings/plugins", ".pk-list"],
  ["plugins-options", "/admin/settings/plugins?tab=options", "#pk-p-options form"],
  ["plugins-help", "/admin/settings/plugins?tab=options", "#pk-p-options .help-btn", async (page) => openHelp("#pk-p-options .help-btn")(page)],
  ["plugins-options-empty", "/admin/settings/plugins?options=removed&tab=options", "#pk-p-options .empty"],
  ["plugins-empty", "/admin/settings/plugins?mock=empty", "main .empty"],
  ["plugins-error", "/admin/settings/plugins?mock=error", "main [role=alert]"],
  // Uploaded plugins (packages/index.ts, kind plugin): under the switch list, so each state scrolls to the block.
  ["plugin-packages", "/admin/settings/plugins", PKG_PLUGINS + " [data-pkg]", toPkg()],
  // The automatic update switch (packages/auto.ts) on the plugin in use, turned on: its toast and the saved switch.
  ["plugin-packages-auto", "/admin/settings/plugins", PKG_PLUGINS + " [data-pkg^='acme/lightbox@1.1.0'] input.sw", toPkg(async (page) => {
    await page.locator(PKG_PLUGINS + " [data-pkg^='acme/lightbox@1.1.0'] label.sw-hit").click();
    // Saved (the mock answers after 300 ms): the switch is on and the block is unlocked again.
    await page.waitForSelector(PKG_PLUGINS + " [data-pkg^='acme/lightbox@1.1.0'] input.sw:checked");
    await page.waitForFunction(() => !document.querySelector(".pk-list button:disabled"));
  }, PKG_PLUGINS + " [data-pkg^='acme/lightbox@1.1.0']")],
  ["plugin-packages-empty", "/admin/settings/plugins?packages=plugins-empty", PKG_PLUGINS + " .pk-list p.hint", toPkg()],
  ["plugin-packages-trust", "/admin/settings/plugins", PKG_PLUGINS + " [data-pkg]", toPkg(async (page) => {
    await page.locator(PKG_PLUGINS + " > .btn-row > .btn").click();
    await page.waitForSelector(".confirm.inline");
  }, ".confirm")],
  ["themes-trust", "/admin/settings/appearance", "#th-p-installed section:has(input[type=file]) [data-pkg]", toPkg(async (page) => {
    await page.locator("#th-p-installed section:has(input[type=file]) > .btn-row > .btn").click();
    await page.waitForSelector(".confirm.inline");
  }, ".confirm")],
  ["plugin-packages-warning", "/admin/settings/plugins", PKG_PLUGINS + " [data-pkg]", toPkg(async (page) => {
    await page.locator(PKG_PLUGINS + " [data-pkg^='studio/'] .pk-end button").first().click();
    await page.waitForSelector(".confirm");
  }, ".confirm")],
  ["plugin-packages-remove", "/admin/settings/plugins", PKG_PLUGINS + " [data-pkg]", toPkg(async (page) => {
    await page.locator(PKG_PLUGINS + " [data-pkg^='acme/seo'] .btn.quiet").click();
    await page.waitForSelector(".confirm");
  }, ".confirm")],
  ["plugin-packages-uploaded", "/admin/settings/plugins", PKG_PLUGINS + " [data-pkg]", toPkg((page) => pkgUpload(page, "notes-plugin-unsigned.zip", ".confirm-q"), PKG_PLUGINS + " [role=status]")],
  ["plugin-packages-upload-error", "/admin/settings/plugins", PKG_PLUGINS + " [data-pkg]", toPkg((page) => pkgUpload(page, "bad-plugin.zip", "[role=alert]"), PKG_PLUGINS + " [role=status]")],
  ["plugin-packages-list-error", "/admin/settings/plugins?packages=error", "#pk-p-installed [role=alert]:not([hidden])", toPkg()],
  [
    "plugin-tab",
    "/admin/settings/plugins?tab=options",
    ".seg.wrap",
    async (page) => {
      // The picker shows plugin names, translated: one of the two.
      await page.locator(".seg.wrap button", { hasText: /^(Reading progress|Ti\u1ebfn \u0111\u1ed9 \u0111\u1ecdc)$/ }).click();
      await page.waitForSelector("#plg-reading-progress-thickness");
    },
  ],
  [
    // Code fields (format = html): monospace areas under the group's warning line.
    "plugin-custom-html",
    "/admin/settings/plugins?tab=options",
    ".seg.wrap",
    async (page) => {
      // The picker shows plugin names, translated: one of the two.
      await page.locator(".seg.wrap button", { hasText: /^(Custom HTML|HTML tu\u1ef3 ch\u1ec9nh)$/ }).click();
      await page.waitForSelector("#plg-custom-html-tail");
      // Colored as it is typed: HTML with a <style> and a <script> body, one line longer than the field.
      await page.fill("#plg-custom-html-head", CODE_HTML);
      await page.waitForFunction(() => document.querySelector("#plg-custom-html-head").parentElement.querySelector(".tok-tag"));
    },
  ],
  [
    "plugin-custom-css",
    "/admin/settings/plugins?tab=options",
    ".seg.wrap",
    async (page) => {
      // The picker shows plugin names, translated: one of the two.
      await page.locator(".seg.wrap button", { hasText: /^(Custom CSS|CSS tu\u1ef3 ch\u1ec9nh)$/ }).click();
      await page.waitForSelector("#plg-custom-css-css");
      await page.fill("#plg-custom-css-css", CODE_CSS);
      await page.waitForFunction(() => document.querySelector("#plg-custom-css-css").parentElement.querySelector(".tok-property"));
      await page.locator("#plg-custom-css-css").scrollIntoViewIfNeeded();
    },
  ],
  [
    "plugin-switch-error",
    "/admin/settings/plugins?options=plugin-error",
    ".pk-list",
    async (page) => {
      await page.click(".pk-list label.sw-hit >> nth=1");
      await page.waitForSelector(".pk-list .err:not([hidden])");
    },
  ],
  ["syslog", "/admin/settings/log", ".log-btn"],
  ["update", "/admin/settings/update", "#upd-h"],
  [
    "syslog-detail",
    "/admin/settings/log",
    ".log-btn",
    async (page) => {
      // The webhook failure: an error code, a very long value, a level mark.
      const row = page.locator(".log-btn", { has: page.locator(".log-err") }).first();
      await row.click();
      await row.scrollIntoViewIfNeeded();
    },
  ],
  [
    "syslog-detail-redacted",
    "/admin/settings/log?kind=auth.token_created",
    ".log-btn",
    async (page) => {
      await page.locator(".log-btn").first().click();
    },
  ],
  ["syslog-filtered", "/admin/settings/log?level=error&kind=job.run&range=24h&q=zzz", "main .empty"],
  ["syslog-warnings", "/admin/settings/log?level=warning&range=7d", ".log-btn"],
  ["syslog-empty", "/admin/settings/log?log=empty", "main .empty"],
  ["syslog-loading", "/admin/settings/log?log=loading", ".rows[aria-busy]"],
  ["syslog-error", "/admin/settings/log?log=error", "main [role=alert]"],
  [
    "syslog-offline",
    "/admin/settings/log?log=offline",
    "main [role=alert]",
    async (page) => {
      await page.evaluate(() => {
        Object.defineProperty(navigator, "onLine", { get: () => false });
        dispatchEvent(new Event("offline"));
      });
      await page.waitForSelector(".banner");
      await page.waitForSelector("main [role=alert]");
    },
  ],
  ["syslog-writer", "/admin/settings/log?role=writer", ".empty"],
  ["not-found", "/admin/nope"],
  [
    "menu",
    "/admin/pages",
    null,
    async (page) => {
      await page.click("button.me");
      await page.waitForSelector(".pop");
      await settle(page, ".pop");
    },
  ],
  ["editor", "/admin/posts/1", EDITOR, pictures],
  [
    "editor-blocks",
    "/admin/posts/1",
    EDITOR,
    async (page) => {
      await line(page, "[!NOTE]");
    },
  ],
  [
    "bubble",
    "/admin/posts/1",
    EDITOR,
    async (page) => {
      await pictures(page);
      await (await line(page, "Ch\u1ee3 \u0110\u00e0 L\u1ea1t m\u1edf")).dblclick({ position: { x: 30, y: 10 } });
      await page.waitForSelector(".bubble");
      await settle(page, ".bubble");
    },
    // Touch screens have no bubble: the bottom bar acts on the selection.
    (w) => w >= 768,
  ],
  [
    "slash",
    "/admin/posts/1",
    EDITOR,
    async (page) => {
      const l = await line(page, "T\u00f4i ghi l\u1ea1i s\u1ed1 ch\u1eef");
      await l.click({ position: { x: 5, y: 5 } });
      await page.keyboard.press("Home");
      await page.keyboard.press("Enter");
      await page.keyboard.press("ArrowUp");
      await page.keyboard.type("/");
      await page.waitForSelector(".slash");
      await settle(page, ".pop");
    },
  ],
  [
    "focus",
    "/admin/posts/1",
    EDITOR,
    async (page) => {
      const l = await line(page, "T\u00f4i ghi l\u1ea1i s\u1ed1 ch\u1eef");
      await l.click({ position: { x: 5, y: 5 } });
      await page.click("[data-tool=more]");
      await page.waitForSelector(".pop [data-tool=focus]");
      await page.click(".pop [data-tool=focus]");
      await page.evaluate(() => document.querySelector(".cm-line.cm-cur")?.scrollIntoView({ block: "center" }));
      // The toast says focus mode is on, then leaves; the shot is of the writing.
      await page.waitForFunction(() => !document.querySelector(".toast"), null, { timeout: 6000 });
      await page.waitForTimeout(400);
    },
  ],
  // Shortcuts (editor/keys.ts): the sheet, the heading menu with its keys, jump to heading, find.
  [
    "keys-sheet",
    "/admin/posts/1",
    EDITOR,
    async (page) => {
      await page.click(EDITOR);
      await page.keyboard.press("ControlOrMeta+/");
      await page.waitForSelector("dialog.keys");
      await settle(page, "dialog.keys");
    },
  ],
  [
    "heading-menu",
    "/admin/posts/1",
    EDITOR,
    async (page) => {
      await page.click("[data-tool=heading]");
      await page.waitForSelector(".pop [role=menuitem]");
      await settle(page, ".pop");
    },
  ],
  [
    "jump",
    "/admin/posts/1",
    EDITOR,
    async (page) => {
      const l = await line(page, "T\u00f4i ghi l\u1ea1i s\u1ed1 ch\u1eef");
      await l.click({ position: { x: 5, y: 5 } });
      await page.keyboard.press("ControlOrMeta+Shift+o");
      await page.waitForSelector(".jump [role=option]");
      await settle(page, ".pop");
    },
  ],
  [
    "find",
    "/admin/posts/1",
    EDITOR,
    async (page) => {
      await page.click(EDITOR);
      await page.keyboard.press("ControlOrMeta+f");
      await page.waitForSelector(".findbar input");
      await page.keyboard.type("s\u01b0\u01a1ng");
      await page.keyboard.press("Enter");
      await page.waitForTimeout(300);
    },
  ],
  [
    // The sample post's table after Tab in it: columns padded, in the code font, next cell selected.
    "table",
    "/admin/posts/1",
    EDITOR,
    async (page) => {
      // CodeMirror draws only the lines on screen: the editor's own find brings the table up.
      await page.click(EDITOR);
      await page.keyboard.press("ControlOrMeta+f");
      await page.waitForSelector(".findbar input");
      await page.keyboard.type("| Th\u1ee9 hai |");
      await page.locator(".find-count").filter({ hasText: /\d/ }).waitFor();
      await page.keyboard.press("Enter");
      await page.locator(".find-count").filter({ hasText: /1\D+1/ }).waitFor();
      await page.keyboard.press("Escape");
      // Closing the panel hands focus back to the text a moment later (find is its own chunk).
      await page.waitForFunction(() => document.activeElement?.classList.contains("cm-content"));
      await page.keyboard.press("Tab");
      await page.waitForFunction(() => document.querySelector(".cm-table")?.textContent?.includes("| Ng\u00e0y    |"));
      await page.waitForTimeout(300);
    },
  ],
  [
    // Wrapped list and quote lines hang under their text (bullets, numbers, nested, tasks, a list in a quote).
    "lists",
    "/admin/posts/new",
    EDITOR,
    async (page) => {
      await page.click(EDITOR);
      const long = "s\u00e1ng nay tr\u1eddi l\u1ea1nh, s\u01b0\u01a1ng d\u00e0y, t\u00f4i \u0111i b\u1ed9 ra ch\u1ee3 mua rau c\u00f2n \u01b0\u1edbt";
      await page.keyboard.insertText(["- " + long, "  - " + long, "10. " + long, "- [ ] " + long, "> - " + long, "> " + long].join("\n"));
      await page.waitForTimeout(300);
    },
  ],
  [
    // Focus mode: body paragraphs dimmed (the caret's lit), the title not; no toast.
    "focus",
    "/admin/posts/1",
    EDITOR,
    async (page) => {
      await page.locator(".cm-line").nth(2).click();
      await page.keyboard.press("ControlOrMeta+.");
      await page.waitForTimeout(500);
    },
  ],
  [
    "split",
    "/admin/posts/1",
    EDITOR,
    (page) => previewIn(page, () => page.click(".seg button:nth-child(2)")),
    (w) => w >= 900,
  ],
  ["preview", "/admin/posts/1", EDITOR, (page) => previewIn(page, () => page.click(".seg button:last-child"))],
  ["new", "/admin/posts/new", EDITOR],
  // Publishing: a live post's Update button, the confirm, and the settings panel (a sheet over the text on phones).
  // Post 4, not 2: the "posts-strip" state leaves a kept draft for post 2, which asks first.
  ["editor-published", "/admin/posts/4", EDITOR, pictures],
  [
    "publish-confirm",
    "/admin/posts/1",
    EDITOR,
    async (page) => {
      await page.click(".ed-actions .btn.primary");
      await page.waitForSelector(".pubpop");
      await settle(page, ".pop");
    },
  ],
  [
    "publish-confirm-update",
    "/admin/posts/4",
    EDITOR,
    async (page) => {
      await page.click(".ed-actions .btn.primary");
      await page.waitForSelector(".pubpop");
      await settle(page, ".pop");
    },
  ],
  [
    "settings-tags",
    "/admin/posts/1?sections=some",
    EDITOR,
    async (page) => {
      await page.click("[data-panel-btn]");
      await page.waitForSelector(".panel .panel-body");
      await settle(page, ".panel");
      await page.locator(".panel .tag").first().scrollIntoViewIfNeeded();
    },
  ],
  [
    "settings-now",
    "/admin/posts/1",
    EDITOR,
    async (page) => {
      await page.click("[data-panel-btn]");
      await page.waitForSelector(".panel .panel-body");
      await settle(page, ".panel");
    },
  ],
  [
    "settings-later",
    "/admin/posts/1",
    EDITOR,
    async (page) => {
      await page.click("[data-panel-btn]");
      await page.waitForSelector(".panel .panel-body");
      await page.check('.panel input[name="pub-when"] >> nth=1');
      await page.waitForSelector("[data-at]:not([hidden])");
      await settle(page, ".panel");
      // The radio's fill eases in; the shot waits for it.
      await page.waitForTimeout(400);
    },
  ],
  ["settings-zone", "/admin/settings?settings=zone", "#set-site_timezone"],
  [
    "settings-later-zone",
    "/admin/posts/1?settings=zone",
    EDITOR,
    async (page) => {
      await page.click("[data-panel-btn]");
      await page.waitForSelector(".panel .panel-body");
      await page.check('.panel input[name="pub-when"] >> nth=1');
      await page.waitForSelector("[data-at]:not([hidden])");
      await settle(page, ".panel");
      await page.waitForTimeout(400);
    },
  ],
  [
    "settings-published",
    "/admin/posts/4",
    EDITOR,
    async (page) => {
      await page.click("[data-panel-btn]");
      await page.waitForSelector(".panel .panel-body");
      await settle(page, ".panel");
    },
  ],
  [
    "settings-scheduled",
    "/admin/posts/3",
    EDITOR,
    async (page) => {
      await page.click("[data-panel-btn]");
      await page.waitForSelector(".panel .panel-body");
      await settle(page, ".panel");
    },
  ],
  [
    "publish-confirm-later",
    "/admin/posts/1",
    EDITOR,
    async (page) => {
      await page.click("[data-panel-btn]");
      await page.waitForSelector(".panel .panel-body");
      await page.check('.panel input[name="pub-when"] >> nth=1');
      // Close the panel (a sheet over the text on phones): the choice stays.
      await page.click(".panel-head .ib");
      await page.waitForSelector(".panel .panel-body", { state: "hidden" });
      await page.click(".ed-actions .btn.primary");
      await page.waitForSelector(".pubpop");
      await settle(page, ".pop");
    },
  ],
  [
    "publish-offline",
    "/admin/posts/1",
    EDITOR,
    async (page) => {
      await page.evaluate(() => Object.defineProperty(navigator, "onLine", { get: () => false }));
      await page.click(".ed-actions .btn.primary");
      await page.waitForSelector(".pubpop");
      await settle(page, ".pop");
    },
  ],
  ...["unpublish", "trash"].map((act) => [
    `confirm-${act}`,
    "/admin/posts/4",
    EDITOR,
    async (page) => {
      await page.click("[data-panel-btn]");
      await page.waitForSelector(".panel .panel-body");
      await settle(page, ".panel");
      await page.click(`.panel [data-act=${act}]`);
      await page.waitForSelector(".confirm");
      await settle(page, ".pop");
    },
  ]),
  [
    "unpublished-changes",
    "/admin/posts/4",
    EDITOR,
    async (page) => {
      await pictures(page);
      await page.click(EDITOR);
      await page.keyboard.press("End");
      await page.keyboard.type(" Edited.");
      await page.waitForFunction(() => [...document.querySelectorAll(".saved")].some((e) => e.textContent?.trim()));
      await page.waitForTimeout(500);
    },
  ],
  [
    "demo-editor-refused",
    "/admin/posts/1?demo=1",
    EDITOR,
    async (page) => {
      await page.click(EDITOR);
      await page.keyboard.press("End");
      await page.keyboard.type(" Edited on the demo.");
      // The first autosave is refused: one toast, the text stays.
      await page.waitForSelector(".toast", { timeout: 15000 });
      await page.waitForTimeout(600);
    },
  ],
  [
    "demo-settings-refused",
    "/admin/settings?demo=1",
    "#set-site_title",
    async (page) => {
      await page.fill("#set-site_title", "Edited on the demo");
      await page.click("button[type=submit]");
      await page.waitForSelector(".toast", { timeout: 15000 });
      await page.waitForTimeout(600);
    },
  ],
  [
    "sync-slow",
    "/admin/posts/new?create=slow",
    EDITOR,
    async (page) => {
      await page.click(EDITOR);
      await page.keyboard.type("A first line that never reaches the server.");
      // Autosave starts after 3 s and the create is called slow after 20 s more.
      await page.waitForTimeout(24000);
    },
  ],
  ["trashed", "/admin/posts/5", EDITOR, async (page) => void (await page.waitForSelector(".banner [data-act=restore]"))],
  ["signin", "/admin/signin"],
  ["signin-demo", "/admin/signin?demo=1", ".auth-notice"],
  ["signin-wrong", "/admin/signin?auth=wrong", null, submitWith(SIGN)],
  ["signin-locked", "/admin/signin?auth=locked", null, submitWith(SIGN)],
  [
    "signin-turnstile",
    "/admin/signin?auth=turnstile_hold",
    null,
    async (page) => {
      await typed(page, SIGN);
      await page.click("button[type=submit]");
      // The always-pass widget solves itself, then the page sends the token by itself: busy again.
      await page.waitForSelector("button[type=submit]:disabled", { timeout: 15000 });
      await page.waitForTimeout(600);
    },
  ],
  ["signin-two-step", "/admin/signin?auth=two_step", null, toCodeStep],
  ["signin-two-step-wrong", "/admin/signin?auth=two_step_wrong", null, wrongCode],
  ["signin-passkey-origin", "/admin/signin?auth=origin", null, submitWith({}, "button[type=button]")],
  ["setup", "/admin/setup?code=7f3a-91c2"],
  ["setup-short", "/admin/setup?code=7f3a-91c2", null, submitWith({ ...ACCOUNT, password: "short", "password-repeat": "short" })],
  ["setup-invalid", "/admin/setup?auth=setup_invalid&code=0000-0000", null, submitWith(ACCOUNT)],
  ["reset", "/admin/reset"],
  ["reset-invalid", "/admin/reset?auth=setup_invalid", null, submitWith({ code: "0000-0000", ...RESET })],
  ["reset-expired", "/admin/reset?auth=reset_expired", null, submitWith({ code: "7f3a-91c2", ...RESET })],
  ["reset-taken", "/admin/reset?auth=reset_taken", null, submitWith({ code: "7f3a-91c2", ...RESET, login: "a-very-long-login-that-someone-else-already-uses-here" })],
  ["invite", "/admin/invite?code=b2d8-44e0"],
  ["invite-invalid", "/admin/invite?auth=invite_invalid&code=0000-0000", null, submitWith(ACCOUNT)],
  ["account", "/admin/account", PASSKEYS],
  ["account-empty", "/admin/account?passkeys=0", ".acct .empty"],
  ["account-add", "/admin/account", PASSKEYS, addForm],
  ["account-remove-confirm", "/admin/account", PASSKEYS, removeConfirm],
  ["account-name", "/admin/account", PASSKEYS, nameForm],
  ["account-two-step-off", "/admin/account?twostep=off", ".ts .btn-row"],
  ["account-two-step-setup", "/admin/account?twostep=off", ".ts .btn-row", setupQr],
  ["account-two-step-codes", "/admin/account?twostep=off", ".ts .btn-row", setupCodes],
  ["account-two-step-on", "/admin/account?twostep=on", TWO],
  [
    "account-name-error",
    "/admin/account?name=error",
    PASSKEYS,
    async (page) => {
      await nameForm(page);
      await page.fill("#acct-name", "L\u00ea Th\u1ecb Lan Nguy\u1ec5n, nh\u00e0 v\u0103n v\u00e0 nhi\u1ebfp \u1ea3nh gia \u1edf \u0110\u00e0 L\u1ea1t");
      await page.click(".acct-name-edit button[type=submit]");
      await page.waitForFunction(() => document.querySelector(".acct-name-edit .auth-alert")?.textContent);
    },
  ],
  [
    "account-remove-conflict",
    "/admin/account?auth=conflict",
    PASSKEYS,
    async (page) => {
      await removeConfirm(page);
      await send(".confirm")(page);
    },
  ],
  [
    "account-wrong-password",
    "/admin/account?auth=reauth_wrong",
    PASSKEYS,
    async (page) => {
      await addForm(page);
      await send(".acct-panel")(page);
    },
  ],
  ["account-tokens", "/admin/account", TOKENS, toTokens],
  ["account-tokens-empty", "/admin/account?tokens=0", ".sec:has(#acct-tok) .empty", toTokens],
  ["account-tokens-error", "/admin/account?tokens=error", ".sec:has(#acct-tok) [role=alert]", toTokens],
  [
    "account-tokens-invalid",
    "/admin/account",
    TOKENS,
    async (page) => {
      await tokForm(page);
      await page.click(".tok-add button[type=submit]");
      await page.waitForSelector("#tok-name[aria-invalid=true]");
    },
  ],
  ["account-tokens-secret", "/admin/account", TOKENS, tokCreate],
  ["account-tokens-revoke", "/admin/account", TOKENS, tokRevoke],
  ["account-tokens-writer", "/admin/account?role=writer", TOKENS, tokForm],
  [
    "account-tokens-offline",
    "/admin/account",
    TOKENS,
    async (page) => {
      await page.evaluate(() => {
        Object.defineProperty(navigator, "onLine", { get: () => false });
        dispatchEvent(new Event("offline"));
      });
      // The shell redraws the page when the network changes; wait for the redrawn list.
      await page.waitForSelector(".tok-add button:disabled");
      await toTokens(page);
    },
  ],
  // Comments: every tab, each state, and each action's outcome (a toast, the confirm, a row that is already gone).
  ["comments", "/admin/comments", CM],
  ["comments-approved", "/admin/comments?status=approved", CM],
  ["comments-spam", "/admin/comments?status=spam", CM],
  ["comments-trash", "/admin/comments?status=trashed", CM],
  // A flood: the server stops counting at its cap, so pending and spam show 999+.
  ["comments-many", "/admin/comments?mock=many", CM],
  ["comments-empty", "/admin/comments?mock=empty", ".cmt-box .empty"],
  ["comments-empty-trash", "/admin/comments?status=trashed&mock=empty", ".cmt-box .empty"],
  ["comments-loading", "/admin/comments?mock=loading"],
  ["comments-error", "/admin/comments?comments=error", ".cmt-box [role=alert]"],
  ["comments-forbidden", "/admin/comments?comments=forbidden", ".cmt-box .empty"],
  ["comments-writer", "/admin/comments?role=writer", CM],
  [
    "comments-more",
    "/admin/comments",
    CM,
    async (page) => {
      await page.locator(".more .btn").scrollIntoViewIfNeeded();
    },
  ],
  [
    "comments-open",
    "/admin/comments",
    CM,
    async (page) => {
      await page.locator(".cmt-toggle:not([hidden])").first().click();
      await page.locator(".cmt-body.open").scrollIntoViewIfNeeded();
    },
  ],
  [
    "comments-approved-done",
    "/admin/comments",
    CM,
    async (page) => {
      await page.locator(".cmt [data-act=approved]").first().click();
      await page.waitForSelector(".toast");
      await settle(page, ".toast");
    },
  ],
  [
    "comments-gone",
    "/admin/comments?comments=gone",
    CM,
    async (page) => {
      await page.locator(".cmt [data-act=spam]").first().click();
      await page.waitForSelector(".toast");
      await settle(page, ".toast");
    },
  ],
  [
    "comments-action-failed",
    "/admin/comments?comments=fail",
    CM,
    async (page) => {
      await page.locator(".cmt [data-act=trashed]").first().click();
      await page.waitForSelector(".toast");
      await settle(page, ".toast");
    },
  ],
  [
    "comments-delete-confirm",
    "/admin/comments?status=spam",
    CM,
    async (page) => {
      await page.locator(".cmt [data-act=delete]").first().click();
      await page.waitForSelector(".confirm");
      await settle(page, ".pop");
    },
  ],
  [
    "comments-offline",
    "/admin/comments",
    CM,
    async (page) => {
      await page.evaluate(() => {
        Object.defineProperty(navigator, "onLine", { get: () => false });
        dispatchEvent(new Event("offline"));
      });
      // The shell redraws the page when the network changes; wait for the redrawn list.
      await page.waitForSelector(".cmt [data-act]:disabled");
    },
  ],
  [
    "signout-confirm",
    "/admin/account",
    PASSKEYS,
    async (page) => {
      await seedDrafts(page);
      await page.click("button.me");
      await page.waitForSelector(".pop");
      await page.click(".pop [data-act=signout]");
      await page.waitForSelector(".confirm");
      await settle(page, ".pop");
    },
  ],
  [
    "paste-docs",
    "/admin/posts/new",
    EDITOR,
    async (page) => {
      await paste(page, DOCS_HTML);
      await page.waitForFunction(() => document.querySelector(".cm-content")?.textContent?.includes("Ch\u1ee3 s\u1edbm"));
    },
  ],
  [
    "upload",
    "/admin/posts/3?upload=slow",
    EDITOR,
    async (page) => {
      await paste(page, "picture");
      await page.waitForFunction(() => document.querySelector(".up .bar i")?.style.transform.includes("0.1"));
    },
  ],
  [
    "upload-failed",
    "/admin/posts/3?upload=fail",
    EDITOR,
    async (page) => {
      await paste(page, "picture");
      await page.waitForSelector(".up.fail");
    },
  ],
  [
    "upload-offline",
    "/admin/posts/3",
    EDITOR,
    async (page) => {
      await page.evaluate(() => Object.defineProperty(navigator, "onLine", { get: () => false }));
      await paste(page, "picture");
      await page.waitForSelector(".toast");
      await settle(page, ".toast");
    },
  ],
  // The picture popover from the toolbar, with its album hint.
  [
    "picture-picker",
    "/admin/posts/new",
    EDITOR,
    async (page) => {
      await page.click('[data-tool="picture"]');
      await page.waitForSelector(".libpop .hint");
      await settle(page, ".pop");
    },
  ],
  // Four pictures picked at once: one block of lines, a grid on the page.
  [
    "picture-album",
    "/admin/posts/new",
    EDITOR,
    async (page) => {
      await paste(page, "album");
      await page.waitForFunction(() => document.querySelectorAll(".cm-album img").length === 4, null, { timeout: 15000 });
      await pictures(page);
    },
  ],
  // The same after a line of text: the caret stays on the text, so the album shows as one block.
  [
    "picture-album-text",
    "/admin/posts/new",
    EDITOR,
    async (page) => {
      await page.click(EDITOR);
      await page.keyboard.type("M\u1ed9t bu\u1ed5i s\u00e1ng tr\u00ean \u0111\u1ed3i th\u00f4ng.");
      await paste(page, "album");
      await page.waitForFunction(() => document.querySelectorAll(".cm-album img").length === 4, null, { timeout: 15000 });
      await pictures(page);
    },
  ],
  [
    "picture-alt",
    "/admin/posts/3",
    EDITOR,
    async (page) => {
      await paste(page, "picture");
      await page.waitForSelector(".altpop");
      await pictures(page);
      await settle(page, ".pop");
    },
  ],
];

const only = process.env.ONLY?.split(",");
const widths = process.env.WIDTHS?.split(",").map(Number);

const browser = await chromium.launch({ channel: "chrome", headless: true });
const shots = [];
try {
  for (const [w, hgt] of widths ? widths.map((w) => SIZES.find(([s]) => s === w) ?? [w, 812]) : SIZES) {
    for (const theme of ["light", "dark"]) {
      for (const lang of process.env.LANGS?.split(",") ?? ["vi", "en"]) {
        // English once per width and theme, on the busiest screens, to catch longer text.
        const english = ["plugin-packages-auto", "themes-auto", "plugin-packages", "plugin-packages-empty", "plugin-packages-warning", "plugin-packages-uploaded", "plugin-packages-upload-error", "plugin-packages-list-error", "plugin-packages-remove", "themes-remove", "onboarding-new", "onboarding-partial", "onboarding-skipped", "settings-help-general", "settings-help-language", "settings-help-anonymity", "settings-help-cloudflare", "users-help", "webhooks-help", "redirects-help", "import", "import-preview-open", "import-preview-twins", "import-daily-limit", "import-done-open", "appearance-help", "plugins-help", "comments", "comments-open", "comments-many", "comments-trash", "comments-delete-confirm", "comments-empty", "syslog", "syslog-detail", "syslog-filtered", "syslog-writer", "posts", "posts-strip", "posts-tag", "posts-tags-many", "pages", "media", "media-details", "media-in-use", "media-upload-progress", "media-upload-drop", "media-upload-exists", "media-upload-error", "media-daily-quota", "media-sizes-progress", "media-sizes-fallback", "media-sizes-partial", "no-permission", "settings", "settings-saved", "settings-comments-off", "settings-field-error", "settings-offline", "settings-upload-limit", "settings-plan-free", "settings-plan-paid", "settings-plan-unknown", "settings-plan-override", "settings-plan-anon-paid", "users", "users-offline", "users-confirm-delete", "users-last-owner", "users-invites", "users-invite-created", "webhooks", "webhooks-empty", "webhooks-error", "webhooks-writer", "webhooks-offline", "webhooks-form", "webhooks-created", "webhooks-field-errors", "webhooks-key-invalid", "webhooks-limit", "webhooks-confirm-delete", "webhooks-gone", "editor", "slash", "keys-sheet", "heading-menu", "jump", "find", "table", "lists", "focus", "signin-wrong", "setup-short", "reset-taken", "account", "account-wrong-password", "signout-confirm", "trashed", "confirm-trash", "unpublished-changes", "publish-confirm-later", "sync-slow", "account-tokens", "account-tokens-secret", "account-tokens-writer", "themes", "themes-list-error", "appearance", "appearance-error", "appearance-bare", "appearance-saved", "appearance-field-error", "appearance-offline", "appearance-unavailable", "plugins", "plugins-options", "plugins-options-empty", "plugins-error", "plugins-empty", "plugin-tab", "plugin-custom-html", "plugin-custom-css", "webhooks-long-error", "webhooks-port", "webhooks-port-confirm", "webhooks-port-done", "settings-multilang-off", "demo-editor-refused", "demo-settings-refused", "signin-demo", "redirects-delete-confirm", "users-invite-revoke-confirm", "tags-sections", "tags-sections-full", "tags-sections-empty", "tags-sections-writer", "settings-tags", "tags-delete-confirm", "tags-merge", "tags-rename-taken", "webhooks-rotate-confirm", "account-remove-confirm", "account-tokens-revoke", "media-delete-confirm", "confirm-unpublish", "settings-multilang-off-refused", "settings-multilang-off-refused-never"];
        const states = STATES.filter(([s, , , , fits]) => (lang === "vi" || english.includes(s) || !!process.env.LANGS) && (!fits || fits(w)) && (!only || only.includes(s)));
        const ctx = await browser.newContext({ viewport: { width: w, height: hgt }, deviceScaleFactor: Number(process.env.DSF) || 1, hasTouch: w < 768, isMobile: w < 768, colorScheme: theme });
        await ctx.addCookies([{ name: "pb_lang", value: lang, url: base }]);
        await ctx.addInitScript((t) => localStorage.setItem("pb.theme", t), theme);
        if (process.env.CLS)
          await ctx.addInitScript(() => {
            window.__cls = 0;
            window.__clsWho = [];
            const who = (n) => (n ? `${n.nodeName.toLowerCase()}${n.className && typeof n.className === "string" ? "." + n.className.trim().split(/\s+/).join(".") : ""}` : "?");
            new PerformanceObserver((l) =>
              l.getEntries().forEach((e) => {
                if (e.hadRecentInput) return;
                window.__cls += e.value;
                window.__clsWho.push(`${e.value.toFixed(4)} ${e.sources.map((x) => who(x.node)).join(" | ")}`);
              }),
            ).observe({ type: "layout-shift", buffered: true });
          });
        const page = await ctx.newPage();
        const errors = [];
        page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
        page.on("pageerror", (e) => errors.push(String(e)));
        for (const [state, path, ready, act] of states) {
          await page.goto(base + path, { waitUntil: "networkidle" });
          // The toast and popover part (and with it the inline question) arrives a moment after the first paint; a person is slower than that.
          await page.waitForSelector("#live", { state: "attached" }).catch(() => {});
          if (!state.endsWith("loading")) await page.waitForSelector(ready ?? "main h1, main [role=alert]", { timeout: 5000 });
          // Popovers and bubbles fade in: actions wait until their animations are over.
          if (act) await act(page);
          if (process.env.CLS) {
            await page.waitForTimeout(1500);
            console.log(`cls ${state} ${w} ${theme} ${lang}: ${(await page.evaluate(() => window.__cls)).toFixed(4)}${(await page.evaluate(() => window.__clsWho)).map((x) => `\n    ${x}`).join("")}`);
          }
          const name = `${state}-${w}-${theme}-${lang}.png`;
          await page.screenshot({ path: join(out, name) });
          let counts = null;
          if (audit) {
            await page.evaluate(audit);
            counts = await page.evaluate(() => globalThis.doGiaoDien().tong);
          }
          shots.push({ name, state, w, theme, lang, counts, errors: errors.splice(0) });
        }
        await ctx.close();
      }
    }
  }
} finally {
  await browser.close();
}

writeFileSync(join(out, "audit.json"), JSON.stringify(shots, null, 2));
const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
const groups = [...new Set(shots.map((s) => s.state))];
const sheet = `<!doctype html><meta charset="utf-8"><title>Admin screenshots</title>
<style>body{font:14px system-ui;margin:24px;background:#f3f2ef}h2{margin:32px 0 8px}
.r{display:flex;gap:16px;flex-wrap:wrap;align-items:flex-start}figure{margin:0}
img{display:block;max-height:420px;border:1px solid #ccc;background:#fff}figcaption{font-size:12px;margin-top:4px}
.bad{color:#a33}</style>
<h1>Admin screenshots</h1><p>${shots.length} shots. Layout audit counts and console errors under each.</p>
${groups
  .map(
    (g) => `<h2>${esc(g)}</h2><div class="r">${shots
      .filter((s) => s.state === g)
      .map((s) => {
        const issues = s.counts ? Object.entries(s.counts).filter(([, n]) => n > 0) : [];
        const note = [...issues.map(([k, n]) => `${k} ${n}`), ...s.errors.map((e) => `console: ${e}`)];
        return `<figure><a href="${esc(s.name)}"><img src="${esc(s.name)}" loading="lazy" alt=""></a><figcaption>${s.w} ${s.theme} ${s.lang}${
          note.length ? ` <span class="bad">${esc(note.join("; "))}</span>` : ""
        }</figcaption></figure>`;
      })
      .join("")}</div>`,
  )
  .join("")}`;
writeFileSync(join(out, "index.html"), sheet);
const flagged = shots.filter((s) => s.errors.length || (s.counts && Object.values(s.counts).some((n) => n > 0)));
console.log(`admin-shots: ${shots.length} shots in ${out}; ${flagged.length} with audit findings or console errors`);
for (const s of flagged) console.log(`  ${s.name}: ${JSON.stringify(s.counts)} ${s.errors.join(" | ")}`);
