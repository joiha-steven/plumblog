// The waiting-comments badge on the Comments key of the compact nav (shell.ts, comments/pending.ts): its number, "99+", hidden at 0, and the link's accessible name.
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
      export { initI18n } from ${JSON.stringify(new URL("web/admin/src/i18n.ts", root).pathname)};
      export { havePending } from ${JSON.stringify(new URL("web/admin/src/comments/logic.ts", root).pathname)};
      export * as pending from ${JSON.stringify(new URL("web/admin/src/comments/pending.ts", root).pathname)};`,
    resolveDir: new URL("web/admin/src/", root).pathname,
    loader: "ts",
  },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
});
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
// The real English text of the few keys the badge uses.
const en = readFileSync(new URL("locales/en.toml", root), "utf8");
const key = (section, k) => new RegExp(`^${k} = "(.*)"$`, "m").exec(en.split(`[${section}]`)[1])[1];
m.initI18n(
  { nonce: "", site: "S", lang: "en", langs: ["en"] },
  {
    messages: {
      "admin.nav.version": key("admin.nav", "version"),
      "admin.nav.comments": key("admin.nav", "comments"),
      "admin.nav.comments_waiting": key("admin.nav", "comments_waiting"),
      "admin.nav.at_least": key("admin.nav", "at_least"),
    },
    fallback: {},
  },
);

const draw = (n) => {
  const app = document.createElement("div");
  document.body.replaceChildren(app);
  m.havePending(m.pending); // main.ts does this once the module has loaded: a nav drawn after it paints the count at once
  m.pending.setPending(n, 1000);
  m.shell(app, "posts", "Site", undefined, undefined, true, "owner");
  const link = app.querySelector('.nav a[href="/admin/comments"]');
  return { link, dot: link.querySelector(".nav-badge"), count: link.querySelector(".count") };
};

test("waiting comments show as a badge on the Comments key, and the link's name carries the number", () => {
  const { link, dot } = draw(23);
  assert.equal(dot.hidden, false);
  assert.equal(dot.textContent, "23");
  assert.equal(dot.getAttribute("aria-hidden"), "true");
  assert.equal(link.getAttribute("aria-label"), "Comments, 23 waiting");
});

test("no waiting comments: no badge and the link keeps its plain name", () => {
  const { link, dot } = draw(0);
  assert.equal(dot.hidden, true);
  assert.equal(link.getAttribute("aria-label"), null);
});

test("over 99 the badge says 99+; the link still names the real count", () => {
  assert.equal(draw(99).dot.textContent, "99");
  const { link, dot } = draw(120);
  assert.equal(dot.textContent, "99+");
  assert.equal(link.getAttribute("aria-label"), "Comments, 120 waiting");
});

test("a later count repaints the badge and the name; going to 0 hides it again", () => {
  const { link, dot } = draw(5);
  m.pending.setPending(7, 1000);
  assert.equal(dot.textContent, "7");
  assert.equal(link.getAttribute("aria-label"), "Comments, 7 waiting");
  m.pending.setPending(0, 1000);
  assert.equal(dot.hidden, true);
  assert.equal(link.getAttribute("aria-label"), null);
});

test("the stylesheet shows the badge only below 1100 px and nothing else of the nav counts", () => {
  const css = readFileSync(new URL("web/admin/css/components.css", root), "utf8");
  assert.match(css, /\.nav-badge \{ display: none; \}/);
  const compact = css.split("@media (max-width: 1099px)")[1];
  assert.match(compact, /\.nav \.count, \.nav \.sub/, "the wide-screen counts stay hidden");
  assert.match(compact, /\.nav \.nav-badge:not\(\[hidden\]\) \{ display: grid;/);
});
