// The API tokens section of the account page (web/admin/src/auth/tokens.ts) in happy-dom with a
// fake Api: list, create (re-auth fields, body, secret shown once), scope limits, revoke, errors, offline.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/account" });
for (const k of ["document", "Node", "HTMLElement", "addEventListener", "removeEventListener"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
let online = true;
let copied;
let copyFails = false;
Object.defineProperty(globalThis, "navigator", {
  value: {
    get onLine() {
      return online;
    },
    clipboard: {
      writeText: async (s) => {
        if (copyFails) throw new Error("denied");
        copied = s;
      },
    },
  },
  configurable: true,
  writable: true,
});

// The real stretch is 600k PBKDF2 rounds; a constant keeps these tests fast (stretch.ts has its own tests).
Object.defineProperty(globalThis.crypto.subtle, "deriveBits", { value: async () => new Uint8Array(32).fill(7).buffer, configurable: true });

document.documentElement.lang = "en";
const en = {};
{
  let section = "";
  for (const line of readFileSync(new URL("../../locales/en.toml", import.meta.url), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) en[`${section}.${kv[1]}`] = kv[2].replace(/\\"/g, '"');
    // A plural: `key = { one = "...", other = "..." }`.
    const pl = /^(\w+) = \{ (.+) \}$/.exec(line);
    if (pl) for (const x of pl[2].matchAll(/(\w+) = "((?:[^"\\]|\\.)*)"/g)) en[`${section}.${pl[1]}.${x[1]}`] = x[2];
  }
}

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { mountTokens } from ${JSON.stringify(src("auth/tokens.ts"))};
      export { mountAccount } from ${JSON.stringify(src("auth/account.ts"))};
      export { versionLink } from ${JSON.stringify(src("seg.ts"))};
      export { startEarly } from ${JSON.stringify(src("early.ts"))};
      export { initI18n } from ${JSON.stringify(src("i18n.ts"))};
      export { loadExtra, closePop, followNetwork, offlineBanner } from ${JSON.stringify(src("ui.ts"))};`,
    resolveDir: new URL("tools/", root).pathname,
    loader: "ts",
  },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  nodePaths: [new URL("tools/node_modules", root).pathname],
});
const shut = (e) => e.hidden === true; // what an inline question stands in for is hidden while it is open
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
await m.loadExtra(); // the part that places an inline question, as after the first paint
m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en });

const settle = () => new Promise((r) => setTimeout(r, 10));
const DAY = 86_400_000;
const T = (id, name, scope, extra = {}) => ({ id, name, scope, created_at: Date.UTC(2026, 9, id), expires_at: null, revoked_at: null, ...extra });

/** A fake Api: `routes` answers by "METHOD path"; every call is recorded. */
function setup({ role = "owner", tokens = [T(1, "CI", "writer"), T(2, "Old", "read", { revoked_at: 5 })], routes = {} } = {}) {
  const calls = [];
  let rows = tokens;
  const call = async (method, path, body) => {
    calls.push({ method, path, body });
    const custom = routes[`${method} ${path}`];
    if (custom) return custom(body);
    if (path === "/api/auth/params") return { ok: true, value: { site_id: "S", stretch_iterations: 600000, turnstile_site_key: null } };
    if (method === "GET") return { ok: true, value: { tokens: rows } };
    if (method === "POST") {
      const made = T(9, body.name, body.scope, { expires_at: body.expires_at ? Number(body.expires_at) : null });
      rows = [...rows, made];
      return { ok: true, value: { ...made, token: "plb_SECRETSECRETSECRET" } };
    }
    rows = rows.filter((r) => `/api/auth/tokens/${r.id}` !== path);
    return { ok: true, value: undefined };
  };
  const el = m.mountTokens({ id: 1, login: "lan", slug: "lan", display_name: "Lan", bio: "", role }, { call });
  document.body.replaceChildren(el);
  return { el, calls };
}
const $ = (el, q) => el.querySelector(q);
const type = (input, v) => {
  input.value = v;
  input.dispatchEvent(new win.Event("input", { bubbles: true }));
};
const submitBare = (form) => form.dispatchEvent(new win.Event("submit", { bubbles: true, cancelable: true }));
/** Submits the form after confirming with a password, like a writer would. */
const submit = (form) => {
  const pw = $(form, "input[type=password]");
  if (pw && !pw.value) type(pw, "hunter2");
  submitBare(form);
};
const openForm = async (el) => {
  await settle();
  $(el, ".tok-add button").click();
  return $(el, "form.acct-panel");
};

test("lists live tokens with scope and expiry; revoked ones are left out", async () => {
  const { el } = setup();
  await settle();
  const rows = el.querySelectorAll(".tok");
  assert.equal(rows.length, 1);
  assert.match(rows[0].textContent, /CI/);
  assert.match(rows[0].textContent, /Writer/);
  assert.match(rows[0].textContent, /Never expires/);
});

test("an expired token says so", async () => {
  const { el } = setup({ tokens: [T(1, "Gone", "read", { expires_at: Date.now() - DAY })] });
  await settle();
  assert.match($(el, ".tok").textContent, /Expired/);
});

test("the one-hour token `blog media clean` mints is named for what it is, never Owner", async () => {
  const { el } = setup({ tokens: [T(1, "blog media clean", "media_clean", { expires_at: Date.now() + DAY / 24 })] });
  await settle();
  const scope = $(el, ".tok-scope").textContent;
  assert.equal(scope, en["admin.tokens.scope_media_clean"]);
  assert.notEqual(scope, en["admin.tokens.scope_owner"]);
});

test("no tokens: the empty state", async () => {
  const { el } = setup({ tokens: [] });
  await settle();
  assert.equal(el.querySelectorAll(".tok").length, 0);
  assert.ok($(el, ".empty"));
});

test("a failed load shows the error with a retry that loads again", async () => {
  let n = 0;
  const { el, calls } = setup({
    routes: { "GET /api/auth/tokens": async () => (n++ === 0 ? { ok: false, error: { code: "network", status: 0 } } : { ok: true, value: { tokens: [T(1, "CI", "read")] } }) },
  });
  await settle();
  assert.ok($(el, "[role=alert]"));
  $(el, "[role=alert] button").click();
  await settle();
  assert.equal(el.querySelectorAll(".tok").length, 1);
  assert.equal(calls.filter((c) => c.method === "GET").length, 2);
});

test("create sends the trimmed name, the scope and the expiry as a decimal ms string", async () => {
  const { el, calls } = setup();
  const form = await openForm(el);
  type($(form, "input[type=text]"), "  Agent  ");
  [...form.querySelectorAll(".seg button")].find((b) => b.textContent === "Read").click();
  $(form, "select").value = "30";
  $(form, "select").dispatchEvent(new win.Event("change", { bubbles: true }));
  const before = Date.now();
  submit(form);
  await settle();
  const post = calls.find((c) => c.method === "POST");
  assert.equal(post.path, "/api/auth/tokens");
  assert.deepEqual(Object.keys(post.body).sort(), ["current_password", "expires_at", "name", "scope"]);
  assert.ok(post.body.current_password && post.body.current_password !== "hunter2", "the stretch goes out, never the password");
  assert.equal(post.body.name, "Agent");
  assert.equal(post.body.scope, "read");
  assert.match(post.body.expires_at, /^\d+$/);
  assert.ok(Math.abs(Number(post.body.expires_at) - (before + 30 * DAY)) < 5000);
});

test("the default expiry is 90 days and there is no never option", async () => {
  const { el, calls } = setup();
  const form = await openForm(el);
  type($(form, "input[type=text]"), "Agent");
  submit(form);
  await settle();
  const at = Number(calls.find((c) => c.method === "POST").body.expires_at);
  assert.ok(Math.abs(at - (Date.now() + 90 * DAY)) < 5000, "90 days by default");
  assert.ok(![...form.querySelectorAll("#tok-exp option")].some((o) => /never/i.test(o.textContent)), "no never option");
});

test("In 1 year keeps a day of room under the Worker's 365-day cap, for a clock that has drifted ahead", async () => {
  const { el, calls } = setup();
  const form = await openForm(el);
  type($(form, "input[type=text]"), "Agent");
  $(form, "select").value = "365";
  $(form, "select").dispatchEvent(new win.Event("change", { bubbles: true }));
  submit(form);
  await settle();
  const at = Number(calls.find((c) => c.method === "POST").body.expires_at);
  assert.ok(at < Date.now() + 365 * DAY - 12 * 3600_000, "a day of room");
});

test("the date picker stops at a day the form itself accepts, whatever the time of day", async () => {
  const { el, calls } = setup();
  const form = await openForm(el);
  const date = $(form, "#tok-date");
  assert.ok(date.max, "the date picker has a max");
  type($(form, "input[type=text]"), "Agent");
  $(form, "select").value = "custom";
  $(form, "select").dispatchEvent(new win.Event("change", { bubbles: true }));
  type(date, date.max);
  submit(form);
  await settle();
  const post = calls.find((c) => c.method === "POST");
  assert.ok(post, "the picker's last day is sent, not refused by the form");
  assert.ok(Number(post.body.expires_at) < Date.now() + 365 * DAY, "inside the Worker's cap");
});

test("create asks to confirm it's you: password or passkey, and no request without a password", async () => {
  const { el, calls } = setup();
  const form = await openForm(el);
  assert.ok($(form, "input[type=password]"));
  assert.deepEqual([...form.querySelectorAll(".reauth .seg button")].map((b) => b.textContent), [en["admin.account.confirm_password"], en["admin.account.confirm_passkey"]]);
  type($(form, "input[type=text]"), "Agent");
  submitBare(form);
  await settle();
  assert.equal(calls.filter((c) => c.method === "POST").length, 0);
  assert.equal($(form, "input[type=password]").getAttribute("aria-invalid"), "true");
  assert.equal($(form, "[role=alert]").textContent, en["admin.account.err_password_empty"]);
});

test("create: a wrong password says so, marks the field and keeps the form and the name", async () => {
  const { el } = setup({ routes: { "POST /api/auth/tokens": async () => ({ ok: false, error: { code: "auth.invalid_credentials", status: 401 } }) } });
  const form = await openForm(el);
  type($(form, "input[type=text]"), "Agent");
  submit(form);
  await settle();
  assert.equal($(form, "[role=alert]").textContent, en["admin.account.err_wrong_password"]);
  assert.equal($(form, "input[type=password]").getAttribute("aria-invalid"), "true");
  assert.equal($(form, "input[type=text]").value, "Agent");
  assert.equal($(el, "input[readonly]"), null);
});

test("create: reauth_required, locked and turnstile_required use the passkey forms' messages", async () => {
  for (const [code, key] of [
    ["auth.reauth_required", "admin.account.err_reauth"],
    ["auth.locked", "admin.auth.err_locked"],
    ["auth.turnstile_required", "admin.auth.err_locked"],
  ]) {
    const { el } = setup({ routes: { "POST /api/auth/tokens": async () => ({ ok: false, error: { code, status: 403 } }) } });
    const form = await openForm(el);
    type($(form, "input[type=text]"), "Agent");
    submit(form);
    await settle();
    assert.equal($(form, "[role=alert]").textContent, en[key], code);
  }
});

test("the secret shows once, copies, and is gone after a re-render; the token joins the list", async () => {
  const { el } = setup();
  const form = await openForm(el);
  type($(form, "input[type=text]"), "Agent");
  submit(form);
  await settle();
  const secret = $(el, "input[readonly]");
  assert.equal(secret.value, "plb_SECRETSECRETSECRET");
  assert.match(el.textContent, new RegExp(en["admin.tokens.secret_once"]));
  assert.equal(el.querySelectorAll(".tok").length, 2);
  assert.ok(!$(el, ".tok").textContent.includes("plb_"), "list rows never hold the secret");
  [...el.querySelectorAll("button")].find((b) => b.textContent === en["admin.tokens.copy"]).click();
  await settle();
  assert.equal(copied, "plb_SECRETSECRETSECRET");
  // Leaving the page and coming back is a new mount: no secret.
  const again = setup();
  await settle();
  assert.equal($(again.el, "input[readonly]"), null);
  assert.ok(!again.el.innerHTML.includes("SECRETSECRET"));
});

test("a refused clipboard says to copy by hand", async () => {
  copyFails = true;
  const { el } = setup();
  const form = await openForm(el);
  type($(form, "input[type=text]"), "Agent");
  submit(form);
  await settle();
  [...el.querySelectorAll("button")].find((b) => b.textContent === en["admin.tokens.copy"]).click();
  await settle();
  copyFails = false;
  assert.match($(el, ".tok-secret [role=status]").textContent, new RegExp(en["admin.tokens.copy_failed"]));
});

test("an empty or 65-character name is named inline and nothing is sent", async () => {
  const { el, calls } = setup();
  const form = await openForm(el);
  submit(form);
  const input = $(form, "input[type=text]");
  assert.equal(input.getAttribute("aria-invalid"), "true");
  assert.ok($(form, "#" + input.getAttribute("aria-describedby").split(" ").pop()).textContent.includes(en["admin.tokens.err_name"]));
  type(input, "x".repeat(65));
  submit(form);
  assert.equal(calls.filter((c) => c.method === "POST").length, 0);
  assert.equal(input.getAttribute("aria-invalid"), "true");
});

test("a writer can pick read or writer, never owner; an owner can pick all three", async () => {
  const w = setup({ role: "writer" });
  const wf = await openForm(w.el);
  assert.deepEqual([...$(wf, ".field .seg").querySelectorAll("button")].map((b) => b.textContent), ["Read", "Writer"]);
  const o = setup({ role: "owner" });
  const of = await openForm(o.el);
  assert.deepEqual([...$(of, ".field .seg").querySelectorAll("button")].map((b) => b.textContent), ["Read", "Writer", "Owner"]);
});

test("create: the button is disabled while busy, and a refusal is said in plain words", async () => {
  let release;
  const { el } = setup({
    routes: { "POST /api/auth/tokens": () => new Promise((r) => (release = () => r({ ok: false, error: { code: "auth.forbidden", status: 403 } }))) },
  });
  const form = await openForm(el);
  type($(form, "input[type=text]"), "Agent");
  submit(form);
  await settle();
  assert.equal($(form, "button[type=submit]").disabled, true);
  release();
  await settle();
  assert.equal($(form, "button[type=submit]").disabled, false);
  assert.equal($(form, "[role=alert]").textContent, en["admin.tokens.err_scope"]);
  assert.equal($(el, "input[readonly]"), null);
});

test("create: D1's daily limit says the quota is used up and when it resets, not a bad response", async () => {
  const resets = Date.UTC(2026, 11, 2);
  const { el } = setup({
    routes: { "POST /api/auth/tokens": async () => ({ ok: false, error: { code: "store.daily_limit", status: 503, resets_at: resets } }) },
  });
  const form = await openForm(el);
  type($(form, "input[type=text]"), "Agent");
  submit(form);
  await settle();
  const time = new Date(resets).toLocaleTimeString("en", { hour: "numeric", minute: "2-digit" });
  assert.equal($(form, "[role=alert]").textContent, en["admin.state.daily_limit"].replace("{time}", time));
});

test("revoke asks first, names the token, then sends DELETE and removes the row", async () => {
  const { el, calls } = setup();
  await settle();
  $(el, ".tok button.danger").click();
  const pop = document.querySelector(".confirm");
  assert.ok(pop.textContent.includes("CI"));
  assert.equal(calls.some((c) => c.method === "DELETE"), false);
  pop.querySelector("button.danger").click();
  await settle();
  const del = calls.find((c) => c.method === "DELETE");
  assert.equal(del.path, "/api/auth/tokens/1");
  assert.equal(el.querySelectorAll(".tok").length, 0);
  assert.equal(document.querySelector(".pop, .confirm.inline"), null);
});

test("a failed revoke keeps the row and says why", async () => {
  const { el } = setup({ routes: { "DELETE /api/auth/tokens/1": async () => ({ ok: false, error: { code: "network", status: 0 } }) } });
  await settle();
  $(el, ".tok button.danger").click();
  const pop = document.querySelector(".confirm");
  pop.querySelector("button.danger").click();
  await settle();
  assert.equal(el.querySelectorAll(".tok").length, 1);
  assert.ok(pop.querySelector("[role=alert]").textContent.length > 0);
  assert.equal(pop.querySelector("button.danger").disabled, false);
  m.closePop(false);
});

test("offline: actions are disabled with a message, and come back online", async () => {
  online = false;
  const { el } = setup();
  await settle();
  assert.equal($(el, ".tok-add button").disabled, true);
  assert.equal($(el, ".tok button.danger").disabled, true);
  assert.ok(el.textContent.includes(en["admin.tokens.offline"]));
  online = true;
  win.dispatchEvent(new win.Event("online"));
  assert.equal($(el, ".tok-add button").disabled, false);
  assert.equal($(el, ".tok button.danger").disabled, false);
});

const make = async (el) => {
  const form = await openForm(el);
  type($(form, "input[type=text]"), "Agent");
  submit(form);
  await settle();
};

test("I've saved it: the secret leaves the page", async () => {
  const { el } = setup();
  await make(el);
  assert.ok(el.innerHTML.includes("SECRETSECRET"));
  [...el.querySelectorAll("button")].find((b) => b.textContent === en["admin.tokens.done"]).click();
  assert.equal($(el, "input[readonly]"), null);
  assert.ok(!el.innerHTML.includes("SECRETSECRET"));
  assert.equal(document.activeElement, $(el, ".tok-add > button"));
});

test("a network blip on the account page keeps the secret: only the banner follows", async () => {
  const { el } = setup();
  const main = document.createElement("main");
  main.append(el);
  document.body.replaceChildren(main);
  await make(el);
  let redrawn = 0;
  // What main.ts does on `offline` then `online` for the account screen.
  online = false;
  win.dispatchEvent(new win.Event("offline"));
  assert.equal(m.followNetwork(main, "account", true, () => redrawn++), undefined);
  assert.ok(main.firstElementChild.classList.contains("banner"));
  online = true;
  win.dispatchEvent(new win.Event("online"));
  m.followNetwork(main, "account", false, () => redrawn++);
  assert.equal(redrawn, 0);
  assert.equal(main.querySelector(".banner"), null);
  assert.equal($(el, "input[readonly]").value, "plb_SECRETSECRETSECRET");
  // Settings > People holds a half-filled question and a link shown once: the same.
  m.followNetwork(main, "people", true, () => redrawn++);
  m.followNetwork(main, "people", false, () => redrawn++);
  assert.equal(redrawn, 0);
  // Any other screen still redraws.
  m.followNetwork(main, "posts", true, () => redrawn++);
  assert.equal(redrawn, 1);
});

test("a section no longer on the page stops listening to the network", async () => {
  const { el } = setup();
  await settle();
  document.body.replaceChildren();
  online = false;
  win.dispatchEvent(new win.Event("offline"));
  // A detached section is not synced: its buttons keep their last state.
  assert.equal($(el, ".tok-add > button").disabled, false);
  online = true;
  win.dispatchEvent(new win.Event("online"));
});

test("revoking a token that is already gone says so and reloads the list", async () => {
  let gets = 0;
  const { el, calls } = setup({
    routes: {
      "DELETE /api/auth/tokens/1": async () => ({ ok: false, error: { code: "store.not_found", status: 404 } }),
      "GET /api/auth/tokens": async () => ({ ok: true, value: { tokens: gets++ === 0 ? [T(1, "CI", "writer")] : [] } }),
    },
  });
  await settle();
  $(el, ".tok button.danger").click();
  document.querySelector(".confirm button.danger").click();
  await settle();
  assert.equal(calls.filter((c) => c.method === "GET").length, 2);
  assert.equal(el.querySelectorAll(".tok").length, 0);
  m.closePop(false);
});

test("the account page shows tokens only once the passkeys above have settled, so nothing moves", async () => {
  let release;
  const passkeys = new Promise((r) => (release = r));
  const call = async (method, path) => {
    if (path === "/api/auth/passkey") return passkeys;
    if (path === "/api/auth/tokens") return { ok: true, value: { tokens: [T(1, "CI", "writer")] } };
    return { ok: false, error: { code: "network", status: 0 } };
  };
  const box = document.createElement("div");
  document.body.replaceChildren(box);
  m.mountAccount(box, { id: 1, login: "lan", slug: "lan", display_name: "Lan", bio: "", role: "owner" }, { call });
  await settle();
  const tokens = box.querySelector("[aria-labelledby=acct-tok]");
  assert.equal(tokens.hidden, true, "held back while the passkeys list may still change height");
  assert.equal(tokens.querySelectorAll(".tok").length, 1, "but already loaded");
  release({ ok: true, value: { passkeys: [] } });
  await settle();
  assert.equal(tokens.hidden, false);
});

test("lists started early at boot are read once, not fetched again", async () => {
  let gets = 0;
  const call = async (method, path) => {
    // The account page also reads the settings once (anonymity mode) and `me` once (the two-step state): not early lists.
    if (method === "GET" && path !== "/api/v1/settings" && path !== "/api/auth/me") gets++;
    if (path === "/api/auth/passkey") return { ok: true, value: { passkeys: [] } };
    if (path === "/api/auth/tokens") return { ok: true, value: { tokens: [T(1, "CI", "writer")] } };
    return { ok: false, error: { code: "network", status: 0 } };
  };
  const api = { call };
  m.startEarly(api, ["/api/auth/passkey", "/api/auth/tokens"]);
  assert.equal(gets, 2);
  const box = document.createElement("div");
  document.body.replaceChildren(box);
  m.mountAccount(box, { id: 1, login: "lan", slug: "lan", display_name: "Lan", bio: "", role: "owner" }, api);
  await settle();
  assert.equal(gets, 2, "the account page used the early answers");
  assert.equal(box.querySelectorAll(".tok").length, 1);
});

test("the account page has a language section when the admin speaks several languages, and none for one", async () => {
  const user = { id: 1, login: "lan", slug: "lan", display_name: "Lan", bio: "", role: "writer" };
  const draw = async () => {
    const box = document.createElement("div");
    document.body.replaceChildren(box);
    m.mountAccount(box, user, { call: async () => ({ ok: true, value: { passkeys: [], tokens: [] } }) });
    await settle();
    return box.querySelector("[aria-labelledby=acct-lang]");
  };
  assert.equal(await draw(), null, "one language: nothing to switch");
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en });
  try {
    const sec = await draw();
    assert.ok(sec, "a writer has it too");
    assert.equal(sec.querySelector("h2").textContent, en["admin.account.language"]);
    const menu = sec.querySelector("select");
    assert.equal(menu.options.length, 2);
    assert.equal(menu.selectedOptions[0].textContent, en["admin.lang.en"]);
    // Picking the other language sets the cookie and reloads (setLang); picking the current one does nothing.
    let reloads = 0;
    const had = Object.getOwnPropertyDescriptor(globalThis, "location");
    Object.defineProperty(globalThis, "location", { value: { reload: () => reloads++ }, configurable: true, writable: true });
    try {
      const pick = (v) => {
        menu.value = v;
        menu.dispatchEvent(new win.Event("change"));
      };
      pick("en");
      pick("vi");
      assert.equal(reloads, 0, "picking alone does not reload");
      sec.querySelector(".btn-row button").click();
      assert.equal(reloads, 1);
      assert.match(document.cookie, /pb_lang=vi/);
    } finally {
      if (had) Object.defineProperty(globalThis, "location", had);
      else delete globalThis.location;
    }
  } finally {
    m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en });
  }
});

test("the tokens section says a password or login change revokes every token", async () => {
  const { el } = setup();
  await settle();
  assert.ok(el.textContent.includes(en["admin.tokens.password_hint"]));
});

// --- Sessions: sign out the other sessions ---

/** The account page over a fake Api; `others` answers `POST /api/auth/logout/others`. */
async function account(others, role = "owner") {
  const calls = [];
  const call = async (method, path) => {
    calls.push(`${method} ${path}`);
    if (path === "/api/auth/passkey") return { ok: true, value: { passkeys: [] } };
    if (path === "/api/auth/tokens") return { ok: true, value: { tokens: [] } };
    if (path === "/api/auth/logout/others") return others();
    return { ok: false, error: { code: "network", status: 0 } };
  };
  const box = document.createElement("div");
  document.body.replaceChildren(box);
  m.mountAccount(box, { id: 1, login: "lan", slug: "lan", display_name: "Lan", bio: "", role }, { call });
  await settle();
  const btn = [...box.querySelectorAll("button")].find((b) => b.textContent === en["admin.account.sessions_signout"]);
  return { box, btn, calls };
}
const confirmEl = () => document.querySelector(".confirm.inline");
const confirmBtn = () => document.querySelector(".confirm.inline button.danger");
const toastText = () => document.querySelector(".toast")?.textContent;

test("sessions: the section sits between two-step and tokens, and nothing is sent before the confirm", async () => {
  const { box, btn, calls } = await account(async () => ({ ok: true, value: { ended: 2 } }));
  const heads = [...box.querySelectorAll("h2")].map((h) => h.textContent);
  assert.deepEqual(heads, [en["admin.account.you"], en["admin.account.passkeys"], en["admin.account.two_step"], en["admin.account.sessions"], en["admin.tokens.title"]]);
  btn.click();
  assert.ok(confirmBtn(), "a confirm opens");
  assert.ok(confirmEl().textContent.includes(en["admin.account.sessions_title"]));
  assert.ok(box.querySelector("section[aria-labelledby=acct-sessions]").contains(confirmEl()), "the confirm is inside the Sessions section, not a popover");
  assert.equal(document.querySelector(".pop"), null);
  assert.equal(shut(btn.parentElement), true, "it replaces the button row");
  assert.ok(!calls.includes("POST /api/auth/logout/others"));
});

test("sessions: Cancel and Escape write nothing, restore the button and give focus back", async () => {
  for (const how of ["cancel", "escape"]) {
    const { btn, calls } = await account(async () => ({ ok: true, value: { ended: 2 } }));
    btn.click();
    const cancel = [...confirmEl().querySelectorAll("button")].find((b) => b.textContent === en["admin.common.cancel"]);
    assert.equal(document.activeElement, cancel, "focus moves into the confirm");
    if (how === "cancel") cancel.click();
    else confirmEl().dispatchEvent(new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    assert.equal(confirmEl(), null, how);
    assert.equal(shut(btn.parentElement), false, how);
    assert.equal(document.activeElement, btn, `${how}: focus is back on the button`);
    assert.ok(!calls.includes("POST /api/auth/logout/others"), how);
  }
});

test("sessions: only an owner's confirm says it also forgets every known device", async () => {
  for (const [role, says] of [["owner", true], ["writer", false]]) {
    const { btn } = await account(async () => ({ ok: true, value: { ended: 0 } }), role);
    btn.click();
    assert.equal(confirmEl().textContent.includes(en["admin.account.sessions_owner_hint"]), says, role);
  }
});

test("sessions: confirming posts, then a toast counts the sessions ended (plural-aware)", async () => {
  for (const [ended, text] of [
    [3, "Signed out 3 other sessions."],
    [1, "Signed out 1 other session."],
  ]) {
    const { btn, calls } = await account(async () => ({ ok: true, value: { ended } }));
    btn.click();
    confirmBtn().click();
    await settle();
    assert.equal(calls.filter((c) => c === "POST /api/auth/logout/others").length, 1);
    assert.equal(toastText(), text);
    assert.equal(confirmEl(), null, "the confirm closes");
    assert.equal(shut(btn.parentElement), false);
  }
});

test("sessions: none to end says so", async () => {
  const { btn } = await account(async () => ({ ok: true, value: { ended: 0 } }));
  btn.click();
  confirmBtn().click();
  await settle();
  assert.equal(toastText(), en["admin.account.sessions_toast_none"]);
});

test("sessions: busy disables the buttons and a second click sends nothing more", async () => {
  let release;
  const { btn, calls } = await account(() => new Promise((r) => (release = () => r({ ok: true, value: { ended: 1 } }))));
  btn.click();
  const go = confirmBtn();
  go.click();
  assert.equal(go.disabled, true);
  go.click();
  release();
  await settle();
  assert.equal(calls.filter((c) => c === "POST /api/auth/logout/others").length, 1);
  assert.equal(confirmEl(), null);
});

test("sessions: a network failure keeps the confirm open with a plain message, and can be retried", async () => {
  let fail = true;
  const { btn, calls } = await account(async () => (fail ? { ok: false, error: { code: "network", status: 0 } } : { ok: true, value: { ended: 2 } }));
  btn.click();
  confirmBtn().click();
  await settle();
  assert.equal(confirmEl().querySelector(".auth-alert").textContent, en["admin.auth.err_network"]);
  assert.equal(confirmBtn().disabled, false);
  fail = false;
  confirmBtn().click();
  await settle();
  assert.equal(toastText(), "Signed out 2 other sessions.");
  assert.equal(calls.filter((c) => c === "POST /api/auth/logout/others").length, 2);
});

test("the version link names the project and carries the version in its label", () => {
  const a = m.versionLink();
  assert.equal(a.getAttribute("aria-label"), en["admin.nav.version"].replace("{version}", "dev"), "the filled text, not the bare key");
  assert.match(a.getAttribute("aria-label"), /^plumblog dev on GitHub$/);
  assert.equal(a.textContent, "dev");
  assert.equal(a.getAttribute("href"), "https://github.com/joiha-steven/plumblog");
  assert.equal(a.getAttribute("target"), "_blank");
  assert.equal(a.getAttribute("rel"), "noopener");
});

// --- Sign-out when the draft store does not load ---

test("sign-out stops with the sign-out message when the drafts chunk cannot load, and signs nobody out", async () => {
  // The same flow, built with the drafts module failing as a lazy chunk does offline or after a redeploy.
  const broken = await build({
    stdin: {
      contents: `export { signOutFlow } from ${JSON.stringify(src("auth/account.ts"))};
        export { loadExtra } from ${JSON.stringify(src("ui.ts"))};
        export { initI18n } from ${JSON.stringify(src("i18n.ts"))};`,
      resolveDir: new URL("tools/", root).pathname,
      loader: "ts",
    },
    bundle: true,
    write: false,
    format: "esm",
    logLevel: "silent",
    nodePaths: [new URL("tools/node_modules", root).pathname],
    plugins: [
      {
        name: "drafts-fail",
        setup(b) {
          b.onResolve({ filter: /editor\/drafts$/ }, () => ({ path: "drafts-fail", namespace: "fail" }));
          b.onLoad({ filter: /.*/, namespace: "fail" }, () => ({ contents: 'throw new Error("chunk load failed");', loader: "js" }));
        },
      },
    ],
  });
  const f = await import(`data:text/javascript;base64,${Buffer.from(broken.outputFiles[0].text).toString("base64")}`);
  await f.loadExtra();
  f.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en });
  document.querySelectorAll(".toast").forEach((e) => e.remove());
  const calls = [];
  const errors = [];
  const oldError = console.error;
  console.error = (...a) => errors.push(a);
  try {
    const anchor = document.createElement("button");
    document.body.append(anchor);
    f.signOutFlow({ anchor, api: { call: async (...a) => (calls.push(a), { ok: true, value: undefined }) }, me: { id: 1, login: "lan", slug: "lan", display_name: "Lan", bio: "", role: "writer" } });
    await settle();
  } finally {
    console.error = oldError;
  }
  assert.equal(toastText(), en["admin.account.err_signout"]);
  assert.deepEqual(calls, [], "the session is not ended while the draft count is unknown");
  assert.ok(errors.length >= 1, "the failure is logged");
});
