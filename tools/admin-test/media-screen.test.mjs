// The media screen's failure texts (web/admin/src/media/) in happy-dom against a fake Api: D1's
// daily limit says when it resets for "where it is used", an upload row and the backfill run.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/media" });
for (const k of ["document", "Node", "HTMLElement", "addEventListener", "removeEventListener", "history", "location"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
Object.defineProperty(globalThis, "navigator", { value: { onLine: true }, configurable: true, writable: true });
Object.defineProperty(globalThis, "matchMedia", { value: () => ({ matches: false }), configurable: true, writable: true });
Object.defineProperty(globalThis, "MutationObserver", { value: win.MutationObserver, configurable: true, writable: true }); // the viewer watches the page
Object.defineProperty(globalThis, "ResizeObserver", { value: class { observe() {} disconnect() {} unobserve() {} }, configurable: true, writable: true });
Object.defineProperty(globalThis, "requestAnimationFrame", { value: (f) => setTimeout(f, 0), configurable: true, writable: true });
document.documentElement.lang = "en";
console.error = () => undefined; // failures are logged on purpose; the tests check what the person sees
console.warn = () => undefined;

const en = {};
{
  let section = "";
  for (const line of readFileSync(new URL("../../locales/en.toml", import.meta.url), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) en[`${section}.${kv[1]}`] = kv[2].replace(/\\"/g, '"');
  }
}

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { mountMedia } from ${JSON.stringify(src("media/index.ts"))};
      export { mountUpload } from ${JSON.stringify(src("media/upload.ts"))};
      export { nextResetAt, resetTimes } from ${JSON.stringify(src("media/logic.ts"))};
      export { mountTray } from ${JSON.stringify(src("tray.ts"))};
      export { mountBackfill } from ${JSON.stringify(src("media/backfill.ts"))};
      export { initI18n } from ${JSON.stringify(src("i18n.ts"))};
      export { loadExtra } from ${JSON.stringify(src("ui.ts"))};`,
    resolveDir: new URL("tools/", root).pathname,
    loader: "ts",
  },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  // The build sets these for the scrub worker; a stand-in makes upload.ts reach for it, so a test can see who is scrubbed.
  define: { SCRUB_WORKER_URL: '"test://scrub-worker"', SCRUB_WASM_URL: '"test://scrub.wasm"' },
  nodePaths: [new URL("tools/node_modules", root).pathname],
});
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

await m.loadExtra(); // the part that places an inline question, as after the first paint

const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => setTimeout(r, 0));
};
const resets = Date.UTC(2026, 11, 2);
const time = new Date(resets).toLocaleTimeString("en", { hour: "numeric", minute: "2-digit" });
const limit = (error = { resets_at: resets }) => ({ ok: false, error: { code: "store.daily_limit", status: 503, ...error } });
const limitLine = en["admin.state.daily_limit"].replace("{time}", time);
const init = () => m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en });
const me = { id: 1, role: "owner" };
const pic = (id) => ({ id, src: `/media/${id}/p${id}.png`, mime: "image/png", bytes: 1, kind: "picture", width: 1000, height: 700, alt: "", uploaded_by: 1, created_at: id, variants: [] });

test("where it is used: D1's daily limit says when it resets, not that it could not load", async () => {
  init();
  document.body.replaceChildren();
  const box = document.createElement("div");
  document.body.append(box);
  const api = { media: async () => ({ ok: true, value: { media: [pic(1)], next_cursor: null } }), mediaItem: async () => limit() };
  m.mountMedia(box, me, api, document.createElement("header"));
  await settle();
  box.querySelector(".tile").click();
  await settle();
  const used = [...box.querySelectorAll(".insp-card dd")].find((d) => d.querySelector("button"));
  assert.ok(used, "the usage line is drawn, with its Try again");
  assert.equal(used.firstChild.textContent, limitLine);
});

/** A tray whose rows record what they were told; `fail` keeps the text and whether Retry was offered. */
function fakeTray() {
  const rows = [];
  const tray = {
    el: document.createElement("div"),
    add() {
      const row = {
        el: document.body.appendChild(document.createElement("div")),
        notes: [],
        run: () => document.createElement("button"),
        progress() {},
        done() {},
        remove() {},
        fail(text, retry) {
          row.failed = { text, retry };
        },
        note(kind, body) {
          row.notes.push(body);
          return document.createElement("button");
        },
      };
      rows.push(row);
      return row;
    },
  };
  return { tray, rows };
}

async function upload(error) {
  init();
  document.body.replaceChildren();
  const { tray, rows } = fakeTray();
  const box = document.createElement("div");
  const main = document.createElement("div");
  document.body.append(box, main);
  const up = m.mountUpload({ api: { upload: async () => error }, box, main, tray, added() {}, existing() {}, show() {} });
  const input = up.button.querySelector("input[type=file]");
  Object.defineProperty(input, "files", { value: [new File(["x"], "heron.png", { type: "image/png" })], configurable: true });
  input.dispatchEvent(new win.Event("change"));
  await settle();
  return rows[0].failed;
}

test("upload: D1's daily limit says when it resets and offers no Retry", async () => {
  const f = await upload(limit());
  assert.equal(f.text, limitLine);
  assert.equal(f.retry, undefined, "another try is refused until the limit resets");
});

test("upload: D1's daily limit without a reset time says it failed and still offers Retry", async () => {
  const f = await upload(limit({}));
  assert.equal(f.text, en["admin.media.up_failed"].replace("{name}", "heron.png"));
  assert.equal(typeof f.retry, "function");
});

test("backfill: D1's daily limit on a size ends the run, and the result line says when to run it again", async () => {
  init();
  document.body.replaceChildren();
  const { tray, rows } = fakeTray();
  const box = document.createElement("div");
  document.body.append(box);
  const originals = [];
  const api = {
    media: async () => ({ ok: true, value: { media: [pic(1), pic(2)], next_cursor: null } }),
    original: async (id) => (originals.push(id), { ok: true, value: new Blob(["x"]) }),
    encoder: async () => async () => ({ variants: [{ mime: "image/webp", width: 480, blob: new Blob(["v"]) }], skipped: [] }),
    addVariant: async () => limit(),
  };
  const start = m.mountBackfill({ api, me, box, place: (p) => box.append(p), tray });
  start();
  await settle();
  box.querySelector(".bf .btn").click();
  await settle();
  assert.deepEqual(originals, [1], "the second picture is not started");
  const line = rows[0].notes[0].querySelector(".bf-line").textContent;
  // The run has no reset time from the API (a size's answer), so it says the next 00:00 UTC, as the daily upload cap does.
  assert.equal(line, en["admin.media.bf_halt_db"].replace("{time}", m.resetTimes(m.nextResetAt(Date.now()), "en").time));
});

// The drop hint below the grid (issue #282 review): one order, "Load more", the sizes panel, the
// drop hint, in every path; in an empty view with no panel it sits under the empty state.
const okPage = (media) => ({ ok: true, value: { media, next_cursor: null } });
/** Media mounted for the owner at `search`; `list` answers the screen's pages, `scan` the sizes count's walk (limit 100). */
async function mountAt(search, { list, scan, ...more }) {
  init();
  document.body.replaceChildren();
  history.replaceState(null, "", `/admin/media${search}`);
  const box = document.createElement("div");
  document.body.append(box);
  m.mountMedia(box, me, { media: async (q) => (q.limit === 100 ? scan(q) : list(q)), ...more }, document.createElement("header"));
  for (let i = 0; i < 4; i++) await settle();
  return box;
}
/** Class names of what follows the body inside the grid column, hidden ones marked. */
const below = (box) => {
  const body = box.querySelector(".media-body");
  const out = [];
  for (let n = body.nextElementSibling; n; n = n.nextElementSibling) out.push(`${n.className}${n.hidden ? " [hidden]" : ""}`);
  return out;
};

test("an empty filtered view, then a failed load of All: the drop hint is back below, not lost", async () => {
  const box = await mountAt("?show=unused", { list: async (q) => (q.unused ? okPage([]) : { ok: false, error: { code: "network", status: 0 } }), scan: async () => okPage([]) });
  const hint = box.querySelector(".drop-hint");
  assert.equal(hint?.parentElement, box.querySelector(".media-body"), "under the empty state first");
  [...box.querySelectorAll(".seg button")].find((b) => b.textContent === "All").click();
  for (let i = 0; i < 4; i++) await settle();
  assert.ok(box.querySelector(".media-body [role=alert]"), "the failure is shown");
  assert.equal(hint.isConnected, true, "the drop hint is still on the screen");
  assert.deepEqual(below(box), ["more", "bf [hidden]", "drop-hint hint"]);
});

test("with the sizes panel showing, the drop hint stays below it: grid, and an empty filtered view", async () => {
  const lacking = [pic(1), pic(2)];
  let box = await mountAt("", { list: async () => okPage(lacking), scan: async () => okPage(lacking) });
  assert.deepEqual(below(box), ["more", "bf", "drop-hint hint"], "grid");
  box = await mountAt("?show=unused", { list: async (q) => okPage(q.unused ? [] : lacking), scan: async () => okPage(lacking) });
  assert.ok(box.querySelector(".media-body .empty"), "the filtered view is empty");
  assert.deepEqual(below(box), ["more", "bf", "drop-hint hint"], "empty view with the panel");
});

test("deleting the last picture puts focus on the current filter, not on the page", async () => {
  let gone = false;
  const box = await mountAt("", {
    list: async () => okPage(gone ? [] : [pic(1)]),
    scan: async () => okPage([]),
    mediaItem: async () => ({ ok: true, value: { ...pic(1), usage: [] } }),
    deleteMedia: async () => ((gone = true), { ok: true, value: undefined }),
  });
  box.querySelector(".tile").click();
  await settle();
  box.querySelector(".insp-card button.danger").click();
  document.querySelector(".confirm button.danger").click();
  for (let i = 0; i < 4; i++) await settle();
  assert.equal(box.querySelectorAll(".tile").length, 0);
  assert.equal(document.activeElement?.getAttribute("aria-pressed"), "true", `focus on ${document.activeElement?.outerHTML.slice(0, 80)}`);
  assert.equal(document.activeElement?.textContent, "All");
});

test("the logo's card says so, and a refused delete gives every reason at once", async () => {
  const box = await mountAt("", {
    list: async () => okPage([pic(1)]),
    scan: async () => okPage([]),
    mediaItem: async () => ({ ok: true, value: { ...pic(1), usage: [], settings: ["site_logo"] } }),
    deleteMedia: async () => ({ ok: false, error: { code: "store.conflict", status: 409, posts: [7], settings: ["site_logo"] } }),
  });
  box.querySelector(".tile").click();
  await settle();
  assert.match(box.querySelector(".usage").textContent, /^Site logo$/);
  box.querySelector(".insp-card button.danger").click();
  document.querySelector(".confirm button.danger").click();
  for (let i = 0; i < 4; i++) await settle();
  const note = box.querySelector(".del-note").textContent;
  assert.match(note, /Take it out of them first\./);
  assert.match(note, /logo, icon or sharing image\. Change it in Settings/);
  assert.equal(box.querySelectorAll(".tile").length, 1, "still there");
});

test("the first load takes the page the shell already asked for: one request, not two", async () => {
  init();
  document.body.replaceChildren();
  history.replaceState(null, "", "/admin/media");
  const box = document.createElement("div");
  document.body.append(box);
  const asked = [];
  const api = { media: async (q) => (asked.push(q), okPage(q.limit === 100 ? [] : [pic(9)])) };
  const early = api.media({ limit: 24 });
  asked.length = 0;
  m.mountMedia(box, { id: 1, role: "viewer" }, api, document.createElement("header"), early);
  for (let i = 0; i < 4; i++) await settle();
  assert.equal(box.querySelectorAll(".tile").length, 1, "the early page is drawn");
  assert.deepEqual(asked, [], "no second request for the first page");
  [...box.querySelectorAll(".seg button")].find((b) => b.textContent === "All").click();
  for (let i = 0; i < 4; i++) await settle();
  assert.equal(asked.length, 1, "a later load asks as before");
});

test("a click on a tile opens the details once their module has loaded; quick clicks on the eye open one viewer", async () => {
  init();
  document.body.replaceChildren();
  history.replaceState(null, "", "/admin/media");
  const box = document.createElement("div");
  document.body.append(box);
  const api = { media: async (q) => okPage(q.limit === 100 ? [] : [pic(1)]), mediaItem: async () => ({ ok: true, value: { ...pic(1), usage: [] } }) };
  m.mountMedia(box, me, api, document.createElement("header"));
  // Click the moment the tile exists, before the details module has been asked for.
  for (let i = 0; i < 50 && !box.querySelector(".tile"); i++) await Promise.resolve();
  const peek = box.querySelector(".peek");
  box.querySelector(".tile").click();
  assert.ok(box.querySelector(".inspector [role=status]"), "says it is loading until the card arrives");
  await settle();
  assert.ok(box.querySelector(".inspector .insp-card"), "the card is there");
  // Two clicks on the eye while the module is still on the way (here: the first one is answered by a fresh mount below).
  peek.click();
  await settle();
  assert.equal(document.querySelectorAll(".lb").length, 1, "the viewer opens");
  document.querySelector(".lb").remove();

  document.body.replaceChildren();
  const box2 = document.createElement("div");
  document.body.append(box2);
  m.mountMedia(box2, me, api, document.createElement("header"));
  for (let i = 0; i < 50 && !box2.querySelector(".peek"); i++) await Promise.resolve();
  box2.querySelector(".peek").click();
  box2.querySelector(".peek").click();
  await settle();
  assert.equal(document.querySelectorAll(".lb").length, 1, "two quick clicks, one viewer");
  document.querySelector(".lb").remove();
});

/** Media mounted for the owner with `api`, the shell's first page `early` and paint timing that never reports this screen. */
function mountFresh(api, early) {
  init();
  document.body.replaceChildren();
  history.replaceState(null, "", "/admin/media");
  const box = document.createElement("div");
  document.body.append(box);
  const head = document.createElement("header");
  m.mountMedia(box, me, api, head, early);
  return { box, head };
}
const lcpNever = class {
  static supportedEntryTypes = ["largest-contentful-paint"];
  observe() {}
  disconnect() {}
};

test("a filter clicked before the first page arrives shows its own page, not All under its button", async () => {
  let answer;
  const early = new Promise((r) => (answer = r));
  const { box } = mountFresh({ media: async (q) => okPage(q.limit === 100 ? [] : q.unused ? [] : [pic(9)]) }, early);
  [...box.querySelectorAll(".seg button")].find((b) => b.textContent === "Unused").click();
  answer(okPage([pic(9)]));
  for (let i = 0; i < 4; i++) await settle();
  assert.equal([...box.querySelectorAll(".seg button")].find((b) => b.getAttribute("aria-pressed") === "true")?.textContent, "Unused");
  assert.equal(box.querySelectorAll(".tile").length, 0, "All's picture is not drawn under Unused");
  assert.ok(box.querySelector(".media-body .empty"), "Unused's own (empty) page is shown");
});

test("opened from inside the admin: Upload is in the header with the screen, before the first page", async () => {
  const real = globalThis.PerformanceObserver;
  globalThis.PerformanceObserver = lcpNever;
  navigator.userActivation = { hasBeenActive: true };
  try {
    const { head } = mountFresh({ media: () => new Promise(() => {}) });
    for (let i = 0; i < 4; i++) await settle();
    assert.ok(head.querySelector(".up-add"), "Upload is there while the library is still loading");
  } finally {
    globalThis.PerformanceObserver = real;
    delete navigator.userActivation;
  }
});

test("a file dropped before the upload part has loaded is uploaded once it has, not swallowed", async () => {
  const real = globalThis.PerformanceObserver;
  globalThis.PerformanceObserver = lcpNever; // a first load whose paint is not reported yet: the upload part waits
  try {
    const sent = [];
    const { box, head } = mountFresh({ media: async () => okPage([]), upload: async (f) => (sent.push(f.name), new Promise(() => {})) });
    for (let i = 0; i < 4; i++) await settle();
    assert.equal(head.querySelector(".up-add"), null, "the upload part is still waiting for the paint");
    const drop = new win.Event("drop", { bubbles: true, cancelable: true });
    Object.defineProperty(drop, "dataTransfer", { value: { types: ["Files"], files: [new File(["x"], "heron.png", { type: "image/png" })] } });
    box.querySelector(".media-main").dispatchEvent(drop);
    assert.equal(drop.defaultPrevented, true, "the browser does not open the file");
    for (let i = 0; i < 8; i++) await settle();
    assert.deepEqual(sent, ["heron.png"]);
  } finally {
    globalThis.PerformanceObserver = real;
  }
});

/** Uploads one file and answers how many scrub workers were started and what the API was sent. */
async function uploadAndWatch(file) {
  init();
  document.body.replaceChildren();
  const { tray } = fakeTray();
  const box = document.createElement("div");
  const main = document.createElement("div");
  document.body.append(box, main);
  const started = [];
  const sent = [];
  globalThis.Worker = class {
    constructor(url) {
      started.push(String(url));
      throw new Error("no worker in this test");
    }
  };
  globalThis.createImageBitmap = async () => ({ width: 1, height: 1, close() {} });
  const up = m.mountUpload({ api: { upload: async (body, _p, _s, _sha, scrubbed) => (sent.push({ body, scrubbed }), { ok: false, error: { code: "network", status: 0 } }) }, box, main, tray, added() {}, existing() {}, show() {} });
  const input = up.button.querySelector("input[type=file]");
  Object.defineProperty(input, "files", { value: [file], configurable: true });
  input.dispatchEvent(new win.Event("change"));
  await settle();
  return { started, sent };
}

test("a PDF or a video never goes to the scrub worker and is sent as it is; a picture does go", async () => {
  for (const f of [new File(["%PDF-1.7"], "guide.pdf", { type: "application/pdf" }), new File(["x"], "clip.mp4", { type: "video/mp4" }), new File(["x"], "data.7z", { type: "" })]) {
    const r = await uploadAndWatch(f);
    assert.deepEqual(r.started, [], `${f.name}: no scrub worker`);
    assert.ok(r.sent.length >= 1 && r.sent.every((s) => s.body === f && s.scrubbed === false), `${f.name}: sent as it is`);
  }
  const pic = await uploadAndWatch(new File(["x"], "heron.png", { type: "image/png" }));
  assert.equal(pic.started.length >= 1, true, "a picture is handed to the scrub worker");
});

// ---- upload in parts: routing, the picture notice, the largest file ----------------------

const MIB = 1024 * 1024;
const sized = (name, type, bytes) => Object.defineProperty(new File(["x"], name, { type }), "size", { value: bytes });

/** A tray whose rows keep what they were shown, the actions of a note and the hint of a run. */
function watchTray() {
  const rows = [];
  const tray = {
    el: document.createElement("div"),
    add() {
      const row = { el: document.body.appendChild(document.createElement("div")), runs: [], notes: [], dismissed: 0 };
      Object.assign(row, {
        run: (name, _cancel, _label, hint) => (row.runs.push({ name, hint }), document.createElement("button")),
        progress() {},
        done() {},
        remove() {},
        fail(text, retry, onDismiss) {
          row.failed = { text, retry };
          row.failedDismiss = onDismiss;
        },
        note(_kind, body, o = {}) {
          row.notes.push({ body, actions: o.actions ?? [], dismissLabel: o.dismissLabel });
          return document.createElement("button");
        },
      });
      rows.push(row);
      return row;
    },
  };
  return { tray, rows };
}

async function partsUpload(file, { max = 500 * MIB } = {}) {
  init();
  document.body.replaceChildren();
  const { tray, rows } = watchTray();
  const box = document.createElement("div");
  const main = document.createElement("div");
  document.body.append(box, main);
  const log = { single: 0, parts: [], calls: [] };
  globalThis.Worker = class {
    constructor() {
      throw new Error("no worker in this test");
    }
  };
  globalThis.createImageBitmap = async () => ({ width: 1, height: 1, close() {} });
  const api = {
    upload: async () => (log.single++, { ok: false, error: { code: "internal", status: 500 } }),
    uploadParts: async (f, o) => (log.parts.push({ f, scrubbed: o.scrubbed }), { ok: false, error: { code: "internal", status: 500 } }),
    call: async (method, path) => (log.calls.push(`${method} ${path}`), { ok: true, value: { used_bytes: 0, limit_bytes: 2 ** 40, left_bytes: 2 ** 40, resets_at: 1, file_max_bytes: max, part_bytes: 10 * MIB } }),
  };
  const up = m.mountUpload({ api, box, main, tray, added() {}, existing() {}, show() {} });
  up.add([file]);
  await settle();
  return { log, rows };
}

test("routing by size: exactly 20 MiB is one request, one byte more goes in parts", async () => {
  const one = await partsUpload(sized("a.pdf", "application/pdf", 20 * MIB));
  assert.equal(one.log.single >= 1, true);
  assert.deepEqual(one.log.parts, []);
  assert.deepEqual(one.log.calls, [], "no limit lookup for a small file");
  const big = await partsUpload(sized("a.pdf", "application/pdf", 20 * MIB + 1));
  assert.equal(big.log.single, 0);
  assert.equal(big.log.parts.length, 1);
  assert.equal(big.log.parts[0].scrubbed, false, "a PDF is sliced from the file, never scrubbed or read");
  assert.equal(big.rows[0].runs.at(-1).hint, undefined, "the picture notice is for pictures only");
});

test("a picture over 20 MiB: told it becomes a file before anything is sent; Cancel sends nothing", async () => {
  const { log, rows } = await partsUpload(sized("painting.jpg", "image/jpeg", 30 * MIB));
  const n = rows[0].notes[0];
  assert.equal(n.body, en["admin.media.up_big"].replace("{name}", "painting.jpg"));
  assert.equal(n.dismissLabel, en["admin.media.cancel"]);
  assert.equal(n.actions.length, 1);
  assert.deepEqual([log.single, log.parts.length], [0, 0], "nothing is sent while it waits for the answer");
});

test("a picture over 20 MiB that cannot be scrubbed here is refused, nothing sent, and the tray row says it is a file", async () => {
  const { log, rows } = await partsUpload(sized("painting.jpg", "image/jpeg", 30 * MIB));
  rows[0].notes[0].actions[0].click();
  await settle();
  assert.equal(rows[0].runs.at(-1).hint, en["admin.media.up_big_row"], "the same words sit in the row while it uploads");
  assert.equal(rows[0].failed.text, en["admin.media.up_scrub"].replace("{name}", "painting.jpg"));
  assert.deepEqual([log.single, log.parts.length], [0, 0]);
});

test("over the largest file: refused before sending, the message names the limit", async () => {
  const { log, rows } = await partsUpload(sized("film.mp4", "video/mp4", 150 * MIB), { max: 100 * MIB });
  assert.equal(rows[0].failed.text, en["admin.media.up_size_max"].replace("{name}", "film.mp4").replace("{max}", "100"));
  assert.equal(rows[0].failed.retry, undefined);
  assert.deepEqual([log.single, log.parts.length], [0, 0]);
  const over = await partsUpload(sized("p.jpg", "image/jpeg", 150 * MIB), { max: 100 * MIB });
  assert.equal(over.rows[0].notes.length, 0, "no question for a picture that would be refused anyway");
});

test("a text file keeps its own 5 MiB cap", async () => {
  const { log, rows } = await partsUpload(sized("a.txt", "text/plain", 6 * MIB));
  assert.ok(rows[0].failed.text.includes("5"));
  assert.deepEqual([log.single, log.parts.length], [0, 0]);
});

test("the picture question counts as waiting, not done, in the tray's summary; Cancel takes the row away", async () => {
  init();
  document.body.replaceChildren();
  const box = document.createElement("div");
  const main = document.createElement("div");
  document.body.append(box, main);
  const tray = m.mountTray(box, { label: "L", summary: (x) => en["admin.media.tray_sum"].replace("{done}", x.done).replace("{total}", x.total) });
  const api = { upload: async () => ({ ok: false, error: { code: "internal", status: 500 } }), uploadParts: async () => ({ ok: false, error: { code: "internal", status: 500 } }), call: async () => ({ ok: true, value: { file_max_bytes: 500 * MIB } }) };
  const up = m.mountUpload({ api, box, main, tray, added() {}, existing() {}, show() {} });
  up.add([sized("painting.jpg", "image/jpeg", 30 * MIB)]);
  await settle();
  const sum = () => box.querySelector(".tray-sum").textContent;
  assert.equal(sum(), en["admin.media.tray_sum"].replace("{done}", "0").replace("{total}", "1"), "waiting for the answer is not done");
  [...box.querySelectorAll(".tray-acts button")].find((b) => b.textContent === en["admin.media.cancel"]).click();
  await settle();
  assert.equal(box.querySelector(".tray").hidden, true, "Cancel removes the row, so nothing is counted");
});

test("a big picture the browser cannot scrub: its own message, no Retry, nothing sent; the type comes from the extension too", async () => {
  // No type from the browser: the extension still says it is a JPEG, so the scrub is asked, not skipped.
  const { log, rows } = await partsUpload(sized("scan.jpg", "", 30 * MIB));
  rows[0].notes[0].actions[0].click();
  await settle();
  assert.equal(rows[0].failed.text, en["admin.media.up_scrub"].replace("{name}", "scan.jpg"));
  assert.equal(rows[0].failed.retry, undefined);
  assert.deepEqual([log.single, log.parts.length], [0, 0]);
});

test("a failed upload in parts keeps its upload for Retry, and Dismiss deletes it", async () => {
  init();
  document.body.replaceChildren();
  const { tray, rows } = watchTray();
  const box = document.createElement("div");
  const main = document.createElement("div");
  document.body.append(box, main);
  const calls = [];
  const sessions = [];
  const api = {
    upload: async () => ({ ok: false, error: { code: "internal", status: 500 } }),
    uploadParts: async (_f, o) => (sessions.push(o.session), (o.session.id = 5), { ok: false, error: { code: "internal", status: 500 } }),
    call: async (method, path) => (calls.push(`${method} ${path}`), { ok: true, value: { file_max_bytes: 500 * MIB } }),
  };
  const up = m.mountUpload({ api, box, main, tray, added() {}, existing() {}, show() {} });
  up.add([sized("film.mp4", "video/mp4", 30 * MIB)]);
  await settle();
  assert.equal(typeof rows[0].failed.retry, "function");
  rows[0].failed.retry();
  await settle();
  assert.equal(sessions.length, 2);
  assert.equal(sessions[0], sessions[1], "Retry hands over the same upload, not a fresh one");
  assert.equal(calls.some((c) => c.startsWith("DELETE")), false, "kept while Retry is offered");
  rows[0].failedDismiss?.();
  await settle();
  assert.deepEqual(calls.filter((c) => c.startsWith("DELETE")), ["DELETE /api/v1/media/uploads/5"]);
});
