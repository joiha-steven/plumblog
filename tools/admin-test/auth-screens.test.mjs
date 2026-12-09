// The sign-in screens (web/admin/src/auth/screens.ts) in happy-dom: the language switch on all
// four kinds, sign-in handing a site with no owner yet over to setup, and the shared error text.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/setup" });
for (const k of ["document", "location", "Node", "HTMLElement", "addEventListener", "removeEventListener"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
let reloads = 0;
const moved = [];
Object.defineProperty(globalThis, "location", {
  value: { reload: () => reloads++, replace: (u) => moved.push(u), assign: (u) => moved.push(u), pathname: "/admin/setup", search: "" },
  configurable: true,
  writable: true,
});

const en = {};
{
  let section = "";
  for (const line of readFileSync(new URL("../../locales/en.toml", import.meta.url), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) en[`${section}.${kv[1]}`] = kv[2];
  }
}

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { mountAuth } from ${JSON.stringify(src("auth/screens.ts"))};
      export { message } from ${JSON.stringify(src("auth/fields.ts"))};
      export { initI18n } from ${JSON.stringify(src("i18n.ts"))};`,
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

const PARAMS = { site_id: "s", stretch_iterations: 600000, turnstile_site_key: null };
const mount = (kind, boot, params = PARAMS) => {
  m.initI18n({ nonce: "", site: "S", ...boot }, { messages: en, fallback: en });
  const root = document.createElement("div");
  const call = async (method, path) => (method === "GET" && path === "/api/auth/params" ? { ok: true, value: params } : { ok: false, error: { code: "network", status: 0 } });
  const api = { call, get: async () => ({ ok: false }), post: async () => ({ ok: false }) };
  m.mountAuth({ api, kind, root, site: "S", query: new URLSearchParams(), turnstile: undefined, passkey: false });
  return root;
};

for (const kind of ["signin", "setup", "invite", "reset"]) {
  // A menu, not a row of keys: seven keys pushed the form off a phone screen (audit 2026-12-09).
  test(`${kind}: the switch is one menu of every language, the current one chosen`, () => {
    const root = mount(kind, { lang: "vi", langs: ["en", "vi"] });
    const menu = root.querySelector(".auth-lang select");
    assert.ok(menu, "language menu");
    assert.equal(menu.getAttribute("aria-label"), en["admin.me.language"]);
    assert.deepEqual([...menu.options].map((o) => [o.value, o.lang]), [["en", "en"], ["vi", "vi"]]);
    assert.equal(menu.value, "vi");
  });
}

// Not on `change`: on Windows the arrow keys on a closed menu fire it at each step, a reload per step (WCAG 3.2.2).
test("stepping through the languages reloads nothing; Apply or Enter sets the cookie and reloads", () => {
  const root = mount("setup", { lang: "en", langs: ["en", "vi"] });
  const menu = root.querySelector(".auth-lang select");
  const apply = root.querySelector(".auth-lang button");
  const step = (v) => {
    menu.value = v;
    menu.dispatchEvent(new win.Event("change"));
  };
  assert.ok(apply.hidden, "nothing to apply on the current language");
  step("vi");
  step("en");
  step("vi");
  assert.equal(reloads, 0, "arrowing through the menu does not reload");
  assert.ok(!apply.hidden, "Apply shows once another language is picked");
  assert.equal(apply.textContent, en["admin.me.language_apply"]);
  apply.click();
  assert.equal(reloads, 1);
  assert.match(document.cookie, /pb_lang=vi/);
  menu.dispatchEvent(new win.KeyboardEvent("keydown", { key: "Enter" }));
  assert.equal(reloads, 2, "Enter applies too");
  step("en");
  assert.ok(apply.hidden, "back on the current language: nothing to apply");
  menu.dispatchEvent(new win.KeyboardEvent("keydown", { key: "Enter" }));
  assert.equal(reloads, 2, "Enter on the current language does nothing");
});

for (const kind of ["signin", "setup", "invite", "reset"]) {
  test(`${kind}: the version link sits right under the logo`, () => {
    const root = mount(kind, { lang: "en", langs: ["en"] });
    const a = root.querySelector(".auth-id .site-id > span + .ver");
    assert.ok(a, "the link follows the logo");
    assert.equal(a.getAttribute("href"), "https://github.com/joiha-steven/plumblog");
    assert.equal(a.getAttribute("rel"), "noopener");
    assert.equal(a.getAttribute("target"), "_blank");
    assert.equal(a.getAttribute("aria-label"), en["admin.nav.version"].replace("{version}", "dev"));
    assert.match(a.getAttribute("aria-label"), /^plumblog dev on GitHub$/);
  });
}

test("one language: no switch", () => {
  const root = mount("signin", { lang: "en", langs: ["en"] });
  assert.equal(root.querySelector(".auth-lang"), null);
});

// Each mount gets a new api object, so the params cache (keyed per api) never carries over.
const settle = () => new Promise((r) => setTimeout(r, 10));

test("sign-in on a site with no owner yet goes to setup", async () => {
  moved.length = 0;
  mount("signin", { lang: "en", langs: ["en", "vi"] }, { ...PARAMS, setup_required: true });
  await settle();
  assert.deepEqual(moved, ["/admin/setup"]);
});

test("sign-in stays when the site has an owner, or the Worker predates the field", async () => {
  moved.length = 0;
  mount("signin", { lang: "en", langs: ["en", "vi"] }, { ...PARAMS, setup_required: false });
  mount("signin", { lang: "en", langs: ["en", "vi"] }, PARAMS);
  await settle();
  assert.deepEqual(moved, []);
});

test("setup, invite and reset never move on setup_required", async () => {
  moved.length = 0;
  for (const kind of ["setup", "invite", "reset"]) mount(kind, { lang: "en", langs: ["en", "vi"] }, { ...PARAMS, setup_required: true });
  await settle();
  assert.deepEqual(moved, []);
});

test("a write limit on token create or passkey add reads as words, not 'answered in a way'", () => {
  m.initI18n({ nonce: "", site: "S" }, { messages: en, fallback: en });
  assert.equal(m.message({ code: "api.rate_limited", status: 429 }, true), en["admin.auth.err_rate_limited"]);
  assert.ok(en["admin.auth.err_rate_limited"] && en["admin.auth.err_daily_write_limit"]);
});

test("the write day's reset reads in the reader's local time from the server's resets_at, not 00:00 UTC", () => {
  m.initI18n({ nonce: "", site: "S" }, { messages: en, fallback: en });
  const tz = process.env.TZ;
  process.env.TZ = "Asia/Ho_Chi_Minh"; // UTC+7, the owner's zone
  try {
    const msg = m.message({ code: "api.daily_write_limit", status: 429, resets_at: Date.UTC(2026, 11, 2) }, false);
    assert.equal(msg, en["admin.auth.err_daily_write_limit"].replace("{time}", "7:00 AM"));
    assert.doesNotMatch(msg, /UTC|\{time\}/);
  } finally {
    if (tz === undefined) delete process.env.TZ;
    else process.env.TZ = tz;
  }
  // No reset time in the answer: the code, never a made-up time.
  assert.equal(m.message({ code: "api.daily_write_limit", status: 429 }, false), en["admin.state.error_hint"]);
});
