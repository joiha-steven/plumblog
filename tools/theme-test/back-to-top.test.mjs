// The back-to-top plugin's script: a click hands focus to the main content, never to the
// skip link (which would then show and stay), and nothing measures the page while the script
// itself runs (a forced layout on long posts). Runs in happy-dom.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { Window } from "happy-dom";

const SRC = readFileSync(new URL("../../plugins/back-to-top/assets/back-to-top.js", import.meta.url), "utf8");

// Mirrors themes/spring/templates/base.html and the plugin's body_end partial.
const BODY = `<a class="skip" href="#main_content">Skip to content</a>
<header><a href="/">Home</a></header>
<main id="main_content" class="wrap"><p>Post</p></main>
<button class="btt" type="button" data-btt><span class="btt-text">Back to top</span></button>`;

// The browser calls an observer back after its own layout, with the geometry it measured:
// here the page is scrolled 2000 px down an 800 px viewport.
const observer = (frames) =>
  class {
    constructor(cb) {
      this.cb = cb;
    }
    observe(el) {
      frames.push(() => this.cb([{ target: el, boundingClientRect: { top: -2000 }, rootBounds: { height: 800 } }], this));
    }
    disconnect() {}
  };

function load({ io = true } = {}) {
  const window = new Window({ url: "https://blog.test/post" });
  window.document.body.innerHTML = BODY;
  const reads = { scrollY: 0 };
  const frames = [];
  const scope = {
    document: window.document,
    addEventListener: window.addEventListener.bind(window),
    matchMedia: (q) => window.matchMedia(q),
    scrollTo: () => {},
    requestAnimationFrame: (cb) => frames.push(cb),
    setTimeout: (cb) => frames.push(cb),
    innerHeight: 800,
  };
  // As in a browser, the global and `window.IntersectionObserver` are the same class, or both absent.
  scope.window = io ? { IntersectionObserver: observer(frames) } : {};
  if (io) scope.IntersectionObserver = scope.window.IntersectionObserver;
  Object.defineProperty(scope, "scrollY", { get: () => (reads.scrollY++, 2000) });
  // `with` so `scrollY` stays a live getter, as on `window`.
  new Function("scope", `with (scope) {${SRC}}`)(scope);
  const flush = () => {
    while (frames.length) frames.shift()();
  };
  return { window, reads, flush };
}

test("loading the script reads no layout; the first state comes from an observer", () => {
  const { window, reads, flush } = load();
  assert.equal(reads.scrollY, 0, "no scrollY read while the script runs");
  flush();
  assert.equal(reads.scrollY, 0, "the first state comes from the observer, not a layout read");
  assert.ok(window.document.querySelector("[data-btt]").classList.contains("on"), "shown once measured");
});

test("without IntersectionObserver the first state is measured on the next frame", () => {
  const { window, reads, flush } = load({ io: false });
  assert.equal(reads.scrollY, 0, "no scrollY read while the script runs");
  flush();
  assert.equal(reads.scrollY, 1);
  assert.ok(window.document.querySelector("[data-btt]").classList.contains("on"));
});

test("a click focuses the main content, not the skip link", () => {
  const { window } = load();
  const main = window.document.getElementById("main_content");
  window.document.querySelector("[data-btt]").click();
  // Compare a description, not the elements: a failing message would print the whole DOM.
  const active = window.document.activeElement;
  assert.equal(`${active.tagName}#${active.id}.${active.className}`, "MAIN#main_content.wrap");
  assert.equal(main.getAttribute("tabindex"), "-1", "focusable by script only, never tabbed to");
  assert.ok(main.hasAttribute("data-top-focus"), "the plugin CSS hides its ring");
});
