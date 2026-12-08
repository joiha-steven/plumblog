// Settings > Update's first read, started at boot beside `me` (web/admin/src/main.ts, update/index.ts `getOnce`):
// only for a user who may manage settings (a writer is 403 on it), only once `me` said so, and read once: the
// screen takes the early answer and asks again only when it is drawn again. The real entry runs in happy-dom
// with boot.ts replaced, as editor-frame.test.mjs does.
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

const page = { path: "/admin/settings/update" };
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

// A failed run that kept a restore point: the screen offers "Done, start over" (dismiss), which reads the update again.
const FAILED_RUN = { id: "r1", version: "0.1.2", from_version: "0.1.1", step: "migrate", index: 4, total: 10, status: "failed", detail: {}, error: { code: "migration_failed", step: "migrate", detail: "x" }, migrated: true, bookmark: "bm-0123", previous_version_id: null, can_cancel: false, can_roll_back: false, can_dismiss: true, can_abandon: false, probe: null };
const INFO = { running: { version: "0.1.1", version_id: "v-old" }, latest: null, available: false, blocked: null, error: null, min_from: null, remember_token: false, batch_files: 5, run: null };

/** Per test: who `me` is, a gate holding its answer, and every request made. */
let api;
const reply = (status, body) => new Response(JSON.stringify(body), { status });
globalThis.fetch = async (path, init) => {
  const p = String(path);
  api.calls.push(`${init?.method ?? "GET"} ${p}`);
  if (p === "/api/auth/me") {
    if (api.meGate) await api.meGate;
    return reply(200, { user: { id: 1, role: api.role, login: "o", display_name: "O", slug: "o", email: "o@x" } });
  }
  if (p === "/api/v1/update") return api.role === "owner" ? reply(200, { ...INFO, run: api.run }) : reply(403, { error: "auth.forbidden" });
  if (p === "/api/v1/update/run" && init?.method === "POST") {
    api.run = null;
    return reply(200, {});
  }
  if (p.startsWith("/api/v1/posts?")) return reply(200, { posts: [], next_cursor: null, counts: null });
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
let run = 0;
/** One page load of the real entry at `path`. */
async function open(path) {
  page.path = path;
  document.body.replaceChildren();
  for (const a of listeners.splice(0)) win.removeEventListener(...a);
  const n = run++;
  await quiet(async () => {
    await import(`data:text/javascript;base64,${Buffer.from(`${code}\n//${n}`).toString("base64")}`);
    await settle();
  });
}
/** An in-app navigation (the router's popstate path). */
const go = (path) =>
  quiet(async () => {
    page.path = path;
    window.dispatchEvent(new win.PopStateEvent("popstate"));
    await settle();
  });
const reads = () => api.calls.filter((c) => c === "GET /api/v1/update").length;

test("a writer never asks for the update (403 for them): not at boot, not from a screen", async () => {
  api = { calls: [], role: "writer", meGate: null, run: null };
  await open("/admin/settings/update");
  assert.ok(api.calls.includes("GET /api/auth/me"));
  assert.equal(reads(), 0);
});

test("the early read waits for `me`: nothing is asked before it answers, then once", async () => {
  let answer;
  api = { calls: [], role: "owner", meGate: new Promise((r) => (answer = r)), run: null };
  const loading = open("/admin/settings/update");
  await settle();
  assert.ok(api.calls.includes("GET /api/auth/me"), "`me` is on its way");
  assert.equal(reads(), 0, "no update read before `me` says who this is");
  answer();
  await loading;
  await settle();
  assert.equal(reads(), 1, "the early read, which the screen then used");
  assert.ok(document.querySelector("#upd-h"), "the Update screen is drawn");
});

test("the screen reads the early answer, and asks once more only when drawn again", async () => {
  api = { calls: [], role: "owner", meGate: null, run: null };
  await open("/admin/settings/update");
  assert.equal(reads(), 1, "one read for boot and the first draw together");
  await go("/admin/");
  await go("/admin/settings/update");
  assert.equal(reads(), 2, "drawn again: one new read, not the used early answer and not two");
});

test("after the early answer is used, a later load (Done, start over) asks the server", async () => {
  api = { calls: [], role: "owner", meGate: null, run: FAILED_RUN };
  await open("/admin/settings/update");
  assert.equal(reads(), 1);
  const button = (text) => [...document.querySelectorAll("button")].find((b) => b.textContent === text);
  await quiet(async () => {
    button("admin.update.dismiss").click();
    await settle();
    button("admin.update.dismiss_confirm").click();
    await settle();
  });
  assert.ok(api.calls.includes("POST /api/v1/update/run"), "the run was dismissed");
  assert.equal(reads(), 2, "the load after it went to the server, not to the used early answer");
});

// An early answer no screen used must not outlive the boot screen: another tab may apply or dismiss the update meanwhile.
test("an early read not used before the first navigation is dropped: a later open of Update asks again", async () => {
  let answer;
  api = { calls: [], role: "owner", meGate: new Promise((r) => (answer = r)), run: null };
  const loading = open("/admin/settings/update");
  await settle();
  await go("/admin/"); // Posts, before `me` answered and before the Update screen was drawn
  answer();
  await loading;
  await settle();
  const before = reads();
  await go("/admin/settings/update");
  assert.equal(reads(), before + 1, "a fresh read for the screen");
  assert.ok(before <= 1);
});
