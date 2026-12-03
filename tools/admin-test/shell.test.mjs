// The admin frame (web/admin/src/shell.ts) in a stand-in DOM: a route change keeps the frame and
// the page on screen until the new page has its data (no flash of loading rows), the View blog
// link, and (from the stylesheet) no focus ring on a page title that only takes focus by script.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/" });
for (const k of ["document", "location", "history", "Node", "HTMLElement", "MutationObserver", "getComputedStyle", "requestAnimationFrame"]) {
  Object.defineProperty(globalThis, k, { value: win[k], configurable: true, writable: true });
}
globalThis.matchMedia = () => ({ matches: true, addEventListener() {} });
globalThis.addEventListener ??= () => {};
globalThis.window = win;
globalThis.localStorage = win.localStorage;
// Missing UI text is reported once per key; these tests read the keys themselves.
console.warn = () => {};

const root = new URL("../../", import.meta.url);
const out = await build({ entryPoints: [new URL("web/admin/src/shell.ts", root).pathname], bundle: true, write: false, format: "esm", logLevel: "silent" });
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function frame() {
  const app = document.createElement("div");
  document.body.replaceChildren(app);
  return app;
}

/** Loading rows as ui.ts draws them: a box marked busy. */
const busyBox = () => {
  const b = document.createElement("div");
  b.setAttribute("aria-busy", "true");
  return b;
};

test("the first draw builds the frame and shows its page at once", () => {
  const app = frame();
  const main = m.shell(app, "posts", "Site", undefined, undefined, true);
  let done = 0;
  m.reveal(main, () => done++);
  assert.equal(app.querySelectorAll(".shell").length, 1);
  assert.equal(main.id, "main");
  assert.ok(!main.classList.contains("arriving"));
  assert.equal(done, 1);
});

test("a route change keeps the frame and the old page until the new one is ready", async () => {
  const app = frame();
  const first = m.shell(app, "posts", "Site", undefined, undefined, true);
  first.append(document.createElement("h1"));
  const frameEl = app.querySelector(".shell");
  const next = m.shell(app, "pages", "Site", undefined, undefined, true);
  assert.equal(app.querySelector(".shell"), frameEl, "the frame is the same element, not redrawn");
  const box = busyBox();
  next.append(box);
  let done = 0;
  m.reveal(next, () => done++);
  // Waiting: the old page stays on screen (inert, without the landmark id), the new one hidden.
  assert.ok(first.isConnected && first.inert && !first.id, "old page shown, inert, id moved");
  assert.ok(next.classList.contains("arriving") && next.inert && next.id === "main", "new page hidden and inert");
  assert.equal(done, 0);
  // The data arrives: the loading rows go, the new page shows and the old one is removed.
  box.removeAttribute("aria-busy");
  await sleep(0);
  assert.ok(!first.isConnected, "old page removed");
  assert.ok(!next.classList.contains("arriving") && !next.inert);
  assert.equal(done, 1, "focus moves once, after the page shows");
  assert.equal(app.querySelectorAll(".main").length, 1);
});

test("a page with nothing to load replaces the old one in the same task", () => {
  const app = frame();
  const first = m.shell(app, "posts", "Site", undefined, undefined, true);
  const next = m.shell(app, "settings", "Site", undefined, undefined, true);
  m.reveal(next, () => {});
  assert.ok(!first.isConnected && !next.classList.contains("arriving"));
});

test("a slow page shows with its loading rows after the wait, and a newer route wins", async () => {
  const app = frame();
  m.shell(app, "posts", "Site", undefined, undefined, true);
  const slow = m.shell(app, "media", "Site", undefined, undefined, true);
  slow.append(busyBox());
  m.reveal(slow, () => {});
  await sleep(m.REVEAL_WAIT_MS + 50);
  assert.ok(!slow.classList.contains("arriving"), "shown after REVEAL_WAIT_MS");
  assert.equal(app.querySelectorAll(".main").length, 1);
  // Two quick clicks: the first page still loading is dropped for the second.
  const a = m.shell(app, "pages", "Site", undefined, undefined, true);
  a.append(busyBox());
  m.reveal(a, () => {});
  const b = m.shell(app, "comments", "Site", undefined, undefined, true);
  assert.ok(!a.isConnected, "the unfinished page is dropped");
  m.reveal(b, () => {});
  assert.deepEqual([...app.querySelectorAll(".main")], [b]);
});

test("without keep (the editor's error screen) the frame is drawn fresh and shown", () => {
  const app = frame();
  m.shell(app, "posts", "Site", undefined, undefined, true);
  const main = m.shell(app, "posts", "Site", undefined);
  assert.ok(!main.classList.contains("arriving"));
  assert.equal(app.querySelectorAll(".main").length, 1);
});

test("View blog opens the public site in a new tab and says so", () => {
  const app = frame();
  m.shell(app, "posts", "Site", undefined, undefined, true);
  const a = app.querySelector(".side .foot a");
  assert.equal(a.getAttribute("href"), "/");
  assert.equal(a.getAttribute("target"), "_blank");
  assert.equal(a.getAttribute("rel"), "noopener");
  assert.equal(a.getAttribute("aria-label"), "admin.nav.view_blog_new_tab");
  assert.equal(a.querySelector(".lbl").textContent, "admin.nav.view_blog");
  assert.ok(a.querySelector("svg.i"), "the external-link icon");
});

test("a page title focused by script shows no ring; controls keep the focus-visible ring", () => {
  const css = readFileSync(new URL("web/admin/css/components.css", root), "utf8");
  assert.match(css, /^:is\(h1, h2\)\[tabindex="-1"\]:focus \{ outline: none; \}$/m);
  assert.match(css, /:is\(:focus-visible, \.is-focus\) \{ --focus: var\(--focus-ring\); \}/);
  // ui.ts `head`: the title is the focus target the rule above is for.
  assert.match(readFileSync(new URL("web/admin/src/ui.ts", root), "utf8"), /h\("h1", \{ tabindex: -1 \}, title\)/);
});

test("a route change keeps keyboard focus on the same sidebar link, not on the page body", () => {
  const app = frame();
  m.shell(app, "posts", "Site", undefined, undefined, true);
  const link = [...app.querySelectorAll(".side .nav a")].find((a) => a.getAttribute("href") !== "/" && !a.getAttribute("aria-current"));
  link.focus();
  assert.equal(document.activeElement, link);
  m.shell(app, "pages", "Site", undefined, undefined, true);
  assert.ok(!link.isConnected, "the old sidebar is gone");
  assert.notEqual(document.activeElement, document.body);
  assert.equal(document.activeElement.getAttribute("href"), link.getAttribute("href"));
  assert.ok(app.querySelector(".side").contains(document.activeElement));
});

test("View blog is in the account menu on phones only: the sidebar foot has it from 600 px up", () => {
  const app = frame();
  m.shell(app, "posts", "Site", undefined, undefined, true);
  app.querySelector(".me").click();
  const item = document.querySelector('.menu-item[href="/"]');
  assert.ok(item, "the menu has the link");
  assert.ok(item.classList.contains("phone"));
  const css = readFileSync(new URL("web/admin/css/components.css", root), "utf8");
  assert.match(css, /^@media \(min-width: 600px\) \{ \.menu-item\.phone \{ display: none; \} \}$/m);
  assert.match(css, /@media \(max-width: 599px\) \{[^@]*\.side \.foot \{ display: none; \}/);
});
