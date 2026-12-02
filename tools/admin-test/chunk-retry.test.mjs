// After a deploy that changed only text, an open tab's area files (`<area>-<oldhash>.js`) are gone
// for good. Every lazy screen must then offer a Try again that reloads the page (the new shell has
// the new names), not one that asks for the same missing file again. Offline, Try again asks again:
// the file still exists, the network was the problem.
//
// The real entry (main.ts) runs in happy-dom, so the editor's own failure path is covered too. Only
// boot.ts is replaced: it reads the page's boot data and fetches text files, which is what this
// test controls (the hashed names themselves: area-versions.test.mjs).
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const root = new URL("../../", import.meta.url).pathname;
const win = new Window({ url: "http://localhost/admin/" });
for (const k of ["document", "Node", "HTMLElement", "Element", "addEventListener", "removeEventListener", "getComputedStyle", "requestAnimationFrame", "matchMedia", "MutationObserver"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
const nav = { onLine: true };
Object.defineProperty(globalThis, "navigator", { value: nav, configurable: true, writable: true });

/** What the test controls: the page's address, reloads, and whether area files answer. */
const page = { path: "/admin/", reloads: 0, areaCalls: [], gone: true };
Object.defineProperty(globalThis, "location", {
  value: {
    get pathname() {
      return page.path;
    },
    get href() {
      return `http://localhost${page.path}`;
    },
    search: "",
    origin: "http://localhost",
    reload: () => void page.reloads++,
    assign: () => {},
  },
  configurable: true,
  writable: true,
});
globalThis.__page = page;

const ME = { id: 1, role: "owner", login: "o", display_name: "O", slug: "o", email: "o@x" };
globalThis.fetch = async (path) => {
  const body = String(path).startsWith("/api/auth/me") ? { user: ME } : {};
  return { ok: true, status: 200, text: async () => JSON.stringify(body) };
};

const STUB = `
export const readBoot = () => ({ lang: "en", langs: ["en"], site: "S", nonce: "" });
export const loadText = async () => ({
  messages: { "admin.state.retry": "Try again", "admin.state.network_title": "No connection", "admin.state.network_hint": "Check it" },
  fallback: {},
});
export const areaUrl = (lang, area) => "/admin/i18n/" + lang + "/" + area + "-0123456789.js";
export async function loadAreaText(lang, area) {
  globalThis.__page.areaCalls.push(area);
  if (globalThis.__page.gone) throw new TypeError("404 " + areaUrl(lang, area));
  return { messages: {}, fallback: {} };
}`;
const out = await build({
  entryPoints: [`${root}web/admin/src/main.ts`],
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  define: { MOCK: "false" },
  nodePaths: [`${root}tools/node_modules`],
  plugins: [{ name: "boot-stub", setup: (b) => b.onLoad({ filter: /web\/admin\/src\/boot\.ts$/ }, () => ({ contents: STUB, loader: "js" })) }],
});
const code = out.outputFiles[0].text;

const tick = () => new Promise((r) => setTimeout(r, 0));
const settle = async () => {
  for (let i = 0; i < 20; i++) await tick();
};
let run = 0;
/** One page load of the real entry at `path` (a fresh module each time, as a reload would be). */
async function open(path) {
  page.path = path;
  document.body.replaceChildren();
  const log = [console.error, console.warn];
  console.error = console.warn = () => {};
  try {
    await import(`data:text/javascript;base64,${Buffer.from(`${code}\n//${run++}`).toString("base64")}`);
    await settle();
  } finally {
    [console.error, console.warn] = log;
  }
}
const retryButton = () => [...document.querySelectorAll("[role=alert] button")].find((b) => b.textContent === "Try again");

// The editor (main.ts), the lazy boxes (account, media: screens.ts lazyBox), Settings, comments and the system log.
const SCREENS = [
  ["editor", "/admin/posts/new", "editor"],
  ["media", "/admin/media", "media"],
  ["account", "/admin/account", "account"],
  ["settings", "/admin/settings", "settings"],
  ["comments", "/admin/comments", "comments"],
  ["system log", "/admin/settings/log", "syslog"],
];

for (const [name, path, area] of SCREENS) {
  test(`${name}: online, its area text is gone after a deploy, Try again reloads the page`, async () => {
    nav.onLine = true;
    page.gone = true;
    page.reloads = 0;
    await open(path);
    assert.ok(page.areaCalls.includes(area), `${name} asked for the ${area} area: ${page.areaCalls}`);
    const retry = retryButton();
    assert.ok(retry, `${name}: the failed state with Try again`);
    page.areaCalls.length = 0;
    retry.click();
    await settle();
    assert.equal(page.reloads, 1, `${name}: Try again reloads (the old name never comes back)`);
    assert.deepEqual(page.areaCalls, [], `${name}: no request for the same gone file`);
  });

  test(`${name}: offline, Try again asks for the text again without a reload`, async () => {
    nav.onLine = false;
    page.gone = true;
    page.reloads = 0;
    await open(path);
    const retry = retryButton();
    assert.ok(retry, `${name}: the failed state with Try again`);
    page.areaCalls.length = 0;
    retry.click();
    await settle();
    assert.equal(page.reloads, 0, name);
    assert.ok(page.areaCalls.includes(area), `${name}: asked again: ${page.areaCalls}`);
    nav.onLine = true;
  });
}
