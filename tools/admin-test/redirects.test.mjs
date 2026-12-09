// The Redirects section of Settings (web/admin/src/redirects/index.ts) in happy-dom against a fake Api:
// the add form's fields are described, with a "?" that says more than the hint.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";
import { helpProblems } from "./help-check.mjs";

const win = new Window({ url: "http://localhost/admin/settings/redirects" });
for (const k of ["document", "Node", "HTMLElement", "addEventListener", "removeEventListener", "requestAnimationFrame"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
Object.defineProperty(globalThis, "location", { value: win.location, configurable: true, writable: true });
Object.defineProperty(globalThis, "navigator", { value: { onLine: true }, configurable: true, writable: true });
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
    contents: `export { mountRedirects } from ${JSON.stringify(src("redirects/index.ts"))};
      export { initI18n } from ${JSON.stringify(src("i18n.ts"))};
      export { loadExtra, closePop } from ${JSON.stringify(src("ui.ts"))};`,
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
await m.loadExtra();

const tick = () => new Promise((r) => setTimeout(r, 0));
const settle = async () => {
  for (let i = 0; i < 6; i++) await tick();
};

async function mount() {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en }, async () => ({ messages: {}, fallback: {} }));
  m.closePop(false);
  document.body.replaceChildren();
  const api = { call: async () => ({ ok: true, value: { redirects: [{ from: "/old", to: "/new", created_at: Date.UTC(2026, 0, 2) }], next_cursor: null } }) };
  const box = document.createElement("div");
  // The create action sits in the page header (#574), as in People and Webhooks.
  const head = document.createElement("div");
  document.body.append(head, box);
  m.mountRedirects(box, api, { offline: () => false, head });
  await settle();
  return box;
}

test("help: the add form's two addresses are described and the help does not repeat the hint", async () => {
  const box = await mount();
  [...document.querySelectorAll("button")].find((b) => b.getAttribute("aria-expanded") === "false").click(); // Add, in the header
  await settle();
  const form = box.querySelector("form");
  assert.ok(form, "the add form opened");
  assert.deepEqual(helpProblems(form), []);
  assert.equal(form.querySelectorAll("button.help-btn").length, 2);
  assert.match(box.querySelector("#rd-from").getAttribute("aria-describedby"), /rd-from-hint rd-from-help/);
  const b = box.querySelector("#rd-to-help-btn");
  b.click();
  assert.equal(box.querySelector("#rd-to-help").hidden, false);
  assert.equal(b.getAttribute("aria-expanded"), "true");
});

test("add form: an Enter that belongs to an input method does not save", async () => {
  const box = await mount();
  [...document.querySelectorAll("button")].find((b) => b.getAttribute("aria-expanded") === "false").click(); // Add, in the header
  await settle();
  const input = box.querySelector("#rd-from");
  let saves = 0;
  input.form.requestSubmit = () => saves++;
  for (const ime of [{ isComposing: true }, { keyCode: 229 }]) input.dispatchEvent(new win.KeyboardEvent("keydown", { key: "Enter", cancelable: true, ...ime }));
  assert.equal(saves, 0);
  input.dispatchEvent(new win.KeyboardEvent("keydown", { key: "Enter", cancelable: true }));
  assert.equal(saves, 1, "a plain Enter still saves");
});
