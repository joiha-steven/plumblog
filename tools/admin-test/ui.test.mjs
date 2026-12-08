// Shared UI pieces (web/admin/src/ui.ts, shell.ts) in happy-dom: the toast and its live region, the
// popover's keyboard exit, the tab title, the nav of a failed account check, the editor staying
// on screen when the network changes, the skip link, and error text without raw codes.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/" });
for (const k of ["document", "location", "history", "Node", "HTMLElement", "MutationObserver", "getComputedStyle", "requestAnimationFrame", "localStorage"]) {
  Object.defineProperty(globalThis, k, { value: win[k], configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
Object.defineProperty(globalThis, "navigator", { value: { onLine: true }, configurable: true, writable: true });
globalThis.matchMedia = () => ({ matches: true, addEventListener() {} });
globalThis.addEventListener ??= () => {};
document.documentElement.lang = "en";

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
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: ["shell.ts", "ui.ts", "i18n.ts", "router.ts"].map((f) => `export * from ${JSON.stringify(src(f))};`).join("\n"),
    resolveDir: new URL("tools/", root).pathname,
    loader: "ts",
  },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  nodePaths: [new URL("tools/node_modules", root).pathname],
});
const load = (tag) => import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text + `\n// ${tag}`).toString("base64")}`);
const m = await load("main");
await m.loadExtra(); // the toast and popover part, as after the first paint
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const logged = [];
console.error = (...a) => logged.push(a.join(" "));

function fresh() {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en });
  document.body.replaceChildren();
  document.querySelector("#live")?.remove();
}
const toastEl = () => document.querySelector(".toast");

test("toast: the text is announced through one permanent polite live region", async () => {
  fresh();
  await m.loadExtra();
  m.toast("Saved");
  const live = document.getElementById("live");
  assert.ok(live, "a live region exists");
  assert.equal(live.getAttribute("role"), "status");
  assert.equal(live.getAttribute("aria-live"), "polite");
  assert.equal(toastEl().getAttribute("role"), null, "the visible note is not a second live region");
  await sleep(120);
  assert.equal(live.textContent, "Saved");
  m.toast("Saved");
  await sleep(120);
  assert.equal(document.getElementById("live"), live, "the same node serves every toast");
  assert.equal(live.textContent, "Saved");
});

test("toast: hover and focus hold it, leaving lets it go", async () => {
  fresh();
  await m.loadExtra();
  m.toast("Held", 60);
  const el = toastEl();
  el.dispatchEvent(new win.Event("pointerenter"));
  await sleep(120);
  assert.ok(el.isConnected, "kept while hovered");
  el.dispatchEvent(new win.Event("pointerleave"));
  await sleep(120);
  assert.ok(!el.isConnected, "gone after the pointer left");
  m.toast("Focus", { ms: 60 });
  const b = toastEl();
  b.dispatchEvent(new win.FocusEvent("focusin", { bubbles: true }));
  await sleep(120);
  assert.ok(b.isConnected, "kept while focus is inside");
  b.dispatchEvent(new win.FocusEvent("focusout", { bubbles: true }));
  await sleep(120);
  assert.ok(!b.isConnected);
});

test("toast: a link or an action stays until closed, with a named close button", async () => {
  fresh();
  await m.loadExtra();
  m.toast("Posted", 30, { text: "View", href: "/x" });
  await sleep(100);
  const el = toastEl();
  assert.ok(el, "a toast with a link stays");
  const x = el.querySelector(".toast-x");
  assert.equal(x.getAttribute("aria-label"), "Close");
  x.click();
  assert.equal(toastEl(), null);
  let ran = 0;
  m.toast("Deleted", { action: { label: "Undo", run: () => ran++ } }); // no ms: an action waits to be used or closed
  await sleep(100);
  const undo = [...toastEl().querySelectorAll("button")].find((b) => b.textContent === "Undo");
  assert.ok(undo);
  undo.click();
  assert.equal(ran, 1);
  assert.equal(toastEl(), null);
  m.toast("Plain", 30);
  await sleep(100);
  assert.equal(toastEl(), null, "a plain toast still times out");
});

function menu(keepFocus = false) {
  const outside = document.createElement("button");
  const anchor = document.createElement("button");
  const a = document.createElement("button");
  const b = document.createElement("button");
  const box = document.createElement("div");
  box.append(a, b);
  document.body.append(outside, anchor);
  const pop = m.openPop(anchor, box, "Menu", { keepFocus });
  return { outside, anchor, a, b, pop };
}
const tab = (shiftKey = false) => document.dispatchEvent(new win.KeyboardEvent("keydown", { key: "Tab", shiftKey, bubbles: true, cancelable: true }));

test("popover: focus moving out closes it and stays where it went (a dialog a menu item opened keeps its focus)", () => {
  fresh();
  const { outside, anchor, a, pop } = menu();
  assert.ok(pop.isConnected);
  outside.focus();
  a.dispatchEvent(new win.FocusEvent("focusout", { bubbles: true, relatedTarget: outside }));
  assert.ok(!pop.isConnected);
  assert.equal(anchor.getAttribute("aria-expanded"), "false");
  assert.ok(document.activeElement === outside, "focus was not pulled back to the menu button");
});

test("popover: Tab past its last control (or Shift+Tab before its first) closes it and refocuses its button", () => {
  fresh();
  let t = menu();
  t.b.focus();
  tab();
  assert.ok(!t.pop.isConnected);
  assert.equal(document.activeElement, t.anchor);
  fresh();
  t = menu();
  t.a.focus();
  tab(true);
  assert.ok(!t.pop.isConnected);
  fresh();
  t = menu();
  t.a.focus();
  tab();
  assert.ok(t.pop.isConnected, "Tab inside the menu is left alone");
  m.closePop();
});

// The editor anchors the "/" menu and the picture popover on text, not a control: aria-expanded there is invalid
// (axe aria-allowed-attr, critical; found by the writing audit 2026-12-09).
test("popover: the open state is set on its button only, never on a text anchor", () => {
  fresh();
  const text = document.createElement("div");
  document.body.append(text);
  m.openPop(text, document.createElement("div"), "Slash", { keepFocus: true });
  assert.equal(text.getAttribute("aria-expanded"), null, "open");
  m.closePop(false);
  assert.equal(text.getAttribute("aria-expanded"), null, "closed");
  const t = menu();
  assert.equal(t.anchor.getAttribute("aria-expanded"), "true");
  m.closePop(false);
  assert.equal(t.anchor.getAttribute("aria-expanded"), "false");
});

test("popover: the slash menu (focus stays in the editor) and a menu item that closes it are unharmed", () => {
  fresh();
  const editor = document.createElement("textarea");
  document.body.append(editor);
  editor.focus();
  const { pop } = menu(true);
  editor.focus();
  tab();
  assert.ok(pop.isConnected, "Tab in the editor does not close the slash menu");
  m.closePop(false);
  assert.ok(!pop.isConnected);
  const t = menu();
  t.a.addEventListener("click", () => m.closePop(false));
  t.a.click();
  assert.ok(!t.pop.isConnected);
});

test("tab title: '<Screen> \u2013 <Site>', set once the lazy part is in", async () => {
  fresh();
  await m.loadExtra();
  const title = (route) => (m.setTitle(route, "My blog"), document.title);
  assert.equal(title({ screen: "posts" }), "Posts \u2013 My blog");
  assert.equal(title({ screen: "comments" }), "Comments \u2013 My blog");
  // Every settings section shares "Settings": section names load with the settings area, not the shell.
  assert.equal(title({ screen: "settings" }), "Settings \u2013 My blog");
  assert.equal(title({ screen: "settings", section: "webhooks" }), "Settings \u2013 My blog");
  assert.equal(title({ screen: "syslog" }), "Settings \u2013 My blog");
  assert.equal(title({ screen: "account" }), "Account \u2013 My blog");
  assert.equal(title({ screen: "edit", id: 3 }), "Edit post \u2013 My blog");
  assert.equal(title({ screen: "new" }), "New post \u2013 My blog");
  assert.equal(title({ screen: "missing" }), "Page not found \u2013 My blog");
});

const me = (role) => ({ id: 1, display_name: "Ann", role });
const app = () => {
  const a = document.createElement("div");
  document.body.replaceChildren(a);
  return a;
};
const links = (a) => [...a.querySelectorAll(".side .nav a")].map((x) => x.getAttribute("href"));

test("failed account check: the last known role keeps its nav, and the page keeps its header", () => {
  fresh();
  let a = app();
  m.shell(a, "posts", "S", undefined);
  assert.ok(!links(a).includes("/admin/settings"), "no role known: the minimal nav");
  a = app();
  m.shell(a, "posts", "S", undefined, undefined, false, "owner");
  assert.ok(links(a).includes("/admin/settings"), "the owner's nav");
  assert.ok(links(a).includes("/admin/comments"));
  a = app();
  m.shell(a, "posts", "S", me("writer"), undefined, false, "owner");
  assert.ok(!links(a).includes("/admin/settings"), "a real answer wins over the remembered role");
});

test("the role is remembered between visits, and only a real role is read back", () => {
  fresh();
  localStorage.clear();
  assert.equal(m.knownRole(), undefined);
  m.rememberRole("owner");
  assert.equal(m.knownRole(), "owner");
  localStorage.setItem("plumblog.admin.role", "root");
  assert.equal(m.knownRole(), undefined);
});

test("the editor's offline banner is docked once, and a network change still redraws the editor", () => {
  fresh();
  m.offlineDock(true);
  m.offlineDock(true);
  assert.equal(document.querySelectorAll(".banner.dock").length, 1, "never twice");
  m.offlineDock(false);
  assert.equal(document.querySelectorAll(".banner.dock").length, 0);
  // The redraw is what reopens a post that was created while the network was down (editor-sync test).
  let renders = 0;
  for (const screen of ["edit", "new", "posts"]) m.followNetwork(null, screen, true, () => renders++, true);
  assert.equal(renders, 3);
});

test("skip link: the first focusable element, a same-page link to the focusable main that the router leaves alone", () => {
  fresh();
  const a = app();
  const main = m.shell(a, "posts", "S", me("owner"));
  main.append(m.head("Posts"));
  const first = a.querySelector("a, button");
  assert.equal(first.className, "skip");
  assert.equal(first.getAttribute("href"), "#main");
  assert.equal(first.textContent, "Skip to content");
  assert.equal(main.getAttribute("tabindex"), "-1", "the browser can put focus on it");
  assert.match(readFileSync(new URL("web/admin/src/router.ts", root), "utf8"), /startsWith\("#"\)\) return;/, "the router does not follow a #link");
});

test("error text has no raw code; the code goes to the console", () => {
  fresh();
  logged.length = 0;
  const text = m.errorHint({ code: "internal", status: 500 });
  assert.ok(!text.includes("internal") && !text.includes("{") && !text.includes("("), text);
  assert.ok(logged.some((l) => l.includes("internal") && l.includes("500")));
});

test("toast before the extra chunk is loaded: it waits for it, in order, and nothing is lost", async () => {
  const x = await load("cold"); // its own copy: nothing loaded yet
  x.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en });
  document.body.replaceChildren();
  x.toast("First");
  assert.equal(document.querySelector(".toast"), null, "not drawn before the chunk is in");
  await x.loadExtra();
  await sleep(10);
  assert.equal(document.querySelector(".toast")?.textContent, "First");
  x.toast("Second", { action: { label: "Undo", run: () => {} } });
  assert.match(document.querySelector(".toast")?.textContent ?? "", /^SecondUndo/, "after the load a toast is drawn at once, and replaces the first");
});

test("toast and popover after the chunk is loaded need no network", async () => {
  fresh();
  await m.loadExtra();
  const real = globalThis.fetch;
  globalThis.fetch = () => Promise.reject(new Error("offline"));
  try {
    m.toast("Offline Undo", { action: { label: "Undo", run: () => {} } });
    assert.ok(document.querySelector(".toast .toast-act"), "the Undo button is there with no fetch");
  } finally {
    globalThis.fetch = real;
  }
});

test("toast with a button: the live region says how to reach it, Alt+Shift+T focuses it, closing returns focus", async () => {
  fresh();
  const before = document.createElement("button");
  document.body.append(before);
  before.focus();
  m.toast("Deleted", { action: { label: "Undo", run: () => {} } });
  await sleep(80);
  assert.match(document.getElementById("live").textContent, /^Deleted Undo: press Alt\+Shift\+T/);
  document.dispatchEvent(new window.KeyboardEvent("keydown", { altKey: true, shiftKey: true, code: "KeyT", bubbles: true, cancelable: true }));
  assert.equal(document.activeElement.textContent, "Undo", "the shortcut lands on the button");
  document.activeElement.dispatchEvent(new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  assert.equal(toastEl(), null);
  assert.equal(document.activeElement, before, "focus goes back to where it was");
});

test("the remembered role is forgotten on sign-out and when the sign-in page loads", () => {
  fresh();
  m.rememberRole("owner");
  assert.equal(m.knownRole(), "owner");
  m.rememberRole(null);
  assert.equal(m.knownRole(), undefined, "the next person at this browser sees no one's nav");
});

test("main.ts uses the remembered role only after the account check failed, and forgets it on sign-in screens", () => {
  const main = readFileSync(new URL("web/admin/src/main.ts", root), "utf8");
  assert.match(main, /me && !me\.ok \? knownRole\(\) : undefined/, "not while the check is loading");
  assert.match(main, /async function signedOut[^{]*\{\s*rememberRole\(null\);/);
});

test("router: a popstate that only changed the #hash (skip link, Back from it) draws nothing; a real route change does", () => {
  fresh();
  let draws = 0;
  globalThis.addEventListener = (...a) => win.addEventListener(...a); // the router listens on the window
  m.start(() => draws++);
  m.go("/admin/media");
  assert.equal(draws, 1);
  history.pushState(null, "", "/admin/media#main"); // what activating the skip link does
  win.dispatchEvent(new win.PopStateEvent("popstate"));
  assert.equal(draws, 1, "the skip link does not redraw the screen");
  history.pushState(null, "", "/admin/media");
  win.dispatchEvent(new win.PopStateEvent("popstate")); // Back from #main
  assert.equal(draws, 1, "Back from it does not either");
  history.pushState(null, "", "/admin/tags");
  win.dispatchEvent(new win.PopStateEvent("popstate"));
  assert.equal(draws, 2, "a different route does");
});
