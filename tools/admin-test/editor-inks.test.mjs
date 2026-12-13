// The orange and blue highlight inks in the editor, in happy-dom: the toolbar picker, the "/" menu
// entries and the live decoration on a real CodeMirror view.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { after, test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/editor" });
for (const k of ["window", "document", "navigator", "Node", "Element", "HTMLElement", "MutationObserver", "getComputedStyle", "requestAnimationFrame", "cancelAnimationFrame", "addEventListener", "removeEventListener"]) {
  const v = k === "window" ? win : typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
document.documentElement.lang = "en";
// The toolbar watches its size; layout is not computed here.
Object.defineProperty(globalThis, "ResizeObserver", { value: class { observe() {} disconnect() {} unobserve() {} }, configurable: true, writable: true });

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
const src = (p) => JSON.stringify(new URL(`web/admin/src/${p}`, root).pathname);
const out = await build({
  stdin: {
    contents: `export { createTools } from ${src("editor/tools.ts")};
      export { BLOCKS } from ${src("editor/blocks.ts")};
      export { createEditor } from ${src("editor/cm.ts")};
      export { closePop } from ${src("ui.ts")};
      export { initI18n } from ${src("i18n.ts")};`,
    resolveDir: new URL("web/admin/src/", root).pathname,
    loader: "ts",
  },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  nodePaths: [new URL("tools/node_modules", root).pathname],
});
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en });
after(() => win.happyDOM.close());

function editor(doc) {
  const parent = document.body.appendChild(document.createElement("div"));
  return m.createEditor(parent, doc, { lang: "en", nonce: "", label: "Text", placeholder: "", missingAlt: "", keys: [], shortcuts: [], update: () => {}, events: {}, margins: () => ({}) });
}

test("the highlight picker offers five named inks, orange and blue among them", () => {
  const view = editor("x");
  const rootEl = document.body.appendChild(document.createElement("div"));
  const toolbar = rootEl.appendChild(document.createElement("div"));
  m.createTools({ view: () => view, root: rootEl, toolbar, flags: { focus: false, typewriter: false }, phone: () => false, linkPrompt: () => {}, dropBubble: () => ({}) });
  toolbar.querySelector('[data-tool="highlight"]').click();
  const names = [...document.querySelectorAll(".pop-pots .pot")].map((p) => p.getAttribute("aria-label"));
  assert.deepEqual(names, ["Yellow", "Green", "Pink", "Orange", "Blue"]);
  m.closePop(false);
  view.destroy();
});

test('the "/" menu inserts orange and blue highlights', () => {
  for (const color of ["orange", "blue"]) {
    const b = m.BLOCKS.find((x) => x.id === `highlight_${color}`);
    assert.ok(b, `no block highlight_${color}`);
    const view = editor("a /hi");
    b.run(view, 2, 5); // the slash query is replaced by an empty pair, the caret inside
    assert.equal(view.state.doc.toString(), `a =={${color}}==`);
    assert.equal(view.state.selection.main.head, `a =={${color}}`.length);
    view.destroy();
  }
});

test("the live editor paints blue text with the blue ink", () => {
  const view = editor("=={blue}x==");
  const painted = [...view.dom.querySelectorAll(".cm-hl-blue")].map((n) => n.textContent);
  assert.deepEqual(painted, ["x"]);
  view.destroy();
});
