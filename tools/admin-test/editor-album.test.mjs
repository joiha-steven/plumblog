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
async function editor(text, caret, fail = [], { offline = false, upload = true, gate, url = (n) => `/media/${n}` } = {}) {
  const sent = [];
  const api = {
    async call() {
      return { ok: true, value: { series: [], next_cursor: null } };
    },
    async media() {
      return { ok: true, value: { media: [], next_cursor: null } };
    },
    async upload(file, progress, signal) {
      sent.push(file.name);
      // A test may hold an upload (to type or cancel meanwhile); what it returns answers instead.
      const held = gate && (await gate(file, signal));
      if (held) return held;
      progress(1);
      if (fail.includes(file.name)) return { ok: false, error: { code: "server", status: 500 } };
      return { ok: true, value: { url: url(file.name) } };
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

test("dropped on the blank line between two paragraphs, an album and a picture get a blank line on both sides", async () => {
  for (const [names, block] of [
    [["a.png", "b.png"], "![](/media/a.png)\n![](/media/b.png)"],
    [["a.png"], "![](/media/a.png)"],
  ]) {
    const { view, content } = await editor("A\n\nB", 2);
    await paste(content, names);
    assert.equal(view.state.doc.toString(), `A\n\n${block}\n\nB`, names.join(","));
  }
});

test("Cancel during an album puts in the pictures already uploaded, once, and removes the card", async () => {
  let cancel;
  const gate = (file, signal) =>
    file.name === "b.png" &&
    new Promise((r) => {
      signal.addEventListener("abort", () => r({ ok: false, error: { code: "cancelled", status: 0 } }), { once: true });
      cancel = () => document.querySelector(".cm-upload .btn").click();
    });
  const { view, content, sent, box } = await editor("Hello.", 6, [], { gate });
  await paste(content, ["a.png", "b.png", "c.png"]);
  assert.ok(box.querySelector(".cm-upload"), "the card shows while b.png uploads");
  cancel();
  for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 5));
  assert.deepEqual(sent, ["a.png", "b.png"], "nothing is sent after Cancel");
  assert.equal(view.state.doc.toString(), "Hello.\n\n![](/media/a.png)\n");
  assert.equal(box.querySelector(".cm-upload"), null, "the card is gone");
  assert.equal(toastText(), "", "a cancel says nothing");
});

test("text typed while an album uploads moves the album with its card, not to the old offset", async () => {
  let release;
  const gate = (file) => file.name === "a.png" && new Promise((r) => (release = () => r(undefined)));
  const { view, content } = await editor("Hello.\n\nEnd.", 6, [], { gate });
  await paste(content, ["a.png", "b.png"]);
  view.dispatch({ changes: { from: 0, insert: "New first line.\n\n" } });
  release();
  for (let i = 0; i < 40; i++) await new Promise((r) => setTimeout(r, 5));
  assert.equal(view.state.doc.toString(), "New first line.\n\nHello.\n\n![](/media/a.png)\n![](/media/b.png)\n\nEnd.");
});

test("an address with a space or parenthesis stays one picture per line, in an album and alone", async () => {
  // The Worker never returns such a name today (`key_name`), but the editor must not trust that.
  const url = (n) => `/media/1/my photo (${n}).png`;
  const enc = (n) => `/media/1/my%20photo%20%28${n}%29.png`;
  const album = await editor("", 0, [], { url });
  await paste(album.content, ["a.png", "b.png"]);
  assert.equal(album.view.state.doc.toString(), `![](${enc("a.png")})\n![](${enc("b.png")})\n`);
  const one = await editor("", 0, [], { url });
  await paste(one.content, ["a.png"]);
  assert.equal(one.view.state.doc.toString(), `![](${enc("a.png")})\n`);
  // The editor reads the line as one image: its picture is drawn with the encoded address.
  assert.ok(one.box.querySelector(`.cm-img img[src="${enc("a.png")}"]`), "drawn as one picture");
});

test("in the writing view an album is one block of thumbnails with one note, and its source shows with the caret on it", async () => {
  const text = "Intro.\n\n![](/media/a.png)\n![Two](/media/b.png)\n![](/media/c.png)\n\nEnd.";
  const { view, box } = await editor(text, 1);
  await new Promise((r) => setTimeout(r, 20));
  const albums = box.querySelectorAll(".cm-album");
  assert.equal(albums.length, 1, "one album block");
  assert.equal(albums[0].querySelectorAll(".cm-album-grid img").length, 3);
  assert.equal(box.querySelectorAll(".cm-img").length, 0, "no full-size pictures");
  const note = en["admin.editor.album_no_alt.other"].replace("{count}", "2").replace("{total}", "3");
  assert.equal(albums[0].querySelector(".cm-cap.miss").textContent, note);
  // The caret on one of its lines: the three lines as source, the album under them.
  view.dispatch({ selection: { anchor: text.indexOf("![Two]") } });
  await new Promise((r) => setTimeout(r, 20));
  assert.equal(box.querySelectorAll(".cm-line.cm-imgsrc").length, 3);
  assert.equal(box.querySelectorAll(".cm-album").length, 1);
});

test("a picture line inside a text paragraph, or alone, stays a single picture", async () => {
  const text = "Words.\n![](/media/a.png)\n![](/media/b.png)\n\n![](/media/c.png)";
  const { box } = await editor(text, 0);
  await new Promise((r) => setTimeout(r, 20));
  assert.equal(box.querySelectorAll(".cm-album").length, 0, "not a paragraph of pictures alone, so no grid on the page either");
  assert.equal(box.querySelectorAll(".cm-img").length, 3);
});

/** The writing view's album blocks for `text`: for each, its thumbnail count and note. */
async function albumsOf(text) {
  const { box } = await editor(`Top.\n\n${text}`, 0);
  await new Promise((r) => setTimeout(r, 20));
  return [...box.querySelectorAll(".cm-album")].map((a) => [a.querySelectorAll(".cm-album-grid img").length, a.querySelector(".cm-cap")?.textContent ?? ""]);
}

test("videos are never album tiles, as on the page: two videos, or a picture and a video, stay apart", async () => {
  assert.deepEqual(await albumsOf("![](/media/a.mp4)\n![](/media/b.webm#wide)"), []);
  assert.deepEqual(await albumsOf("![](/media/a.png)\n![](/media/b.MP4)"), []);
  assert.equal((await albumsOf("![](/media/a.png#wide)\n![](/media/b.png)")).length, 1, "a size hint on a picture is fine");
});

test("a heading above or a code fence below ends the paragraph, so the album still shows", async () => {
  const note = en["admin.editor.album_no_alt.other"].replace("{count}", "2").replace("{total}", "2");
  assert.deepEqual(await albumsOf("## Trip\n![](/media/a.png)\n![](/media/b.png)"), [[2, note]]);
  assert.deepEqual(await albumsOf("![](/media/a.png)\n![](/media/b.png)\n```\ncode\n```"), [[2, note]]);
});

test("a description of spaces only counts as missing", async () => {
  const note = en["admin.editor.album_no_alt.one"].replace("{count}", "1").replace("{total}", "2");
  assert.deepEqual(await albumsOf("![ ](/media/a.png)\n![Heron](/media/b.png)"), [[2, note]]);
});

test("an address the page would refuse (javascript:, data:) makes no album", async () => {
  assert.deepEqual(await albumsOf("![](javascript:void0)\n![](/media/b.png)"), []);
  assert.deepEqual(await albumsOf("![](data:image/png;base64,AA)\n![](/media/b.png)"), []);
  assert.equal((await albumsOf("![](https://example.com/a.png)\n![](/media/b.png)")).length, 1, "http(s) is fine");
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
