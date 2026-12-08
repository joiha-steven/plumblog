// The toast's action button, its pause on hover or focus, and how a later toast treats it (web/admin/src/ui.ts).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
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
const { toast, loadExtra } = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

await loadExtra();
const el = () => document.querySelector(".toast");
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const fire = (type) => el().dispatchEvent(new win.Event(type));
const fresh = () => document.body.replaceChildren();

test("the action button closes the toast and runs the action once", () => {
  fresh();
  let ran = 0;
  toast("Moved", { ms: 1000, action: { label: "Undo", run: () => ran++ } });
  const b = el().querySelector("button");
  assert.equal(b.type, "button");
  assert.equal(b.textContent, "Undo");
  b.click();
  assert.equal(el() === null, true);
  assert.equal(ran, 1);
});

test("hovering or focusing a toast holds it; leaving restarts the time", async () => {
  fresh();
  toast("Held", { ms: 60, action: { label: "Undo", run: () => {} } });
  fire("pointerenter");
  await wait(120);
  assert.ok(el(), "still there while hovered");
  fire("pointerleave");
  await wait(120);
  assert.equal(el() === null, true);
  toast("Held", { ms: 60, action: { label: "Undo", run: () => {} } });
  fire("focusin");
  await wait(120);
  assert.ok(el(), "still there while focused");
  fire("focusout");
  await wait(120);
  assert.equal(el() === null, true);
});

test("a plain toast arriving during an action toast shows at once above it; the action stays", async () => {
  fresh();
  let ran = 0;
  toast("Moved", { ms: 100, action: { label: "Undo", run: () => ran++ } });
  toast("Something else", 1000);
  const texts = [...document.querySelectorAll(".toast")].map((x) => x.textContent);
  assert.deepEqual(texts, ["MovedUndo", "Something else"]);
  assert.equal(document.querySelectorAll(".toast")[1].style.getPropertyValue("--toast-lift") !== "", true, "stands above the Undo toast");
  // --lift is the 1 px hover token: a toast that sets it moves its own buttons instead.
  assert.equal(document.querySelectorAll(".toast")[1].style.getPropertyValue("--lift"), "", "and leaves the hover token alone");
  await wait(160);
  assert.deepEqual([...document.querySelectorAll(".toast")].map((x) => x.textContent), ["Something else"], "the Undo toast timed out, the other stays");
  assert.equal(document.querySelector(".toast").style.getPropertyValue("--toast-lift"), "", "and drops to the bottom");
  assert.equal(ran, 0);
});

test("the focus option puts the keyboard on the action button", () => {
  fresh();
  toast("Moved", { ms: 1000, action: { label: "Undo", run: () => {} }, focus: true });
  assert.equal(document.activeElement === el().querySelector("button"), true, "the Undo button has focus");
});

test("plain toasts still replace each other", () => {
  fresh();
  toast("One");
  toast("Two");
  assert.equal(document.querySelectorAll(".toast").length, 1);
  assert.equal(el().textContent, "Two");
});

// happy-dom has no layout or painting, so these two phone rules are read from the shipped CSS.
const css = readFileSync(new URL("web/admin/css/components.css", root), "utf8");
const rule = (selector) => css.split("\n").find((l) => l.trimStart().startsWith(`${selector} {`)) ?? "";

test("phone: the toast's close key takes a full finger (44px) without growing", () => {
  const area = rule(".toast .toast-x::after");
  assert.match(area, /width: var\(--ctl\); height: var\(--ctl\);/, "--ctl is 44px on touch");
  assert.match(area, /position: absolute/, "out of the flow, so nothing moves");
  assert.match(rule(".toast .toast-x"), /position: relative/);
  // The touch rule for toast buttons pads inline: on this 20px key that pushed the glyph 5px off the area's centre.
  assert.match(rule(".toast .toast-x"), /padding: 0;/);
});

test("phone: nothing reads through the bottom bar", () => {
  const bar = css.split("\n").find((l) => l.trimStart().startsWith(".side {") && l.includes("position: fixed")) ?? "";
  assert.match(bar, /background: var\(--surface\)/, "an opaque colour, in light and dark");
  assert.doesNotMatch(bar, /--glass\)|backdrop-filter/);
});

test("toasts stand in one labelled landmark that leaves with the last toast", async () => {
  fresh();
  toast("Moved", { ms: 1000, action: { label: "Undo", run: () => {} } });
  toast("Saved", 40);
  const box = el().parentElement;
  assert.equal(box.tagName, "ASIDE", "inside a complementary landmark (axe region)");
  assert.ok(box.getAttribute("aria-label"), "the landmark has a name");
  assert.equal(document.querySelectorAll("aside").length, 1, "one landmark for all toasts");
  assert.equal(document.querySelectorAll(".toast").length, 2);
  document.querySelector(".toast-act").click();
  assert.ok(document.querySelector("aside"), "stays while a toast is up");
  await wait(80);
  assert.equal(document.querySelector(".toast"), null);
  assert.equal(document.querySelector("aside"), null, "no empty landmark left behind");
});
