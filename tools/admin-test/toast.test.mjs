// The toast's action button, its pause on hover or focus, and how a later toast treats it (web/admin/src/ui.ts).
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/" });
for (const k of ["document", "location", "history", "Node", "HTMLElement", "addEventListener", "removeEventListener", "ResizeObserver", "MutationObserver", "getComputedStyle"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });

const root = new URL("../../", import.meta.url);
const out = await build({
  entryPoints: [new URL("web/admin/src/ui.ts", root).pathname],
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  nodePaths: [new URL("tools/node_modules", root).pathname],
});
const { toast } = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const el = () => document.querySelector(".toast");
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const fire = (type) => el().dispatchEvent(new win.Event(type));
const fresh = () => document.body.replaceChildren();

test("the action button closes the toast and runs the action once", () => {
  fresh();
  let ran = 0;
  toast("Moved", 1000, undefined, { label: "Undo", run: () => ran++ });
  const b = el().querySelector("button");
  assert.equal(b.type, "button");
  assert.equal(b.textContent, "Undo");
  b.click();
  assert.equal(el(), null);
  assert.equal(ran, 1);
});

test("hovering or focusing a toast holds it; leaving restarts the time", async () => {
  fresh();
  toast("Held", 60, undefined, { label: "Undo", run: () => {} });
  fire("mouseenter");
  await wait(120);
  assert.ok(el(), "still there while hovered");
  fire("mouseleave");
  await wait(120);
  assert.equal(el(), null);
  toast("Held", 60, undefined, { label: "Undo", run: () => {} });
  fire("focusin");
  await wait(120);
  assert.ok(el(), "still there while focused");
  fire("focusout");
  await wait(120);
  assert.equal(el(), null);
});

test("a plain toast arriving during an action toast waits for it, and does not drop the action", async () => {
  fresh();
  let ran = 0;
  toast("Moved", 100, undefined, { label: "Undo", run: () => ran++ });
  toast("Something else", 1000);
  assert.equal(el().textContent, "MovedUndo");
  await wait(160);
  assert.equal(el().textContent, "Something else", "shown once the action toast has ended");
  assert.equal(ran, 0);
});

test("plain toasts still replace each other", () => {
  fresh();
  toast("One");
  toast("Two");
  assert.equal(document.querySelectorAll(".toast").length, 1);
  assert.equal(el().textContent, "Two");
});
