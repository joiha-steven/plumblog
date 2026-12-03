// The reading-progress plugin's inline script: no layout read while it runs, the first state
// from an IntersectionObserver, and without one the scroll listener still works. Runs in happy-dom.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { Window } from "happy-dom";

const PARTIAL = readFileSync(new URL("../../plugins/reading-progress/partials/body_end.html", import.meta.url), "utf8");
const SRC = PARTIAL.match(/<script>([\s\S]*?)<\/script>/)[1];

function load({ io = true } = {}) {
  const window = new Window({ url: "https://blog.test/post" });
  window.document.body.innerHTML = `<article><p>Post</p></article><div class="rp" aria-hidden="true"><i></i></div>`;
  const reads = { rect: 0 };
  // The article is 3000 px tall, 1100 px above the top of an 800 px viewport: half read.
  const rect = { top: -1100, height: 3000 };
  window.document.querySelector("article").getBoundingClientRect = () => (reads.rect++, rect);
  const frames = [];
  const listeners = {};
  const scope = {
    document: window.document,
    addEventListener: (type, fn) => (listeners[type] = fn),
    requestAnimationFrame: (cb) => frames.push(cb),
    innerHeight: 800,
  };
  const IO = class {
    constructor(cb) {
      this.cb = cb;
    }
    observe(el) {
      frames.push(() => this.cb([{ target: el, boundingClientRect: rect, rootBounds: { height: 800 } }], this));
    }
    disconnect() {}
  };
  scope.window = io ? { IntersectionObserver: IO } : {};
  if (io) scope.IntersectionObserver = IO;
  new Function("scope", `with (scope) {${SRC}}`)(scope);
  const flush = () => {
    while (frames.length) frames.shift()();
  };
  const bar = () => window.document.querySelector(".rp i").style.transform;
  return { reads, flush, listeners, bar };
}

test("the first state comes from the observer; nothing reads layout while loading", () => {
  const { reads, flush, bar } = load();
  assert.equal(reads.rect, 0);
  flush();
  assert.equal(reads.rect, 0, "the observer's geometry, not a forced read");
  assert.equal(bar(), "scaleX(0.5)");
});

test("without IntersectionObserver the listeners are still attached and the bar moves", () => {
  const { reads, flush, listeners, bar } = load({ io: false });
  assert.equal(reads.rect, 0, "no layout read while the script runs");
  assert.equal(typeof listeners.scroll, "function");
  flush();
  assert.equal(bar(), "scaleX(0.5)");
  listeners.scroll();
  flush();
  assert.equal(reads.rect, 2);
});
