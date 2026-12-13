// The shared question (`openPop` with a `.confirm` body, web/admin/src/ui.ts): asked in the page in place of the
// row's buttons, never over its neighbours; Cancel and Escape write nothing and give focus back; Enter is never global (a button acts on its own Enter); the destructive button is never the one focused first.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/" });
for (const k of ["document", "Node", "HTMLElement", "MutationObserver", "addEventListener", "removeEventListener"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
Object.defineProperty(globalThis, "location", { value: win.location, configurable: true, writable: true });
Object.defineProperty(globalThis, "navigator", { value: { onLine: true }, configurable: true, writable: true });

const root = new URL("../../", import.meta.url);
const options = {
  stdin: {
    contents: `export { openPop, closePop, loadExtra } from ${JSON.stringify(new URL("web/admin/src/ui.ts", root).pathname)};
      export { h } from ${JSON.stringify(new URL("web/admin/src/dom.ts", root).pathname)};`,
    resolveDir: new URL("tools/", root).pathname,
    loader: "ts",
  },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  nodePaths: [new URL("tools/node_modules", root).pathname],
};
const out = await build(options);
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
const { h, openPop, closePop } = m;
await m.loadExtra(); // the part that places an inline question, as after the first paint

const shut = (e) => e.hidden === true; // what an inline question stands in for is hidden while it is open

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
  assert.equal(document.querySelector(".pop") === null, true, "not a popover over its neighbours");
  assert.equal(q.body.parentElement === p.row, true, "inside the row");
  assert.equal(shut(p.row.querySelector(".row-act")), true, "the buttons it replaces are hidden while it is open");
  assert.equal(shut(p.above) || shut(p.below), false);
  assert.equal(q.body.getAttribute("role"), "group");
  assert.equal(q.body.getAttribute("aria-label"), "Delete this?");
  assert.ok(q.body.classList.contains("inline"));
});

test("focus goes to Cancel, never to the destructive button", () => {
  const p = page();
  const q = question();
  openPop(p.del, q.body, "Delete this?");
  assert.equal(document.activeElement === q.cancel, true);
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
  assert.equal(shut(p.row.querySelector(".row-act")), false);
  assert.equal(document.activeElement === p.del, true);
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
  assert.equal(shut(p.row.querySelector(".row-act")), false);
  assert.equal(document.activeElement === p.del, true);
});

test("no global Enter key: Enter in the page or in a field outside the block does not run the primary action", () => {
  const p = page();
  const q = question();
  let acted = 0;
  q.go.addEventListener("click", () => acted++);
  openPop(p.del, q.body, "Delete this?");
  key(p.above, "Enter");
  key(document.body, "Enter");
  assert.equal(acted, 0);
  closePop();
});

test("a lone button hides itself and the question follows its row; the next row stays", () => {
  const p = page({ group: false });
  const q = question();
  let hiddenAtFocus;
  p.del.addEventListener("focus", () => (hiddenAtFocus = p.del.hidden));
  openPop(p.del, q.body, "Delete this?");
  assert.equal(p.del.hidden, true);
  assert.equal(q.body.previousElementSibling === p.row, true, "right after the row it is about");
  assert.equal(shut(p.below) || shut(p.row), false, "the next row and the row itself stay");
  q.cancel.click();
  assert.equal(p.del.hidden, false);
  assert.equal(hiddenAtFocus, false, "the button is shown before it takes focus back");
  assert.equal(document.activeElement === p.del, true);
});

test("Escape while a write is pending keeps the question", () => {
  const p = page();
  const q = question();
  openPop(p.del, q.body, "Delete this?");
  q.go.disabled = true;
  q.cancel.disabled = true;
  key(q.go, "Escape");
  assert.equal(q.body.isConnected, true);
  q.go.disabled = false;
  q.cancel.disabled = false;
  key(q.cancel, "Escape");
  assert.equal(q.body.isConnected, false);
});

test("a question whose row was redrawn closes on Escape without giving focus to a detached button", () => {
  const p = page();
  const q = question();
  openPop(p.del, q.body, "Delete this?");
  p.row.remove();
  document.body.append(h("div", { id: "fresh" }, "redrawn"));
  key(document.body, "Escape");
  assert.equal(q.body.isConnected, false);
  assert.equal(document.activeElement === p.del, false);
  assert.equal(document.querySelector(".pop") === null, true);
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
  assert.equal(shut(p.row.querySelector(".row-act")), false);
});

test("a body that is not a question is still a popover", () => {
  const p = page();
  openPop(p.del, h("div", {}, h("button", { class: "menu-item", type: "button" }, "One")), "Menu");
  assert.ok(document.querySelector(".pop"));
  assert.equal(shut(p.row.querySelector(".row-act")), false);
  closePop();
});

// The first moment after a load: a second copy of ui.ts, whose lazy part has not arrived yet.
let copies = 0;
const early = (text = out.outputFiles[0].text) => import(`data:text/javascript;base64,${Buffer.from(`${text}\n// copy ${++copies}`).toString("base64")}`);
const arrived = async (ui) => {
  await ui.loadExtra();
  await new Promise((r) => setTimeout(r, 0));
};

test("a click before the part that places the question has arrived opens it once it has, the button busy meanwhile", async () => {
  const ui = await early();
  const p = page();
  const q = question();
  p.del.addEventListener("click", () => ui.openPop(p.del, q.body, "Delete this?"));
  p.del.click();
  assert.equal(p.del.getAttribute("aria-busy"), "true", "the click is not silent");
  // The look of a button that cannot be pressed (components.css), without `disabled`, which would drop focus.
  assert.equal(p.del.getAttribute("aria-disabled"), "true", "and it shows");
  assert.equal(p.del.disabled, false);
  assert.equal(document.querySelector(".pop") === null, true, "no popover over its neighbours");
  await arrived(ui);
  assert.equal(p.del.hasAttribute("aria-busy"), false);
  assert.equal(p.del.hasAttribute("aria-disabled"), false);
  assert.ok(q.body.classList.contains("inline"));
  assert.equal(q.body.parentElement === p.row, true, "inside the row");
  assert.equal(shut(p.row.querySelector(".row-act")), true);
  ui.closePop();
});

test("two clicks before it has arrived give one question", async () => {
  const ui = await early();
  const p = page();
  let closed = 0;
  ui.openPop(p.del, question().body, "Delete this?", { onClose: () => closed++ });
  ui.openPop(p.del, question().body, "Delete this?", { onClose: () => closed++ });
  await arrived(ui);
  assert.equal(document.querySelectorAll(".confirm").length, 1);
  assert.equal(closed, 0, "the first was never opened, so never closed");
  assert.equal(p.del.hasAttribute("aria-busy"), false);
  ui.closePop();
});

test("leaving, or the row going, before it has arrived opens nothing", async () => {
  for (const leave of [(ui) => ui.closePop(false), (ui, p) => p.row.remove()]) {
    const ui = await early();
    const p = page();
    ui.openPop(p.del, question().body, "Delete this?");
    leave(ui, p);
    await arrived(ui);
    assert.equal(document.querySelector(".confirm"), null);
    assert.equal(document.querySelector(".pop"), null);
    assert.equal(p.del.hasAttribute("aria-busy"), false);
  }
});

test("if the part cannot load, the question is asked as a popover", async () => {
  const broken = await build({
    stdin: { contents: options.stdin.contents, resolveDir: options.stdin.resolveDir, loader: "ts" },
    bundle: true,
    write: false,
    format: "esm",
    logLevel: "silent",
    nodePaths: options.nodePaths,
    plugins: [{ name: "no-chunk", setup: (b) => b.onLoad({ filter: /ui-extra\.ts$/ }, () => ({ contents: 'throw new Error("no chunk"); export const inline = 0;', loader: "ts" })) }],
  });
  const ui = await early(broken.outputFiles[0].text);
  const p = page();
  const q = question();
  const said = console.error;
  console.error = () => {};
  try {
    ui.openPop(p.del, q.body, "Delete this?");
    await arrived(ui);
  } finally {
    console.error = said;
  }
  assert.equal(document.querySelector(".pop") !== null, true);
  assert.equal(q.body.closest(".pop") !== null, true);
  assert.equal(p.del.hasAttribute("aria-busy"), false);
  ui.closePop();
});
