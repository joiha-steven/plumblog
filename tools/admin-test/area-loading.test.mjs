// loadArea (web/admin/src/i18n.ts) and the places that use it: a lazy screen waits for its text,
// shows the "could not load" state with Try again when the text fails, and a language change
// loads each area again in the new language. The loader is a fake; the build's own files are
// checked by locale-areas.test.mjs and tools/worker-test/admin.test.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/" });
for (const k of ["document", "Node", "HTMLElement", "addEventListener", "removeEventListener", "requestAnimationFrame"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
Object.defineProperty(globalThis, "location", { value: win.location, configurable: true, writable: true });
Object.defineProperty(globalThis, "navigator", { value: { onLine: true }, configurable: true, writable: true });
document.documentElement.lang = "en";

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { initI18n, loadArea, t } from ${JSON.stringify(src("i18n.ts"))};
      export { screen } from ${JSON.stringify(src("screens.ts"))};
      export { mountSettings } from ${JSON.stringify(src("settings.ts"))};`,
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
const tick = () => new Promise((r) => setTimeout(r, 0));
const settle = async () => {
  for (let i = 0; i < 8; i++) await tick();
};

const CORE = { messages: { "admin.state.retry": "Try again", "admin.state.network_title": "No connection", "admin.state.network_hint": "Check it", "admin.nav.posts": "Posts", "admin.nav.pages": "Pages" }, fallback: {} };
const TEXT = {
  en: { users: { messages: { "admin.users.title": "People" }, fallback: {} }, settings: { messages: {}, fallback: { "admin.settings.nav": "English nav" } } },
  vi: { users: { messages: { "admin.users.title": "Nguoi" }, fallback: {} } },
};
/** A loader that records its calls; `down` makes it fail like an offline fetch. */
function loader(down = () => false) {
  const calls = [];
  const fn = async (lang, area) => {
    calls.push(`${lang}/${area}`);
    await tick();
    if (down()) throw new TypeError("Failed to fetch");
    return TEXT[lang]?.[area] ?? { messages: {}, fallback: {} };
  };
  return { fn, calls };
}
const boot = (lang) => ({ lang, langs: ["en", "vi"], site: "S", nonce: "" });
const ME = { id: 1, role: "owner", login: "o", display_name: "O", slug: "o" };
const quiet = async (f) => {
  const log = console.error;
  console.error = () => {};
  try {
    return await f();
  } finally {
    console.error = log;
  }
};

test("loadArea merges the area's messages and English fallback, once per language", async () => {
  const l = loader();
  m.initI18n(boot("en"), CORE, l.fn);
  assert.equal(m.t("admin.users.title"), "admin.users.title", "before: the key itself, as for any missing key");
  await Promise.all([m.loadArea("users"), m.loadArea("users")]);
  await m.loadArea("users");
  assert.equal(m.t("admin.users.title"), "People");
  await m.loadArea("settings");
  assert.equal(m.t("admin.settings.nav"), "English nav", "fallback merged");
  assert.equal(m.t("admin.nav.posts"), "Posts", "core text kept");
  assert.deepEqual(l.calls, ["en/users", "en/settings"]);
});

test("a failed load rejects, is not remembered, and the next call asks again", async () => {
  let down = true;
  const l = loader(() => down);
  m.initI18n(boot("en"), CORE, l.fn);
  await assert.rejects(m.loadArea("users"), /fetch/);
  assert.equal(m.t("admin.users.title"), "admin.users.title");
  down = false;
  await m.loadArea("users");
  assert.equal(m.t("admin.users.title"), "People");
  assert.deepEqual(l.calls, ["en/users", "en/users"]);
});

test("a language change loads every area again, in the new language", async () => {
  const l = loader();
  m.initI18n(boot("en"), CORE, l.fn);
  await m.loadArea("users");
  assert.equal(m.t("admin.users.title"), "People");
  // Account > language reloads the page, which starts i18n over with the new language's core text.
  m.initI18n(boot("vi"), { messages: { "admin.nav.posts": "Bai" }, fallback: {} }, l.fn);
  assert.equal(m.t("admin.users.title"), "admin.users.title", "the old language's area text is gone");
  await m.loadArea("users");
  assert.equal(m.t("admin.users.title"), "Nguoi");
  assert.deepEqual(l.calls, ["en/users", "vi/users"]);
});

test("a slow load from the old language never lands in the new one", async () => {
  const slow = { fn: async () => (await tick(), await tick(), TEXT.en.users), calls: [] };
  m.initI18n(boot("en"), CORE, slow.fn);
  const old = m.loadArea("users");
  m.initI18n(boot("vi"), CORE, loader().fn);
  await old;
  assert.equal(m.t("admin.users.title"), "admin.users.title");
});

// Posts draws the tag filter field (lists.ts `mountTagFind`), whose text is in the `tags` area, for everyone.
// The first-run checklist (onboarding.ts) has its text in its own area, loaded with its chunk for an owner's Posts
// while the card is not stored hidden. Everything else on these two screens stays on core text.
const listApi = { call: async () => ({ ok: true, value: { settings: {} } }), posts: async () => ({ ok: true, value: { posts: [], next_cursor: null } }) };
const areasFor = async (name, me) => {
  const l = loader();
  m.initI18n(boot("en"), CORE, l.fn);
  await quiet(async () => {
    m.screen(name, me, listApi);
    await settle();
  });
  return [...l.calls].sort();
};
const store = new Map();
Object.defineProperty(globalThis, "localStorage", {
  value: { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, String(v)), removeItem: (k) => store.delete(k) },
  configurable: true,
  writable: true,
});

test("Pages needs only core text; a writer's Posts loads only the tags area", async () => {
  store.clear();
  assert.deepEqual(await areasFor("pages", ME), []);
  assert.deepEqual(await areasFor("posts", { ...ME, role: "writer" }), ["en/tags"]);
});

test("an owner's Posts loads the tags area, and the onboarding area only while the checklist is not stored hidden", async () => {
  store.clear();
  // The weekly backup's status line (screens.ts backupSlot) brings its own small text area for an owner.
  assert.deepEqual(await areasFor("posts", ME), ["en/backup", "en/onboarding", "en/tags"]);
  store.set(`pb.onboarding.${ME.id}`, JSON.stringify({ skipped: [], hidden: true }));
  assert.deepEqual(await areasFor("posts", ME), ["en/backup", "en/tags"], "hidden for good: the filter field's text and the backup line's");
});

test("offline: the code chunk loads but its text does not, so the screen says it could not load, with Try again", async () => {
  let down = true;
  // Really offline: online, a failed load means a deploy renamed the file and Try again reloads (chunk-retry.test.mjs).
  navigator.onLine = false;
  const l = loader(() => down);
  m.initI18n(boot("en"), CORE, l.fn);
  const api = { call: async () => ({ ok: true, value: { tokens: [], passkeys: [], settings: {} } }) };
  // Account is a lazy box; Settings its own; each must show the failed state, never a half-text screen.
  for (const [name, area] of [["account", "account"], ["settings", "settings"]]) {
    l.calls.length = 0;
    const box = (await quiet(async () => {
      const kids = m.screen(name, ME, api).filter((c) => c instanceof HTMLElement);
      await settle();
      return kids.at(-1);
    }));
    const alert = box.querySelector("[role=alert] > .empty");
    assert.ok(alert, `${name}: failed state shown`);
    assert.match(alert.textContent, /No connection/, name);
    const retry = [...alert.querySelectorAll("button")].find((b) => b.textContent === "Try again");
    assert.ok(retry, `${name}: Try again`);
    assert.ok(l.calls.some((c) => c.endsWith(`/${area}`)), `${name} asked for the ${area} area: ${l.calls}`);
    // Back online: Try again asks again and the failed state goes away.
    down = false;
    navigator.onLine = true;
    l.calls.length = 0;
    retry.click();
    await settle();
    assert.ok(!box.querySelector("[role=alert] > .empty"), `${name}: failed state gone after retry`);
    assert.ok(l.calls.some((c) => c.endsWith(`/${area}`)), `${name} retried ${area}`);
    down = true;
    navigator.onLine = false;
  }
  navigator.onLine = true;
});

test("offline in a Settings section: that section says it could not load, the rest of Settings stays", async () => {
  let down = false;
  const l = loader(() => down);
  m.initI18n(boot("en"), CORE, l.fn);
  await m.loadArea("settings");
  down = true;
  const api = { call: async (_, path) => ({ ok: true, value: path.includes("invites") ? { invites: [] } : { users: [{ id: 1, login: "o", slug: "o", display_name: "O", bio: "", role: "owner", disabled_at: null, created_at: 1, updated_at: 0 }], next_cursor: null } }) };
  let offline = true;
  const box = document.createElement("div");
  document.body.append(box);
  await quiet(async () => {
    m.mountSettings(box, api, { role: "owner", me: { id: 1, login: "o" }, section: "users", offline: () => offline, head: document.createElement("header") });
    await settle();
  });
  const alert = box.querySelector("[role=alert] > .empty");
  assert.ok(alert, "failed state in the section");
  assert.ok(box.querySelector(".settings nav, .settings-main"), "Settings frame stays");
  assert.ok(l.calls.includes("en/users"));
  down = false;
  offline = false;
  [...alert.querySelectorAll("button")].find((b) => b.textContent === "Try again").click();
  await settle();
  assert.ok(!box.querySelector("[role=alert] > .empty"));
});

test("an area with a page sheet waits for the sheet; offline, text and sheet both failing reject once and leave nothing unhandled", async () => {
  const was = globalThis.AREA_HASHES;
  globalThis.AREA_HASHES = { langs: ["en"], areas: { users: "s1234567" } };
  const appended = [];
  const head = document.head;
  const realAppend = head.append.bind(head);
  head.append = (link) => appended.push(link);
  const unhandled = [];
  const onUnhandled = (e) => unhandled.push(e);
  process.on("unhandledRejection", onUnhandled);
  try {
    // Online: the screen's promise stays pending until the sheet's load event.
    m.initI18n({ lang: "en", langs: ["en"], site: "", nonce: "" }, CORE, loader().fn);
    let done = false;
    const p = m.loadArea("users").then(() => (done = true));
    await settle();
    assert.equal(appended.length, 1);
    assert.equal(appended[0].getAttribute("href"), "/admin/css/users-s1234567.css");
    assert.equal(done, false, "not ready before the sheet has loaded");
    appended[0].dispatchEvent(new win.Event("load"));
    await p;
    assert.equal(done, true);
    // Offline: both fail, the area rejects once, and the second failure is not an unhandled rejection.
    m.initI18n({ lang: "en", langs: ["en"], site: "", nonce: "" }, CORE, loader(() => true).fn);
    const q = m.loadArea("users");
    await settle();
    appended[1].dispatchEvent(new win.Event("error"));
    await assert.rejects(q);
    await settle();
    assert.deepEqual(unhandled, []);
  } finally {
    process.off("unhandledRejection", onUnhandled);
    head.append = realAppend;
    globalThis.AREA_HASHES = was;
  }
});
