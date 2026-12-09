// The editor's toolbars (web/admin/src/editor/roving.ts): one Tab stop, arrows between shown keys.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/posts/1" });
for (const k of ["document", "HTMLElement", "ResizeObserver"]) Object.defineProperty(globalThis, k, { value: win[k], configurable: true, writable: true });
// happy-dom lays nothing out: a key is "shown" unless it carries data-off.
win.HTMLElement.prototype.getClientRects = function () {
  return this.hasAttribute("data-off") ? [] : [{}];
};

const out = await build({
  entryPoints: [new URL("../../web/admin/src/editor/roving.ts", import.meta.url).pathname],
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
});
const { roving } = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const bar = () => {
  const el = document.createElement("div");
  el.setAttribute("role", "toolbar");
  for (const name of ["a", "b", "hidden", "c"]) {
    const b = document.createElement("button");
    b.textContent = name;
    if (name === "hidden") b.setAttribute("data-off", "");
    el.append(b);
  }
  document.body.replaceChildren(el);
  roving(el);
  return el;
};
const press = (key) => document.activeElement.dispatchEvent(new win.KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
const at = () => document.activeElement.textContent;

test("arrows, Home and End move between shown keys and wrap; the hidden key is skipped", () => {
  const el = bar();
  el.querySelector("button").focus();
  press("ArrowRight");
  assert.equal(at(), "b");
  press("ArrowRight");
  assert.equal(at(), "c", "the hidden key is skipped");
  press("ArrowRight");
  assert.equal(at(), "a", "wraps");
  press("ArrowLeft");
  assert.equal(at(), "c");
  press("Home");
  assert.equal(at(), "a");
  press("End");
  assert.equal(at(), "c");
});

test("the bar is one Tab stop: only the focused key keeps tabindex 0", () => {
  const el = bar();
  el.querySelectorAll("button")[1].focus();
  const stops = [...el.querySelectorAll("button")].filter((b) => !b.hasAttribute("data-off") && b.tabIndex === 0).map((b) => b.textContent);
  assert.deepEqual(stops, ["b"]);
});

test("a modified arrow (a shortcut) is left alone", () => {
  const el = bar();
  el.querySelector("button").focus();
  document.activeElement.dispatchEvent(new win.KeyboardEvent("keydown", { key: "ArrowRight", ctrlKey: true, bubbles: true, cancelable: true }));
  assert.equal(at(), "a");
});
