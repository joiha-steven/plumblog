// Albums in the editor (web/admin/src/editor/pictures.ts, album.ts): several pictures picked at once go
// in as one block of lines, a picture grid on the page; one picture keeps its own paragraph. The real
// editor in happy-dom with a fake Api and a Map behind IndexedDB (setup as in editor-upload.test.mjs).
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
    // A plural message, `key = { one = "...", other = "..." }`: one key per form, as i18n.ts looks them up.
    const pl = /^(\w+) = \{ (.*) \}$/.exec(line);
    if (pl) for (const [, form, text] of pl[2].matchAll(/(\w+) = "((?:[^"\\]|\\.)*)"/g)) en[`${section}.${pl[1]}.${form}`] = text;
  }
}

const root = new URL("../../", import.meta.url);
const out = await build({
  stdin: {
    contents: `export { mountEditor } from ${JSON.stringify(new URL("web/admin/src/editor/index.ts", root).pathname)};
      export { EditorView } from "@codemirror/view";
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

/** Mounts the editor with `text` in it and the caret at `caret`; uploads fail for names in `fail`. */
async function editor(text, caret, fail = [], { offline = false, upload = true } = {}) {
  const sent = [];
  const api = {
    async call() {
      return { ok: true, value: { series: [], next_cursor: null } };
    },
    async media() {
      return { ok: true, value: { media: [], next_cursor: null } };
    },
    async upload(file, progress) {
      sent.push(file.name);
      progress(1);
      if (fail.includes(file.name)) return { ok: false, error: { code: "server", status: 500 } };
      return { ok: true, value: { url: `/media/${file.name}` } };
    },
  };
  const box = document.createElement("div");
  document.body.replaceChildren(box);
  await m.mountEditor({ root: box, api, post: undefined, user: 1, lang: "en", nonce: "", upload, offline: () => offline });
  const content = box.querySelector(".cm-content");
  const view = m.EditorView.findFromDOM(content);
  // The draft saved by the test before comes back on mount (same address): let it, then replace it.
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 5));
  view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text }, selection: { anchor: caret } });
  return { box, view, sent, content };
}

/** Pastes pictures (no text beside them goes to the upload, pictures.ts `onPaste`) and waits for the uploads. */
async function paste(content, names) {
  const e = new win.Event("paste", { bubbles: true, cancelable: true });
  const files = names.map((n) => new File(["x"], n, { type: "image/png" }));
  Object.defineProperty(e, "clipboardData", { value: { files, getData: () => "" } });
  content.dispatchEvent(e);
  for (let i = 0; i < 40; i++) await new Promise((r) => setTimeout(r, 5));
}

const toastText = () => [...document.querySelectorAll(".toast")].map((x) => x.textContent).join(" | ");

test("one picture keeps its own paragraph, as before", async () => {
  const { view, content } = await editor("Hello.", 6);
  await paste(content, ["a.png"]);
  assert.equal(view.state.doc.toString(), "Hello.\n\n![](/media/a.png)\n");
});

test("three pictures picked at once go in as one album: a line each, no blank line between", async () => {
  const { view, content, sent } = await editor("Hello.", 6);
  await paste(content, ["a.png", "b.png", "c.png"]);
  assert.deepEqual(sent, ["a.png", "b.png", "c.png"]);
  assert.equal(view.state.doc.toString(), "Hello.\n\n![](/media/a.png)\n![](/media/b.png)\n![](/media/c.png)\n");
});

test("with one of three failing, the other two are the album and a message says one failed", async () => {
  const { view, content } = await editor("Hello.", 6, ["b.png"]);
  await paste(content, ["a.png", "b.png", "c.png"]);
  assert.equal(view.state.doc.toString(), "Hello.\n\n![](/media/a.png)\n![](/media/c.png)\n");
  const want = en["admin.editor.upload.album_failed.one"].replace("{count}", "1").replace("{total}", "3").replace("{names}", "b.png");
  assert.equal(toastText(), `${want} ${en["admin.editor.upload.album_kept"]}`);
});

test("when every picture of an album fails, the text is unchanged and a message says so", async () => {
  const { view, content } = await editor("Hello.", 6, ["a.png", "b.png"]);
  await paste(content, ["a.png", "b.png"]);
  assert.equal(view.state.doc.toString(), "Hello.");
  const want = en["admin.editor.upload.album_failed.other"].replace("{count}", "2").replace("{total}", "2").replace("{names}", "a.png, b.png");
  assert.equal(toastText(), `${want} ${en["admin.editor.upload.album_unchanged"]}`);
});

test("an album added mid-paragraph goes after that line, never glued onto the text", async () => {
  const text = "First line of a paragraph.\nSecond line.\n\nNext paragraph.";
  const { view, content } = await editor(text, 5);
  await paste(content, ["a.png", "b.png"]);
  assert.equal(view.state.doc.toString(), "First line of a paragraph.\n\n![](/media/a.png)\n![](/media/b.png)\n\nSecond line.\n\nNext paragraph.");
});

test("offline, an album is not started: the text is unchanged and the message says why", async () => {
  const { view, content, sent } = await editor("Hello.", 6, [], { offline: true });
  await paste(content, ["a.png", "b.png"]);
  assert.deepEqual(sent, []);
  assert.equal(view.state.doc.toString(), "Hello.");
  assert.equal(toastText(), en["admin.editor.upload.offline"]);
});

/** The album hints in the picture popover, opened by the toolbar's picture key (blocks.ts `picker`). */
async function popoverHints(upload) {
  const { view } = await editor("", 0, [], { upload });
  const key = document.querySelector(`button[aria-label="${en["admin.editor.tool.picture"]}"]`);
  assert.ok(key, "the picture key is in the toolbar");
  key.click();
  const hints = [...document.querySelectorAll(".libpop .hint")].map((x) => x.textContent);
  view.focus();
  return hints;
}

test("the picture popover says how to make an album, only where uploading is allowed", async () => {
  assert.deepEqual(await popoverHints(true), [en["admin.editor.pic.album_hint"]]);
  // Without `media.upload` the popover offers the library only, so no hint about picking several.
  assert.deepEqual(await popoverHints(false), []);
});
