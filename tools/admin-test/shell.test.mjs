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
const out = await build({
  stdin: {
    contents: `export * from ${JSON.stringify(new URL("web/admin/src/shell.ts", root).pathname)};
      export { initI18n } from ${JSON.stringify(new URL("web/admin/src/i18n.ts", root).pathname)};`,
    resolveDir: new URL("web/admin/src/", root).pathname,
    loader: "ts",
  },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
});
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
// Only the version label's real text is loaded: every other key stays bare, as these tests read them.
const versionText = /^version = "(.*)"$/m.exec(readFileSync(new URL("locales/en.toml", root), "utf8").split("[admin.nav]")[1])[1];
m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: { "admin.nav.version": versionText }, fallback: {} });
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

test("the version under the logo links to the project, in a new tab, with its own accessible name", () => {
  const app = frame();
  m.shell(app, "posts", "Site", undefined, undefined, true);
  const a = app.querySelector(".side .site .site-id .ver");
  assert.equal(a.previousElementSibling.tagName, "SPAN", "right under the site name");
  assert.equal(a.getAttribute("href"), "https://github.com/joiha-steven/plumblog");
  assert.equal(a.getAttribute("target"), "_blank");
  assert.equal(a.getAttribute("rel"), "noopener");
  assert.equal(a.getAttribute("aria-label"), "plumblog dev on GitHub", "the filled label, not the bare key");
  assert.equal(a.textContent, "dev", "tests build without the APP_VERSION define");
});

test("the account menu has the colours but no language switch any more", async () => {
  const app = frame();
  m.shell(app, "posts", "Site", { id: 1, login: "a", slug: "a", display_name: "A", bio: "", role: "owner" }, () => {}, true);
  app.querySelector(".side .me").click();
  await sleep(0);
  const menu = document.body.textContent;
  assert.ok(menu.includes("admin.me.colors"));
  assert.ok(!menu.includes("admin.me.language"));
});

test("a page title or status line focused by script shows no ring; controls keep the focus-visible ring", () => {
  const css = readFileSync(new URL("web/admin/css/components.css", root), "utf8");
  assert.match(css, /^:is\(h1, h2, h3, p\)\[tabindex="-1"\]:focus \{ outline: none; \}$/m);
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
  assert.match(css, /@media \(max-width: 599px\) \{[^@]*\.side \.foot[^{]*\{ display: none; \}/);
});

// --- the phone bar: five keys, the rest in the More sheet ---

const person = (role) => ({ id: 1, display_name: "Lan", role });
const draw = (screen, role = "owner") => {
  const app = frame();
  m.shell(app, screen, "Site", person(role), () => {}, true);
  return app;
};
const keys = (app) => [...app.querySelectorAll(".side .nav:not(.foot) > li > a:not(.in-more), .side .bar-more")].map((e) => e.getAttribute("href") ?? "more");
const keydown = (key) => document.dispatchEvent(new win.KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));

test("the phone bar has five keys for the owner and the writer: Pages and Settings are in More", () => {
  for (const role of ["owner", "writer"]) {
    const app = draw("posts", role);
    assert.deepEqual([...keys(app)].sort(), ["/admin/", "/admin/comments", "/admin/media", "/admin/stats", "more"].sort(), role);
    assert.equal(keys(app).length, 5, `${role}: at most five keys`);
    assert.ok(app.querySelector('.nav a[href="/admin/pages"]').classList.contains("in-more"));
    assert.equal(!!app.querySelector('.nav a[href="/admin/settings"]'), role === "owner", "Settings is the owner's");
    if (role === "owner") assert.ok(app.querySelector('.nav a[href="/admin/settings"]').classList.contains("in-more"));
  }
});

test("the stylesheet puts the five keys in order, hides the rest, and keeps every label at 11 px", () => {
  const css = readFileSync(new URL("web/admin/css/components.css", root), "utf8");
  const phone = /@media \(max-width: 599px\) \{\n  \.shell[\s\S]*?\n\}\n/.exec(css)?.[0] ?? "";
  assert.match(phone, /\.nav a\.in-more, \.me:not\(\.bar-more\) \{ display: none; \}/);
  const order = [...phone.matchAll(/\.nav a\[href="([^"]+)"\] \{ order: (\d); \}/g)].map((x) => `${x[2]}${x[1]}`);
  assert.deepEqual(order, ["1/admin/", "2/admin/comments", "3/admin/stats", "4/admin/media"]);
  assert.match(phone, /\.bar-more \{ order: 5; \}/);
  assert.ok(!/type-bar-sm/.test(phone), "no smaller label size on phones");
  assert.ok(!/clip-path: inset/.test(css.slice(css.indexOf("max-width: 599px"), css.indexOf("Page header"))), "labels are never hidden");
});

// The tablet rail once hid the labels with display: none, leaving eight icon links with no name (axe link-name, audit 2026-12-09).
test("the rail hides the nav labels from sight only, and every link has a name and a tooltip", () => {
  const css = readFileSync(new URL("web/admin/css/components.css", root), "utf8");
  const rail = /@media \(max-width: 1099px\) \{[\s\S]*?\n\}\n/.exec(css)?.[0] ?? "";
  assert.ok(rail && !/\.nav \.lbl[^{]*\{ display: none/.test(rail), "no display: none on the labels");
  assert.match(css, /@media \(min-width: 600px\) and \(max-width: 1099px\) \{ \.nav \.lbl, \.me \.who \{ position: absolute;[^}]*clip: rect\(0 0 0 0\)/);
  const app = draw("posts");
  for (const a of app.querySelectorAll(".side .nav a:not(.sub)")) {
    assert.ok(a.querySelector(".lbl")?.textContent, `${a.getAttribute("href")}: a label`);
    if (a.getAttribute("href") !== "/") assert.equal(a.getAttribute("title"), a.querySelector(".lbl").textContent);
  }
  // Explicit roles: WebKit drops a `list-style: none` list's semantics when its items are `display: contents`.
  assert.ok([...app.querySelectorAll('.side ul.nav[role="list"] > li[role="listitem"]')].length >= 7, "the nav is a list");
  assert.ok(app.querySelector('.side ul.nav-subs[role="list"] > li[role="listitem"] > a.sub'), "the status sub-items are a list");
});

// At full width the label is on screen: a title there made screen readers read the name twice ("Posts 42, link, Posts").
test("the nav links have a tooltip on the rail only", () => {
  const stub = globalThis.matchMedia;
  globalThis.matchMedia = (q) => ({ matches: !q.includes("max-width: 1099px"), addEventListener() {} });
  try {
    const app = draw("posts");
    const links = [...app.querySelectorAll(".side ul.nav:not(.foot) > li > a")];
    assert.ok(links.length >= 7);
    for (const a of links) assert.equal(a.getAttribute("title"), null, `${a.getAttribute("href")}: no title at full width`);
  } finally {
    globalThis.matchMedia = stub;
  }
});

test("More opens the sheet with the rest in sidebar order, and Escape closes it and gives focus back", async () => {
  const app = draw("posts");
  const more = app.querySelector(".bar-more");
  assert.equal(more.tagName, "BUTTON");
  assert.equal(more.getAttribute("aria-expanded"), "false");
  assert.equal(more.getAttribute("aria-controls"), "more-sheet");
  more.click();
  const sheet = document.querySelector("#more-sheet");
  assert.ok(sheet, "the sheet exists with the id aria-controls names");
  assert.equal(more.getAttribute("aria-expanded"), "true");
  assert.deepEqual([...sheet.querySelectorAll("a.menu-item")].map((a) => a.getAttribute("href")), ["/admin/pages", "/admin/tags", "/admin/series", "/admin/settings", "/admin/account", "/"]);
  assert.ok(sheet.contains(document.activeElement), "focus moves into the sheet");
  assert.equal(sheet.querySelectorAll("[aria-current]").length, 0, "nothing current on Posts");
  keydown("Escape");
  assert.equal(document.querySelector("#more-sheet"), null);
  assert.equal(more.getAttribute("aria-expanded"), "false");
  assert.equal(document.activeElement, more, "Escape returns focus to More");
  more.click();
  more.click();
  assert.equal(document.querySelector("#more-sheet"), null, "the key toggles it");
  more.click();
  await sleep(5);
  document.body.dispatchEvent(new win.Event("pointerdown", { bubbles: true }));
  assert.equal(document.querySelector("#more-sheet"), null, "a press outside closes it");
});

test("a writer's sheet has Tags and Series but no Settings", () => {
  const app = draw("posts", "writer");
  app.querySelector(".bar-more").click();
  assert.deepEqual([...document.querySelectorAll("#more-sheet a.menu-item")].map((a) => a.getAttribute("href")), ["/admin/pages", "/admin/tags", "/admin/series", "/admin/account", "/"]);
});

test("More is the current key when the screen is one of its entries, and the entry says so", () => {
  const cases = [["pages", "/admin/pages"], ["tags", "/admin/tags"], ["series", "/admin/series"], ["settings", "/admin/settings"], ["syslog", "/admin/settings"], ["account", "/admin/account"]];
  for (const [screen, href] of cases) {
    history.replaceState(null, "", screen === "account" ? "/admin/account" : "/admin/");
    const app = draw(screen);
    const more = app.querySelector(".bar-more");
    assert.equal(more.getAttribute("aria-current"), "page", screen);
    more.click();
    const current = [...document.querySelectorAll("#more-sheet [aria-current=page]")].map((a) => a.getAttribute("href"));
    assert.deepEqual(current, [href], screen);
    keydown("Escape");
  }
  history.replaceState(null, "", "/admin/");
  for (const screen of ["posts", "comments", "media", "stats"]) {
    assert.equal(draw(screen).querySelector(".bar-more").getAttribute("aria-current"), null, `${screen}: a key of its own is current`);
  }
});
