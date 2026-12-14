// The split screen's divider (web/admin/src/editor/divider.ts): drag, arrow keys, limits, double
// click and what is remembered, on happy-dom with a given width. Fit, scroll sync and the real
// layout run in a browser against the real Worker: tools/worker-test/editor-split.test.mjs.
import assert from "node:assert/strict";
import { after, beforeEach, test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const root = new URL("../../", import.meta.url);
const win = new Window({ url: "https://blog.example/admin/" });
for (const k of ["window", "document", "localStorage", "Node", "HTMLElement", "matchMedia"]) Object.defineProperty(globalThis, k, { value: k === "window" ? win : typeof win[k] === "function" && k === "matchMedia" ? win[k].bind(win) : win[k], configurable: true, writable: true });
after(() => win.happyDOM.close());

const out = await build({
  stdin: { contents: `export * from ${JSON.stringify(new URL("web/admin/src/editor/divider.ts", root).pathname)};`, resolveDir: new URL("web/admin/src/", root).pathname, loader: "ts" },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  nodePaths: [new URL("tools/node_modules", root).pathname],
});
const { createDivider } = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const KEY = "pb.preview.7";
let body, divider;
const width = (w) => {
  body = document.createElement("main");
  Object.defineProperty(body, "clientWidth", { value: w, configurable: true });
  body.getBoundingClientRect = () => ({ left: 0, right: w, width: w });
};
const mount = () => {
  divider = createDivider(() => body, 7);
  body.append(divider.el);
  divider.apply();
};
beforeEach(() => {
  localStorage.clear();
  width(1400);
});
const columns = () => body.style.getPropertyValue("--ed-w");
const attr = (n) => divider.el.getAttribute(n);
const saved = () => JSON.parse(localStorage.getItem(KEY) ?? "{}").split;
const key = (k, shiftKey = false) => divider.el.dispatchEvent(new win.KeyboardEvent("keydown", { key: k, shiftKey, bubbles: true, cancelable: true }));
const pointer = (type, clientX) => divider.el.dispatchEvent(new win.PointerEvent(type, { clientX, button: 0, pointerId: 1, bubbles: true, cancelable: true }));

test("half and half to start, told as a separator", () => {
  mount();
  assert.equal(columns(), "700px");
  assert.equal(attr("role"), "separator");
  assert.equal(attr("tabindex"), "0");
  assert.equal(attr("aria-orientation"), "vertical");
  assert.deepEqual([attr("aria-valuenow"), attr("aria-valuemin"), attr("aria-valuemax")], ["50", "29", "74"]);
});

test("a drag moves it, stops at both minimums, and is remembered for this user", () => {
  mount();
  pointer("pointerdown", 700);
  assert.ok(body.classList.contains("dragging"));
  pointer("pointermove", 840);
  assert.equal(columns(), "840px");
  assert.equal(attr("aria-valuenow"), "60");
  pointer("pointermove", 20);
  assert.equal(columns(), "400px", "the writing column stays readable");
  pointer("pointermove", 1390);
  assert.equal(columns(), "1040px", "the preview keeps 360 px");
  pointer("pointermove", 560);
  pointer("pointerup", 560);
  assert.ok(!body.classList.contains("dragging"));
  assert.ok(Math.abs(saved() - 0.4) < 0.001);
  pointer("pointermove", 900);
  assert.equal(columns(), "560px", "a pointer passing by no longer moves it");
  mount();
  assert.equal(columns(), "560px", "the next visit opens as left");
});

test("arrow keys step, Shift steps further, Home and End go to the limits", () => {
  mount();
  key("ArrowRight");
  assert.equal(columns(), "728px");
  key("ArrowLeft", true);
  assert.equal(columns(), "588px");
  key("Home");
  assert.equal(columns(), "400px");
  key("ArrowLeft");
  assert.equal(columns(), "400px");
  key("End");
  assert.equal(columns(), "1040px");
  assert.ok(Math.abs(saved() - 1040 / 1400) < 0.001);
});

test("right to left mirrors the drag and the arrows: the writing column is on the right", () => {
  body.setAttribute("dir", "rtl");
  body.getBoundingClientRect = () => ({ left: 0, right: 1400, width: 1400 });
  mount();
  pointer("pointerdown", 700);
  pointer("pointermove", 560);
  assert.equal(columns(), "840px", "dragged left, the column on the right grows");
  pointer("pointerup", 560);
  key("ArrowRight");
  assert.equal(columns(), "812px");
  key("ArrowLeft");
  assert.equal(columns(), "840px");
});

test("a double click makes the halves even again", () => {
  localStorage.setItem(KEY, JSON.stringify({ split: 0.65, size: "phone" }));
  mount();
  assert.equal(columns(), "910px");
  divider.el.dispatchEvent(new win.MouseEvent("dblclick", { bubbles: true }));
  assert.equal(columns(), "700px");
  assert.deepEqual(JSON.parse(localStorage.getItem(KEY)), { split: 0.5, size: "phone" });
});

test("a narrower window keeps the share and both minimums", () => {
  localStorage.setItem(KEY, JSON.stringify({ split: 0.7 }));
  width(900);
  mount();
  assert.equal(columns(), "540px");
  assert.equal(saved(), 0.7, "the window's limit is not saved over the choice");
});
