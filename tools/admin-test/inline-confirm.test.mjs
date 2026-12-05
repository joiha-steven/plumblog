// The shared question (`openPop` with a `.confirm` body, web/admin/src/ui.ts): asked in the page in place of the
// row's buttons, never over its neighbours; Cancel and Escape write nothing and give focus back; Enter acts only
// while focus is inside; the destructive button is never the one focused first.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/" });
for (const k of ["document", "Node", "HTMLElement", "addEventListener", "removeEventListener"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
Object.defineProperty(globalThis, "location", { value: win.location, configurable: true, writable: true });
Object.defineProperty(globalThis, "navigator", { value: { onLine: true }, configurable: true, writable: true });

const root = new URL("../../", import.meta.url);
const out = await build({
  stdin: {
    contents: `export { openPop, closePop } from ${JSON.stringify(new URL("web/admin/src/ui.ts", root).pathname)};
      export { h } from ${JSON.stringify(new URL("web/admin/src/dom.ts", root).pathname)};`,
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
const { h, openPop, closePop } = m;

/** A row: text, then its buttons in `.row-act` (or alone), with a neighbour above and below. */
function page({ group = true } = {}) {
  closePop(false);
  document.body.replaceChildren();
  const del = h("button", { class: "btn danger", type: "button" }, "Delete");
  const other = h("button", { class: "btn", type: "button" }, "Edit");
  const row = h("div", { class: "item" }, h("span", {}, "the row"), group ? h("div", { class: "row-act" }, other, del) : del);
  const above = h("div", { class: "item", id: "above" }, "above");
  const below = h("div", { class: "item", id: "below" }, "below");
  document.body.append(above, row, below);
  return { del, other, row, above, below };
}
const question = (extra = []) => {
  const cancel = h("button", { class: "btn", type: "button", onclick: () => closePop() }, "Cancel");
  const go = h("button", { class: "btn danger", type: "button" }, "Yes, delete");
  const body = h("div", { class: "confirm" }, h("div", { class: "confirm-q" }, h("strong", {}, "Delete this?"), ...extra), h("div", { class: "btn-row end" }, cancel, go));
  return { body, cancel, go };
};
const key = (el, k) => el.dispatchEvent(new win.KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));

test("a question stands in place of the row's buttons, in the page: no popover, neighbours untouched", () => {
  const p = page();
  const q = question();
  openPop(p.del, q.body, "Delete this?");
  assert.equal(document.querySelector(".pop"), null, "not a popover over its neighbours");
  assert.equal(q.body.parentElement, p.row, "inside the row");
  assert.equal(p.row.querySelector(".row-act").hidden, true, "the buttons it replaces are hidden while it is open");
  assert.equal(p.above.hidden || p.below.hidden, false);
  assert.equal(q.body.getAttribute("role"), "group");
  assert.equal(q.body.getAttribute("aria-label"), "Delete this?");
  assert.ok(q.body.classList.contains("inline"));
});

test("focus goes to Cancel, never to the destructive button", () => {
  const p = page();
  const q = question();
  openPop(p.del, q.body, "Delete this?");
  assert.equal(document.activeElement, q.cancel);
  assert.ok(q.go.classList.contains("danger"), "a destructive action stays visually distinct");
});

test("Cancel writes nothing, shows the buttons again and returns focus to the one that asked", () => {
  const p = page();
  const q = question();
  let acted = 0;
  q.go.addEventListener("click", () => acted++);
  openPop(p.del, q.body, "Delete this?");
  q.cancel.click();
  assert.equal(acted, 0);
  assert.equal(q.body.isConnected, false);
  assert.equal(p.row.querySelector(".row-act").hidden, false);
  assert.equal(document.activeElement, p.del);
});

test("Escape does the same as Cancel", () => {
  const p = page();
  const q = question();
  let acted = 0;
  q.go.addEventListener("click", () => acted++);
  openPop(p.del, q.body, "Delete this?");
  key(q.cancel, "Escape");
  assert.equal(acted, 0);
  assert.equal(q.body.isConnected, false);
  assert.equal(p.row.querySelector(".row-act").hidden, false);
  assert.equal(document.activeElement, p.del);
});

test("Enter in a field inside the question runs the primary action; Enter elsewhere does not", () => {
  const p = page();
  const field = h("input", { type: "text", class: "input" });
  const q = question([field]);
  let acted = 0;
  q.go.addEventListener("click", () => acted++);
  openPop(p.del, q.body, "Delete this?");
  key(p.above, "Enter");
  assert.equal(acted, 0, "focus outside the block: nothing");
  key(field, "Enter");
  assert.equal(acted, 1);
  q.go.disabled = true;
  key(field, "Enter");
  assert.equal(acted, 1, "a busy (disabled) action is not run again");
});

test("a lone button hides itself and the question follows its row", () => {
  const p = page({ group: false });
  const q = question();
  openPop(p.del, q.body, "Delete this?");
  assert.equal(p.del.hidden, true);
  assert.equal(q.body.previousElementSibling, p.row, "right after the row it is about");
  q.cancel.click();
  assert.equal(p.del.hidden, false);
  assert.equal(document.activeElement, p.del);
});

test("`replace` names what the question stands in for", () => {
  const p = page();
  const q = question();
  const label = p.row.firstElementChild;
  openPop(p.del, q.body, "Delete this?", { replace: label });
  assert.equal(label.hidden, true);
  assert.equal(p.row.querySelector(".row-act").hidden, false);
  closePop();
});

test("one question at a time: opening another closes the first and shows its buttons", () => {
  const p = page();
  const a = question();
  openPop(p.del, a.body, "A");
  const b = question();
  openPop(p.other, b.body, "B");
  assert.equal(a.body.isConnected, false);
  assert.equal(b.body.isConnected, true);
  assert.equal(p.row.querySelectorAll(".confirm").length, 1);
  closePop();
  assert.equal(p.row.querySelector(".row-act").hidden, false);
});

test("a body that is not a question is still a popover", () => {
  const p = page();
  openPop(p.del, h("div", {}, h("button", { class: "menu-item", type: "button" }, "One")), "Menu");
  assert.ok(document.querySelector(".pop"));
  assert.equal(p.row.querySelector(".row-act").hidden, false);
  closePop();
});
