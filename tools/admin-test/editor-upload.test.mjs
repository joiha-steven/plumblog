// The editor's picture upload card (web/admin/src/editor/index.ts) through the real editor in
// happy-dom with a fake Api and a Map behind IndexedDB: what the card says when the daily
// database quota is used up. Also: keys that belong to an input method.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/posts/new?draft=abcdefghijkl" });
for (const k of ["document", "location", "history", "Node", "HTMLElement", "addEventListener", "removeEventListener", "ResizeObserver", "getComputedStyle", "MutationObserver", "getSelection", "requestAnimationFrame", "cancelAnimationFrame", "DOMRect"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
Object.defineProperty(globalThis, "navigator", { value: { onLine: true }, configurable: true, writable: true });
console.error = () => undefined; // failures are logged on purpose; the tests check what the person sees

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
const out = await build({
  stdin: {
    contents: `export { mountEditor } from ${JSON.stringify(new URL("web/admin/src/editor/index.ts", root).pathname)};
      export { initI18n } from ${JSON.stringify(new URL("web/admin/src/i18n.ts", root).pathname)};`,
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
m.initI18n({ lang: "en", langs: ["en"], site: "", nonce: "" }, { messages: en, fallback: en });

// A Map behind the slice of IndexedDB drafts.ts uses (as in publish.test.mjs).
{
  const rows = new Map();
  const request = (fn) => {
    const r = {};
    queueMicrotask(() => {
      r.result = fn();
      r.onsuccess?.();
    });
    return r;
  };
  const store = {
    get: (k) => request(() => rows.get(k)),
    put: (v, k) => request(() => (rows.set(k, structuredClone(v)), k)),
    delete: (k) => request(() => void rows.delete(k)),
    getAllKeys: () => request(() => [...rows.keys()]),
  };
  const db = {
    objectStoreNames: { contains: () => true },
    close() {},
    transaction() {
      const tx = { objectStore: () => store };
      setTimeout(() => tx.oncomplete?.(), 0);
      return tx;
    },
  };
  globalThis.indexedDB = { open: () => request(() => db) };
}

test("a picture refused on D1's daily limit says when it resets on its card, not that it failed", async () => {
  const resets = Date.UTC(2026, 11, 2);
  const api = {
    async call() {
      return { ok: true, value: { series: [], next_cursor: null } };
    },
    async upload() {
      return { ok: false, error: { code: "store.daily_limit", status: 503, resets_at: resets } };
    },
  };
  const box = document.createElement("div");
  document.body.replaceChildren(box);
  await m.mountEditor({ root: box, api, post: undefined, user: 1, lang: "en", nonce: "", upload: true, offline: () => false });
  // A picture pasted with no text beside it goes to the upload (index.ts `onPaste`).
  const paste = new win.Event("paste", { bubbles: true, cancelable: true });
  Object.defineProperty(paste, "clipboardData", { value: { files: [new File(["x"], "heron.png", { type: "image/png" })], getData: () => "" } });
  const content = box.querySelector(".cm-content");
  assert.ok(content, "the editor drew its text area");
  content.dispatchEvent(paste);
  for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 5));
  const time = new Date(resets).toLocaleTimeString("en", { hour: "numeric", minute: "2-digit" });
  assert.equal(box.querySelector(".cm-upload .up.fail > span").textContent, en["admin.state.daily_limit"].replace("{time}", time));
});

test("an Enter or arrow that belongs to an input method stays in the title and the headings filter", async () => {
  const api = { call: async () => ({ ok: true, value: { series: [], next_cursor: null } }) };
  const box = document.createElement("div");
  document.body.replaceChildren(box);
  await m.mountEditor({ root: box, api, post: undefined, user: 1, lang: "en", nonce: "", upload: true, offline: () => false });
  const press = (el, init) => {
    const e = new win.KeyboardEvent("keydown", { cancelable: true, bubbles: true, ...init });
    el.dispatchEvent(e);
    return e.defaultPrevented;
  };
  const title = box.querySelector(".title-in");
  for (const ime of [{ isComposing: true }, { keyCode: 229 }]) assert.equal(press(title, { key: "Enter", ...ime }), false, `title ${JSON.stringify(ime)}`);
  assert.equal(press(title, { key: "Enter" }), true, "a plain Enter still goes to the body");
  // The headings list by its shortcut (editor/keys.ts: Mod-Shift-o).
  press(box.querySelector(".cm-content"), { key: "O", code: "KeyO", keyCode: 79, ctrlKey: true, shiftKey: true });
  const filter = document.querySelector(`input[aria-label="${en["admin.editor.jump.filter"]}"]`);
  for (const ime of [{ isComposing: true }, { keyCode: 229 }]) {
    for (const key of ["Enter", "ArrowDown", "Escape"]) assert.equal(press(filter, { key, ...ime }), false, `headings ${key} ${JSON.stringify(ime)}`);
  }
  assert.ok(filter.isConnected, "the list of headings stayed open");
});

test("a mode key keeps the keyboard focus when the mode changes, and is named by its label even when that is hidden from sight", async () => {
  const api = { call: async () => ({ ok: true, value: { series: [], next_cursor: null } }) };
  const box = document.createElement("div");
  document.body.replaceChildren(box);
  await m.mountEditor({ root: box, api, post: undefined, user: 1, lang: "en", nonce: "", upload: true, offline: () => false });
  // The mode keys only: the preview's own device and color keys are other `.seg` groups with plain labels.
  const modeGroup = `.seg[aria-label="${en["admin.editor.modes"]}"]`;
  const keys = () => [...box.querySelectorAll(`${modeGroup} button`)];
  // Narrow phones hide the label from sight only (.seg .lbl, clipped): it stays the key's name.
  for (const k of keys()) assert.ok(k.querySelector(".lbl").textContent, "the key has a name");
  const preview = keys().at(-1);
  preview.focus();
  preview.click();
  const pressed = box.querySelector(`${modeGroup} [aria-pressed="true"]`);
  assert.equal(pressed.querySelector(".lbl").textContent, en["admin.editor.mode.preview"]);
  assert.equal(document.activeElement, pressed, "focus stays on the pressed key, not on the page");
});
