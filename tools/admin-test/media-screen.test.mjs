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
      export { mountBackfill } from ${JSON.stringify(src("media/backfill.ts"))};
      export { initI18n } from ${JSON.stringify(src("i18n.ts"))};`,
    resolveDir: new URL("tools/", root).pathname,
    loader: "ts",
  },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  nodePaths: [new URL("tools/node_modules", root).pathname],
});
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => setTimeout(r, 0));
};
const resets = Date.UTC(2026, 11, 2);
const time = new Date(resets).toLocaleTimeString("en", { hour: "numeric", minute: "2-digit" });
const limit = (error = { resets_at: resets }) => ({ ok: false, error: { code: "store.daily_limit", status: 503, ...error } });
const limitLine = en["admin.state.daily_limit"].replace("{time}", time);
const init = () => m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en });
const me = { id: 1, role: "owner" };
const pic = (id) => ({ id, src: `/media/${id}/p${id}.png`, mime: "image/png", bytes: 1, width: 1000, height: 700, alt: "", uploaded_by: 1, created_at: id, variants: [] });

test("where it is used: D1's daily limit says when it resets, not that it could not load", async () => {
  init();
  document.body.replaceChildren();
  const box = document.createElement("div");
  document.body.append(box);
  const api = { media: async () => ({ ok: true, value: { media: [pic(1)], next_cursor: null } }), mediaItem: async () => limit() };
  m.mountMedia(box, me, api);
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
