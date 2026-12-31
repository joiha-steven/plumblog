// A network change on Settings > People and > Comments, through the real entry (web/admin/src/main.ts): the page is not
// redrawn, so an invitation link shown once and a half-filled question stay. boot.ts is replaced, as update-early.test.mjs does.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const root = new URL("../../", import.meta.url).pathname;
const win = new Window({ url: "http://localhost/admin/" });
for (const k of ["document", "Node", "HTMLElement", "Element", "addEventListener", "removeEventListener", "getComputedStyle", "matchMedia", "MutationObserver"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
// Each test is a page load of its own: the window listeners of the loads before it are dropped.
const listeners = [];
globalThis.addEventListener = (...a) => {
  listeners.push(a);
  win.addEventListener(...a);
};
globalThis.requestAnimationFrame = (cb) => (setTimeout(cb, 0), 1);
Object.defineProperty(globalThis, "navigator", { value: { onLine: true }, configurable: true, writable: true });

const page = { path: "/admin/settings/users" };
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
    reload: () => {},
    assign: () => {},
  },
  configurable: true,
  writable: true,
});

document.documentElement.lang = "en";
// The real stretch is 600k PBKDF2 rounds (stretch.ts has its own tests).
Object.defineProperty(globalThis.crypto.subtle, "deriveBits", { value: async () => new Uint8Array(32).fill(7).buffer, configurable: true });

const ME = { id: 1, role: "owner", login: "o", display_name: "O", slug: "o", bio: "", disabled_at: null, created_at: 0, updated_at: 0 };
const reply = (status, body) => new Response(JSON.stringify(body), { status });
globalThis.fetch = async (path, init) => {
  const p = String(path);
  if (p === "/api/auth/me") return reply(200, { user: ME });
  if (p === "/api/auth/params") return reply(200, { site_id: "S", stretch_iterations: 600000, turnstile_site_key: null });
  if (p === "/api/v1/settings") return reply(200, { settings: {} });
  if (p === "/api/v1/comments/setup") return reply(200, { turnstile: "site_key", token_stored: true, admin_updates: true, version_id: "v1", deployed_by_cli: false, edit_minutes: 15, rate_count: 5, rate_minutes: 10, mail: "off", replies: "off" });
  if (p === "/api/v1/users") return reply(200, { users: [ME], next_cursor: null });
  if (p === "/api/v1/invites" && init?.method === "POST") return reply(200, { id: 1, role: "writer", created_at: 0, expires_at: 1, code: "CODE-ABC_123" });
  if (p === "/api/v1/invites") return reply(200, { invites: [] });
  return reply(200, {});
};

const STUB = `
export const readBoot = () => ({ lang: "en", langs: ["en"], site: "S", nonce: "" });
export const loadText = async () => ({ messages: {}, fallback: {} });
export const areaUrl = (lang, area) => "/admin/i18n/" + lang + "/" + area + ".js";
export async function loadAreaText() {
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
  plugins: [{ name: "stubs", setup: (b) => b.onLoad({ filter: /web\/admin\/src\/boot\.ts$/ }, () => ({ contents: STUB, loader: "js" })) }],
});
const code = out.outputFiles[0].text;

const tick = () => new Promise((r) => setTimeout(r, 0));
const settle = async () => {
  for (let i = 0; i < 30; i++) await tick();
};
const quiet = async (f) => {
  const log = [console.error, console.warn];
  console.error = console.warn = () => {};
  try {
    return await f();
  } finally {
    [console.error, console.warn] = log;
  }
};

test("offline and back: the invitation link shown once is still there, with only the banner coming and going", async () => {
  await quiet(async () => {
    await import(`data:text/javascript;base64,${Buffer.from(code).toString("base64")}`);
    await settle();
    document.querySelector("button.btn.primary[aria-expanded]").click();
    const form = document.querySelector(".usr-add form");
    form.querySelector("input[type=password]").value = "hunter2";
    form.dispatchEvent(new win.Event("submit", { bubbles: true, cancelable: true }));
    await settle();
  });
  const link = document.querySelector(".usr-link input[readonly]");
  assert.match(link.value, /CODE-ABC_123$/);
  for (const onLine of [false, true]) {
    navigator.onLine = onLine;
    await quiet(async () => {
      win.dispatchEvent(new win.Event(onLine ? "online" : "offline"));
      await settle();
    });
    assert.ok(link.isConnected, onLine ? "back online" : "offline");
    assert.equal(document.querySelectorAll("#main > .banner").length, onLine ? 0 : 1);
  }
});

test("the same on Settings > Comments: a typed password and an address not saved yet stay, and nothing can be pressed offline", async () => {
  for (const [type, fn] of listeners.splice(0)) win.removeEventListener(type, fn);
  page.path = "/admin/settings/comments";
  document.body.replaceChildren();
  await quiet(async () => {
    await import(`data:text/javascript;base64,${Buffer.from(`${code}\n//2`).toString("base64")}`);
    await settle();
    document.querySelector("[aria-labelledby=set-bot] .btn-row button").click();
    await settle();
  });
  const pw = document.querySelector("#set-bot-ask-password");
  const mail = document.querySelector("#set-mail_to");
  pw.value = "typed";
  mail.value = "me@example.com";
  for (const onLine of [false, true]) {
    navigator.onLine = onLine;
    await quiet(async () => {
      win.dispatchEvent(new win.Event(onLine ? "online" : "offline"));
      await settle();
    });
    assert.deepEqual([pw.isConnected, pw.value, mail.isConnected, mail.value], [true, "typed", true, "me@example.com"]);
    assert.deepEqual([mail.disabled, document.querySelector("#set-site_comments").disabled], [!onLine, !onLine]);
    assert.equal(document.querySelectorAll("#main > .banner").length, onLine ? 0 : 1);
  }
});
