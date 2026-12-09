// The editor's theme type (web/admin/src/early.ts): a <style> with the page's nonce,
// asked for at every open, replaced when the theme changed, gone when the theme has none, and
// never a failure for the editor: it keeps the admin's own type.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const root = new URL("../../", import.meta.url).pathname;
const out = await build({ entryPoints: [`${root}web/admin/src/early.ts`], bundle: true, write: false, format: "esm" });
const { loadEditorType } = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const win = new Window({ url: "http://localhost/admin/" });
Object.defineProperty(globalThis, "document", { value: win.document, configurable: true, writable: true });
const asked = [];
const answer = (body, ok = true) => {
  globalThis.fetch = async (url, init) => (asked.push([url, init.cache]), { ok, status: ok ? 200 : 500, text: async () => body });
};
const style = () => document.getElementById("editor-type");

test("the sheet goes in one nonced style, re-asked without the cache at every open", async () => {
  answer(":root{--ty-size:1.2rem;}");
  await loadEditorType("n0");
  assert.equal(style().textContent, ":root{--ty-size:1.2rem;}");
  assert.equal(style().getAttribute("nonce"), "n0");
  assert.deepEqual(asked.at(-1), ["/admin/editor-type.css", "no-cache"]);
  // A theme switch: the next open replaces it, in the same element.
  answer(":root{--ty-size:2rem;}");
  await loadEditorType("n0");
  assert.equal(document.querySelectorAll("#editor-type").length, 1);
  assert.equal(style().textContent, ":root{--ty-size:2rem;}");
  assert.equal(asked.length, 2);
});

test("a theme with no type of its own takes the sheet away, and a failure leaves what was there", async () => {
  answer(":root{--ty-lh:1.5;}");
  await loadEditorType("n0");
  const errors = [];
  const log = console.error;
  console.error = (...a) => errors.push(a.join(" "));
  answer("", false);
  await loadEditorType("n0");
  globalThis.fetch = async () => { throw new TypeError("offline"); };
  await loadEditorType("n0");
  console.error = log;
  assert.equal(errors.length, 2, "each failure is logged, not thrown");
  assert.equal(style().textContent, ":root{--ty-lh:1.5;}");
  answer("");
  await loadEditorType("n0");
  assert.equal(style(), null);
});
