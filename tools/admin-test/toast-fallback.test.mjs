// The toast when its lazy part (ui-extra) fails to load: the plain fallback still stands in the toasts landmark (web/admin/src/ui.ts).
import assert from "node:assert/strict";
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
// The lazy part as a gone chunk: importing it rejects.
const gone = { name: "gone", setup: (b) => {
  b.onResolve({ filter: /\/ui-extra$/ }, () => ({ path: "ui-extra", namespace: "gone" }));
  b.onLoad({ filter: /.*/, namespace: "gone" }, () => ({ contents: "throw new Error('chunk gone');", loader: "js" }));
} };
const out = await build({
  entryPoints: [new URL("web/admin/src/ui.ts", root).pathname],
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  plugins: [gone],
  nodePaths: [new URL("tools/node_modules", root).pathname],
});
const { toast } = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

test("a toast whose part failed to load still stands in the labelled toasts landmark", async () => {
  const logged = console.error;
  console.error = () => {};
  try {
    toast("Saved");
    for (let i = 0; i < 20 && !document.querySelector(".toast"); i++) await new Promise((r) => setTimeout(r, 5));
  } finally {
    console.error = logged;
  }
  const el = document.querySelector(".toast");
  assert.ok(el, "the fallback toast is shown");
  assert.equal(el.textContent, "Saved");
  assert.equal(el.parentElement.tagName, "ASIDE", "inside the landmark, not loose on body (axe region)");
  assert.equal(el.parentElement.id, "toasts");
  assert.ok(el.parentElement.getAttribute("aria-label"), "the landmark has a name");
});
