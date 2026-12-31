// The Users section of Settings (web/admin/src/users.ts) in happy-dom against a fake Api: people
// list, role/disable/enable/delete and invites, each asking for the password or a passkey first,
// the server's refusals in plain words, the link shown once, revoke, offline and paging.
import assert from "node:assert/strict";
import { helpProblems } from "./help-check.mjs";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/settings/users" });
for (const k of ["document", "Node", "HTMLElement", "addEventListener", "removeEventListener", "requestAnimationFrame"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
Object.defineProperty(globalThis, "location", { value: win.location, configurable: true, writable: true });
let copied;
Object.defineProperty(globalThis, "navigator", {
  value: { onLine: true, clipboard: { writeText: async (s) => void (copied = s) } },
  configurable: true,
  writable: true,
});
document.documentElement.lang = "en";
// The real stretch is 600k PBKDF2 rounds; a constant keeps these tests fast (stretch.ts has its own tests).
Object.defineProperty(globalThis.crypto.subtle, "deriveBits", { value: async () => new Uint8Array(32).fill(7).buffer, configurable: true });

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
const T = (k, vars = {}) => en[`admin.users.${k}`].replace(/\{(\w+)\}/g, (_, n) => vars[n]);

// The test passes all English text as core, so the area files (loadArea) have nothing to add.
const allLoaded = async () => ({ messages: {}, fallback: {} });

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { mountUsers } from ${JSON.stringify(src("users.ts"))};
      export { mountSettings } from ${JSON.stringify(src("settings.ts"))};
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
await m.loadExtra(); // the part that places an inline question, as after the first paint

const tick = () => new Promise((r) => setTimeout(r, 0));
const settle = async () => {
  for (let i = 0; i < 6; i++) await tick();
};
const DAY = 86_400_000;
const user = (id, login, name, role = "writer", extra = {}) => ({ id, login, slug: login, display_name: name, bio: "", role, disabled_at: null, created_at: Date.UTC(2026, 0, id), updated_at: 0, ...extra });
const USERS = () => [user(1, "lan", "Lan Nguy\u1ec5n", "owner"), user(2, "minh", "Minh Tr\u1ea7n"), user(3, "bao", "B\u1ea3o Ph\u1ea1m", "writer", { disabled_at: 5 })];
const invite = (id, role, expires_at) => ({ id, role, created_by: 1, created_at: Date.now() - DAY, expires_at });
// Newest first: the live writer invite is 2, the expired owner invite 1.
const INVITES = () => [invite(2, "writer", Date.now() + 3 * DAY), invite(1, "owner", Date.now() - DAY)];

const ME = { id: 1, login: "lan", slug: "lan", display_name: "Lan", bio: "", role: "owner" };

/** `refuse["METHOD /path"]` answers that call with an error, `boom[...]` makes it throw; `pages` serves users in pages of that size. */
function setup({ users = USERS(), invites: seeded = INVITES(), offline = false, refuse = {}, boom = {}, hold = false, pages } = {}) {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en }, allLoaded);
  m.closePop(false);
  let off = offline;
  let invites = seeded;
  const calls = [];
  let release;
  const gate = new Promise((r) => (release = r));
  const api = {
    call: async (method, path, body) => {
      calls.push({ method, path, body });
      const key = `${method} ${path}`;
      if (path === "/api/auth/params") return { ok: true, value: { site_id: "S", stretch_iterations: 600000, turnstile_site_key: null } };
      if (refuse[key]) return { ok: false, error: refuse[key] };
      if (boom[key]) throw new Error("boom");
      if (method !== "GET" && hold) await gate;
      let r;
      if ((r = /^GET \/api\/v1\/users(?:\?cursor=(\d+))?$/.exec(key))) {
        const from = Number(r[1] ?? 0);
        const size = pages ?? users.length;
        return { ok: true, value: { users: users.slice(from, from + size), next_cursor: from + size < users.length ? String(from + size) : null } };
      }
      if (key === "GET /api/v1/invites") return { ok: true, value: { invites } };
      if ((r = /^PUT \/api\/v1\/users\/(\d+)\/role$/.exec(key))) return { ok: true, value: { ...users.find((u) => u.id === Number(r[1])), role: body.role } };
      if ((r = /^PUT \/api\/v1\/users\/(\d+)\/disabled$/.exec(key))) return { ok: true, value: { ...users.find((u) => u.id === Number(r[1])), disabled_at: body.disabled ? 99 : null } };
      if ((r = /^DELETE \/api\/v1\/invites\/(\d+)$/.exec(key))) invites = invites.filter((i) => i.id !== Number(r[1]));
      if (method === "DELETE") return { ok: true, value: undefined };
      if (key === "POST /api/v1/invites") return { ok: true, value: { ...invite(9, body.role, body.expires_at ?? 0), code: "CODE-ABC_123" } };
      throw new Error(`unexpected ${key}`);
    },
  };
  // The page: its header (where "Invite someone" goes) above the section box.
  const page = document.createElement("div");
  const head = document.createElement("header");
  const box = document.createElement("div");
  page.append(head, box);
  document.body.append(page);
  m.mountUsers(box, api, { me: ME, offline: () => off, head });
  return {
    box: page,
    head,
    calls,
    release,
    api,
    refuse,
    /** What was sent, each with its proof checked and left out. */
    writes: () =>
      calls
        .filter((c) => c.method !== "GET")
        .map((c) => {
          if (c.path.startsWith("/api/v1/invites/")) return c;
          const { current_password, ...body } = c.body ?? {};
          assert.ok(current_password && current_password !== PW, `${c.method} ${c.path}: the stretched password goes out, never the typed one`);
          return { ...c, body };
        }),
    go: (v) => {
      off = v;
      win.dispatchEvent(new win.Event(v ? "offline" : "online"));
    },
  };
}
const $ = (el, s) => el.querySelector(s);
const row = (box, login) => [...box.querySelectorAll(".usr")].find((r) => $(r, ".usr-login").textContent === login);
const btn = (root, text) => [...root.querySelectorAll("button")].find((b) => b.textContent === text);
const pop = () => document.querySelector(".pop, .confirm.inline");
const choose = (select, v) => {
  select.value = v;
  select.dispatchEvent(new win.Event("change", { bubbles: true }));
};
const more = (box, login) => $(row(box, login), "[data-act=more]");
/** Opens the actions menu of a person and clicks one item (by its text). */
const act = (box, login, text) => {
  more(box, login).click();
  btn(document.querySelector(".pop"), text).click();
};
/** Picks a role through the menu: Change role, pick, Save; the question that follows is open then. */
const chooseRole = (box, login, v) => {
  act(box, login, T("change_role"));
  const select = $(document.querySelector(".pop"), "select");
  select.value = v;
  btn(document.querySelector(".pop"), T("role_save")).click();
};
const PW = "hunter2";
/** Types the password into an open question (or the invite form) and submits it. */
const confirm = (form = pop(), pw = PW) => {
  const input = $(form, "input[type=password]");
  input.value = pw;
  form.dispatchEvent(new win.Event("submit", { bubbles: true, cancelable: true }));
};
const alertOf = (form) => $(form, ".auth-alert").textContent;
const ready = async (o) => {
  const s = setup(o);
  await settle();
  return s;
};

test("lists people with login, role badge, disabled badge and joined date; the signed-in one is marked you", async () => {
  const { box } = await ready();
  assert.equal(box.querySelectorAll(".usr").length, 3);
  const lan = row(box, "lan");
  assert.match($(lan, ".pk-name").textContent, /Lan Nguy\u1ec5n/);
  assert.deepEqual([...lan.querySelectorAll(".usr-badges .usr-tag")].map((e) => e.textContent), [T("role_owner"), T("you")]);
  assert.equal($(row(box, "minh"), ".usr-badges").textContent, T("role_writer"));
  assert.equal($(row(box, "bao"), ".usr-badges").textContent, T("role_writer") + T("state_disabled"));
  assert.match(lan.textContent, /2026/);
  for (const login of ["minh", "bao"]) {
    const r = row(box, login);
    assert.equal(r.querySelectorAll("button, select").length, 1, "one actions button, nothing else");
    assert.equal($(r, "button").getAttribute("aria-label"), T("actions_for", { name: $(r, ".pk-name").textContent }));
  }
});

test("the menu holds Change role, Disable (Enable when disabled) and Delete, Delete last", async () => {
  const { box } = await ready();
  more(box, "minh").click();
  const items = () => [...document.querySelectorAll(".pop .menu-item")].map((b) => b.textContent);
  assert.deepEqual(items(), [T("change_role"), T("disable"), T("delete")]);
  assert.ok(document.querySelector(".pop .menu-item:last-child").classList.contains("usr-del"));
  m.closePop(false);
  more(box, "bao").click();
  assert.deepEqual(items(), [T("change_role"), T("enable"), T("delete")]);
});

test("keyboard: the menu opens on the button, arrows move between items, Escape closes and focus returns", async () => {
  const { box } = await ready();
  const b = more(box, "minh");
  b.click();
  assert.equal(b.getAttribute("aria-expanded"), "true");
  const items = [...document.querySelectorAll(".pop .menu-item")];
  assert.equal(document.activeElement, items[0]);
  items[0].dispatchEvent(new win.KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
  assert.equal(document.activeElement, items[1]);
  items[1].dispatchEvent(new win.KeyboardEvent("keydown", { key: "ArrowUp", bubbles: true }));
  assert.equal(document.activeElement, items[0]);
  document.dispatchEvent(new win.KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  assert.equal(document.querySelector(".pop"), null);
  assert.equal(document.activeElement, b);
  assert.equal(b.getAttribute("aria-expanded"), "false");
});

test("a role change sends PUT and updates the row; promoting leaves invites alone", async () => {
  const s = await ready();
  chooseRole(s.box, "minh", "owner");
  assert.match(pop().textContent, new RegExp(T("role_title", { name: "Minh Tr\u1ea7n", role: T("role_owner") }).replace("?", "\\?")));
  assert.equal(s.writes().length, 0, "nothing goes out before the proof");
  confirm();
  await settle();
  assert.deepEqual(s.writes(), [{ method: "PUT", path: "/api/v1/users/2/role", body: { role: "owner" } }]);
  assert.equal($(row(s.box, "minh"), ".usr-badges").textContent, T("role_owner"));
  assert.equal(pop(), null, "the question closed");
  assert.equal(document.activeElement, more(s.box, "minh"), "focus is back on the button");
  assert.equal(s.calls.filter((c) => c.path === "/api/v1/invites").length, 1);
});

test("demoting an owner reloads the invites list (the server drops their unused invites)", async () => {
  const users = [user(1, "lan", "Lan", "owner"), user(2, "minh", "Minh", "owner")];
  const s = await ready({ users });
  chooseRole(s.box, "minh", "writer");
  confirm();
  await settle();
  assert.equal(s.writes()[0].path, "/api/v1/users/2/role");
  assert.equal(s.calls.filter((c) => c.path === "/api/v1/invites").length, 2);
});

test("row structure the People CSS depends on: the meta is login, joined; badges and the button are in the row", async () => {
  const { box } = await ready();
  const minh = row(box, "minh");
  const meta = [...$(minh, ".pk-meta").children];
  assert.equal(meta.length, 2, "two direct items, each a nowrap unit with its own separator");
  assert.ok(meta[0].classList.contains("usr-login"), "the login item may wrap (a login can be 64 characters)");
  assert.equal($(minh, "[data-act=more]").parentElement, minh, "the button is a direct child: an inline question lands under the row");
});

test("your own row: the role and You pills and the hint, no button or select at all", async () => {
  const users = [user(1, "lan", "Lan", "owner"), user(2, "minh", "Minh", "owner")];
  const s = await ready({ users });
  const lan = row(s.box, "lan");
  assert.equal(lan.querySelectorAll("button, select").length, 0);
  assert.deepEqual([...lan.querySelectorAll(".usr-badges .usr-tag")].map((e) => e.textContent), [T("role_owner"), T("you")]);
  assert.equal($(lan, ".usr-self").textContent, T("self_hint"));
  assert.equal($(row(s.box, "minh"), ".usr-self"), null);
  s.go(true);
  s.go(false);
  assert.equal(lan.querySelectorAll("button, select").length, 0, "still none after the network came back");
});

test("disable asks first and names the person; then sends PUT and the row turns disabled", async () => {
  const s = await ready();
  act(s.box, "minh", T("disable"));
  assert.match(pop().textContent, new RegExp("Minh Tr\u1ea7n"));
  assert.equal(s.writes().length, 0);
  assert.ok(btn(pop(), T("disable_submit")));
  confirm();
  await settle();
  assert.deepEqual(s.writes(), [{ method: "PUT", path: "/api/v1/users/2/disabled", body: { disabled: true } }]);
  assert.match($(row(s.box, "minh"), ".usr-badges").textContent, new RegExp(T("state_disabled")));
  assert.equal(pop(), null);
});

test("enabling gives access back, so it asks for proof too", async () => {
  const s = await ready();
  act(s.box, "bao", T("enable"));
  assert.match(pop().textContent, new RegExp(T("enable_hint")));
  assert.equal(s.writes().length, 0);
  confirm();
  await settle();
  assert.deepEqual(s.writes(), [{ method: "PUT", path: "/api/v1/users/3/disabled", body: { disabled: false } }]);
  assert.equal($(row(s.box, "bao"), ".usr-badges").textContent, T("role_writer"), "the Disabled badge is gone");
});

test("delete asks first, sends DELETE and removes the row", async () => {
  const s = await ready();
  act(s.box, "minh", T("delete"));
  assert.match(pop().textContent, new RegExp("Minh Tr\u1ea7n"));
  assert.equal(s.writes().length, 0);
  assert.ok(btn(pop(), T("delete_submit")));
  confirm();
  await settle();
  assert.deepEqual(s.writes(), [{ method: "DELETE", path: "/api/v1/users/2", body: {} }]);
  assert.equal(row(s.box, "minh"), undefined);
  assert.equal(s.box.querySelectorAll(".usr").length, 2);
});

test("cancelling the confirm sends nothing", async () => {
  const s = await ready();
  act(s.box, "minh", T("delete"));
  btn(pop(), en["admin.common.cancel"]).click();
  await settle();
  assert.equal(s.writes().length, 0);
  assert.ok(row(s.box, "minh"));
});

test("the last owner refusal is said in plain words and the row is unchanged", async () => {
  // Another owner who became the last active one meanwhile (you were demoted elsewhere).
  const users = [user(1, "lan", "Lan", "owner"), user(2, "minh", "Minh", "owner")];
  const refuse = { "PUT /api/v1/users/2/role": { code: "user.last_owner", status: 409 }, "DELETE /api/v1/users/2": { code: "user.last_owner", status: 409 } };
  const s = await ready({ users, refuse });
  chooseRole(s.box, "minh", "writer");
  confirm();
  await settle();
  assert.equal(alertOf(pop()), T("err_last_owner"));
  assert.equal($(row(s.box, "minh"), ".usr-badges").textContent, T("role_owner"), "the row is unchanged");
  btn(pop(), en["admin.common.cancel"]).click();
  act(s.box, "minh", T("delete"));
  confirm();
  await settle();
  assert.equal(alertOf(pop()), T("err_last_owner"));
  assert.ok(row(s.box, "minh"));
  btn(pop(), en["admin.common.cancel"]).click();
  assert.equal(pop(), null);
});

test("deleting someone who still has posts says so, and keeps the row", async () => {
  const s = await ready({ refuse: { "DELETE /api/v1/users/2": { code: "store.conflict", status: 409 } } });
  act(s.box, "minh", T("delete"));
  confirm();
  await settle();
  assert.equal(alertOf(pop()), T("err_has_posts"));
  assert.ok(row(s.box, "minh"));
});

test("a person who is already gone: 404 says so and reloads the list", async () => {
  const s = await ready({ refuse: { "PUT /api/v1/users/2/disabled": { code: "user.not_found", status: 404 } } });
  act(s.box, "minh", T("disable"));
  confirm();
  await settle();
  assert.equal(pop(), null, "there is nobody left to ask about");
  assert.equal($(s.box, "[role=alert]").textContent, T("err_gone"));
  assert.equal(s.calls.filter((c) => c.method === "GET" && c.path.startsWith("/api/v1/users")).length, 2);
});

test("403 and a lost connection get their own messages", async () => {
  const s = await ready({ refuse: { "PUT /api/v1/users/2/role": { code: "auth.forbidden", status: 403 }, "DELETE /api/v1/users/2": { code: "network", status: 0 } } });
  chooseRole(s.box, "minh", "owner");
  confirm();
  await settle();
  assert.equal(alertOf(pop()), T("err_forbidden"));
  assert.equal($(row(s.box, "minh"), ".usr-badges").textContent, T("role_writer"));
  btn(pop(), en["admin.common.cancel"]).click();
  act(s.box, "minh", T("delete"));
  confirm();
  await settle();
  assert.equal(alertOf(pop()), T("err_network"));
});

test("while a change is in flight the buttons are off; the confirm button says it is busy", async () => {
  const s = await ready({ hold: true });
  act(s.box, "minh", T("delete"));
  const go = btn(pop(), T("delete_submit"));
  confirm();
  await settle();
  assert.equal(go.disabled, true);
  assert.equal(go.textContent, T("delete_busy"));
  assert.equal(more(s.box, "bao").disabled, true);
  confirm();
  assert.equal(s.writes().length, 1, "a second click sends nothing");
  s.release();
  await settle();
  assert.equal(more(s.box, "bao").disabled, false);
});

test("an invite is created with the role and an expiry in UTC ms; the link shows once", async () => {
  const s = await ready();
  btn(s.box, T("inv_add")).click();
  const form = $(s.box, "form");
  [...form.querySelectorAll(".seg button")].find((b) => b.textContent === T("role_writer")).click();
  const exp = $(form, "select");
  assert.equal(exp.value, "7", "7 days by default");
  assert.deepEqual([...exp.options].map((o) => o.textContent), [T("inv_exp_1"), T("inv_exp_7"), T("inv_exp_30")]);
  const before = Date.now();
  confirm(form);
  await settle();
  const post = s.writes()[0];
  assert.equal(post.path, "/api/v1/invites");
  assert.equal(post.body.role, "writer");
  assert.equal(typeof post.body.expires_at, "number");
  assert.ok(Math.abs(post.body.expires_at - (before + 7 * DAY)) < 120_000);
  const link = $(s.box, "input[readonly]");
  assert.equal(link.value, "http://localhost/admin/invite?code=CODE-ABC_123");
  assert.match(s.box.textContent, new RegExp(T("link_once")));
  btn(s.box, T("copy")).click();
  await settle();
  assert.equal(copied, link.value);
  assert.equal(s.calls.filter((c) => c.path === "/api/v1/invites" && c.method === "GET").length, 2, "the list reloads with the new invite");
  const again = await ready();
  assert.equal($(again.box, "input[readonly]"), null);
  assert.ok(!again.box.innerHTML.includes("CODE-ABC"));
  btn(s.box, T("done")).click();
  assert.equal($(s.box, "input[readonly]"), null);
});

test("Invite someone is in the page header; its form opens under the People heading, above the list", async () => {
  const s = await ready();
  const add = btn(s.head, T("inv_add"));
  assert.ok(add.classList.contains("primary"));
  assert.equal(add.getAttribute("aria-label"), T("inv_add"), "named while its label folds away on phones");
  add.click();
  const form = $(s.box, "form");
  const people = $(s.box, "section[aria-labelledby=usr-h]");
  assert.ok(people.contains(form));
  assert.ok(form.compareDocumentPosition($(people, ".pk-list")) & win.Node.DOCUMENT_POSITION_FOLLOWING);
  assert.equal(add.getAttribute("aria-expanded"), "true");
  btn(form, en["admin.common.cancel"]).click();
  assert.equal($(s.box, "form"), null);
  assert.equal(document.activeElement, add);
});

test("an owner invite shows a warning; a writer invite does not; 30 days stays inside the server's limit", async () => {
  const s = await ready();
  btn(s.box, T("inv_add")).click();
  const form = $(s.box, "form");
  const warn = () => !!$(form, ".inv-warn") && !$(form, ".inv-warn").hidden;
  assert.equal(warn(), false);
  [...form.querySelectorAll(".seg button")].find((b) => b.textContent === T("role_owner")).click();
  assert.equal(warn(), true);
  assert.match($(form, ".inv-warn").textContent, new RegExp(T("inv_owner_warning")));
  choose($(form, "select"), "30");
  const before = Date.now();
  confirm(form);
  await settle();
  const post = s.writes()[0];
  assert.equal(post.body.role, "owner");
  assert.ok(post.body.expires_at > before + 29 * DAY && post.body.expires_at < before + 30 * DAY);
});

test("pending invites show role and dates; an expired one is marked", async () => {
  const { box } = await ready();
  const rows = box.querySelectorAll(".inv");
  assert.equal(rows.length, 2);
  assert.doesNotMatch(rows[0].textContent, new RegExp(T("inv_expired_chip")));
  assert.match(rows[1].textContent, new RegExp(T("inv_expired_chip")));
  assert.match(rows[1].textContent, new RegExp(T("role_owner")));
});

test("revoking an invite asks first, then sends DELETE and drops it", async () => {
  const s = await ready();
  btn(s.box.querySelectorAll(".inv")[0], T("inv_revoke")).click();
  assert.equal(s.writes().length, 0);
  btn(pop(), T("inv_revoke_submit")).click();
  await settle();
  assert.deepEqual(s.writes(), [{ method: "DELETE", path: "/api/v1/invites/2", body: undefined }]);
  assert.equal(s.box.querySelectorAll(".inv").length, 1);
});

test("a revoke that finds the invite gone says so and reloads", async () => {
  const s = await ready({ refuse: { "DELETE /api/v1/invites/2": { code: "store.not_found", status: 404 } } });
  btn(s.box.querySelectorAll(".inv")[0], T("inv_revoke")).click();
  btn(pop(), T("inv_revoke_submit")).click();
  await settle();
  assert.equal($(s.box, "[role=alert]").textContent, T("inv_err_gone"));
  assert.equal(s.calls.filter((c) => c.method === "GET" && c.path === "/api/v1/invites").length, 2);
});

test("empty states: only you, and no invitations", async () => {
  const { box } = await ready({ users: [user(1, "lan", "Lan", "owner")], invites: [] });
  assert.equal(box.querySelectorAll(".usr").length, 1);
  assert.match(box.textContent, new RegExp(T("empty")));
  assert.match(box.textContent, new RegExp(T("inv_empty")));
});

test("a failed load shows a retry that loads again", async () => {
  const s = await ready({ refuse: { "GET /api/v1/users": { code: "internal", status: 500 } } });
  assert.ok($(s.box, "[role=alert]"));
  assert.equal(s.box.querySelectorAll(".usr").length, 0);
  assert.equal(s.box.querySelectorAll(".inv").length, 2, "the invitations load on their own");
});

test("offline: the list stays, every action is off with the reason shown, and it follows the network", async () => {
  const s = await ready({ offline: true });
  const acts = () => [...s.box.querySelectorAll(".usr button, .inv button")].concat(btn(s.head, T("inv_add")) ?? []);
  assert.ok(acts().length >= 4);
  assert.ok(acts().every((b) => b.disabled));
  const shown = () => [...s.box.querySelectorAll("p")].some((p) => !p.hidden && p.textContent === T("offline"));
  assert.equal(shown(), true);
  s.go(false);
  assert.ok(acts().every((b) => !b.disabled));
  assert.equal(shown(), false);
});

test("back online: a list that could not load is asked for again, and one on screen is not", async () => {
  const lost = { code: "network", status: 0 };
  const refuse = { "GET /api/v1/users": lost, "GET /api/v1/invites": lost };
  const s = await ready({ offline: true, refuse });
  assert.equal(s.box.querySelectorAll("[role=alert] .empty").length, 2);
  for (const k of Object.keys(refuse)) delete s.refuse[k];
  s.go(false);
  await settle();
  assert.equal(s.box.querySelectorAll("[role=alert] .empty").length, 0);
  assert.ok(row(s.box, "lan"));
  const reads = s.calls.length;
  s.go(true);
  s.go(false);
  await settle();
  assert.equal(s.calls.length, reads);
});

test("more people load on request with the cursor, and the button goes when there are no more", async () => {
  const users = Array.from({ length: 5 }, (_, i) => user(i + 1, `u${i + 1}`, `U ${i + 1}`, i === 0 ? "owner" : "writer"));
  const s = await ready({ users, pages: 2 });
  assert.equal(s.box.querySelectorAll(".usr").length, 2);
  btn(s.box, T("more")).click();
  await settle();
  assert.equal(s.box.querySelectorAll(".usr").length, 4);
  assert.ok(s.calls.some((c) => c.path === "/api/v1/users?cursor=2"));
  btn(s.box, T("more")).click();
  await settle();
  assert.equal(s.box.querySelectorAll(".usr").length, 5);
  assert.equal(btn(s.box, T("more")), undefined);
});

test("more people, loaded or refused, leave an open question and what was typed alone", async () => {
  const users = Array.from({ length: 5 }, (_, i) => user(i + 1, `u${i + 1}`, `U ${i + 1}`, i === 0 ? "owner" : "writer"));
  const s = await ready({ users, pages: 2 });
  act(s.box, "u2", T("disable"));
  const form = pop();
  $(form, "input[type=password]").value = PW;
  const kept = (n) => {
    assert.ok(form.isConnected, "still open");
    assert.equal($(form, "input[type=password]").value, PW);
    assert.equal(s.box.querySelectorAll(".usr").length, n);
  };
  s.refuse["GET /api/v1/users?cursor=2"] = { code: "network", status: 0 };
  btn(s.box, T("more")).click();
  await settle();
  kept(2);
  delete s.refuse["GET /api/v1/users?cursor=2"];
  btn(s.box, T("more")).click();
  await settle();
  kept(4);
  confirm(form);
  await settle();
  assert.match($(row(s.box, "u2"), ".usr-badges").textContent, new RegExp(T("state_disabled")));
});

test("a refused invitation frees the rest of the page; Cancel gives focus back to the row's button", async () => {
  const s = await ready();
  s.refuse[KEY.invite] = { code: "auth.invalid_credentials", status: 401 };
  confirm(ASKS.invite(s));
  await settle();
  assert.equal(more(s.box, "minh").disabled, false);
  assert.equal(btn(s.head, T("inv_add")).disabled, false);
  const form = ASKS.disable(s);
  btn(form, en["admin.common.cancel"]).click();
  assert.ok(!form.isConnected);
  assert.equal(document.activeElement, more(s.box, "minh"));
});

test("only the questions that take something away look dangerous; after a delete focus is on the heading", async () => {
  const s = await ready();
  for (const [name, danger] of [["role", false], ["enable", false], ["disable", true], ["delete", true]]) {
    const submit = $(ASKS[name](s), "button[type=submit]");
    assert.equal(submit.classList.contains("danger"), danger, name);
    assert.equal(submit.classList.contains("primary"), !danger, name);
    m.closePop(false);
  }
  confirm(ASKS.delete(s));
  await settle();
  assert.equal(row(s.box, "minh"), undefined);
  assert.equal(document.activeElement, $(s.box, "#usr-h"));
});

test("Settings lists People for an owner at /admin/settings/users and draws it", async () => {
  const s = setup();
  const box = document.createElement("div");
  document.body.append(box);
  const head = document.createElement("header");
  m.mountSettings(box, s.api, { role: "owner", me: ME, section: "users", offline: () => false, head });
  await settle();
  await settle();
  assert.equal($(box, ".subnav a[aria-current=page]").textContent, en["admin.settings.users"]);
  assert.equal($(box, ".subnav a[aria-current=page]").getAttribute("href"), "/admin/settings/users");
  assert.ok(box.querySelectorAll(".usr").length === 3);
  assert.ok(btn(head, T("inv_add")), "Invite someone is in the page header");
});

test("help: the invite form's role and expiry are described and say more than a hint would", async () => {
  const s = await ready();
  btn(s.head, T("inv_add")).click();
  const form = $(s.box, "form");
  // The proof below them is the shared form (auth/reauth.ts), the same everywhere it is asked.
  const fields = [...form.querySelectorAll(".field.half")];
  assert.equal(fields.length, 2);
  for (const f of fields) assert.deepEqual(helpProblems(f), []);
  assert.equal(form.querySelectorAll("button.help-btn").length, 2);
  assert.equal($(form, "#inv-exp").getAttribute("aria-describedby"), "inv-exp-help");
});

test("a people list whose read throws shows the failure with Try again, never loading rows for good", async () => {
  const errs = console.error;
  console.error = () => undefined;
  try {
    const { box } = await ready({ boom: { "GET /api/v1/users": true } });
    assert.equal(box.querySelectorAll(".skel, [aria-busy]").length, 0, "no skeleton left");
    assert.ok($(box, "[role=alert]"), "the failure is shown");
    assert.ok(btn(box, en["admin.state.retry"]), "with a way to retry");
  } finally {
    console.error = errs;
  }
});

test("a confirmed delete whose call throws says so in the question, which is free to try again", async () => {
  const errs = console.error;
  console.error = () => undefined;
  try {
    const s = await ready({ boom: { "DELETE /api/v1/users/2": true } });
    act(s.box, "minh", T("delete"));
    await settle();
    confirm();
    await settle();
    assert.equal(alertOf(pop()), en["admin.auth.err_bad_response"]);
    assert.equal(btn(pop(), T("delete_submit")).disabled, false, "not left busy");
    assert.ok(row(s.box, "minh"), "the person is still listed");
  } finally {
    console.error = errs;
  }
});

test("Change role: Cancel sends nothing; keeping the same role sends nothing", async () => {
  const s = await ready();
  act(s.box, "minh", T("change_role"));
  btn(document.querySelector(".pop"), en["admin.common.cancel"]).click();
  assert.equal(document.querySelector(".pop"), null);
  chooseRole(s.box, "minh", "writer");
  await settle();
  assert.equal(s.writes().length, 0);
  assert.equal(document.activeElement, more(s.box, "minh"), "focus back on the actions button");
});

/** Every write that asks: opens it, and gives the open form back. */
const ASKS = {
  invite: (s) => {
    btn(s.head, T("inv_add")).click();
    const form = $(s.box, ".usr-add form");
    [...form.querySelectorAll(".seg button")].find((b) => b.textContent === T("role_owner")).click();
    choose($(form, "select"), "30");
    return form;
  },
  role: (s) => (chooseRole(s.box, "minh", "owner"), pop()),
  disable: (s) => (act(s.box, "minh", T("disable")), pop()),
  enable: (s) => (act(s.box, "bao", T("enable")), pop()),
  delete: (s) => (act(s.box, "minh", T("delete")), pop()),
};
const KEY = { invite: "POST /api/v1/invites", role: "PUT /api/v1/users/2/role", disable: "PUT /api/v1/users/2/disabled", enable: "PUT /api/v1/users/3/disabled", delete: "DELETE /api/v1/users/2" };

for (const [name, open] of Object.entries(ASKS)) {
  test(`${name}: no password sends nothing; a wrong one and a lost connection keep the form and its choices, and the next try goes through`, async () => {
    const s = await ready();
    const form = open(s);
    confirm(form, "");
    await settle();
    assert.equal(alertOf(form), en["admin.account.err_password_empty"]);
    assert.equal(s.writes().length, 0);
    for (const [error, said] of [
      [{ code: "auth.invalid_credentials", status: 401 }, en["admin.account.err_wrong_password"]],
      [{ code: "network", status: 0 }, T("err_network")],
      [{ code: "auth.locked", status: 429 }, en["admin.auth.err_locked"]],
      [{ code: "auth.turnstile_required", status: 429 }, en["admin.auth.err_locked"]],
      [{ code: "auth.reauth_required", status: 403 }, en["admin.account.err_reauth"]],
    ]) {
      s.refuse[KEY[name]] = error;
      confirm(form);
      await settle();
      assert.equal(alertOf(form), said, error.code);
      assert.ok(form.isConnected, "still open");
      assert.equal($(form, "input[type=password]").value, PW, "what was typed is kept");
    }
    delete s.refuse[KEY[name]];
    // Offline: nothing leaves the browser.
    const sent = s.writes().length;
    s.go(true);
    confirm(form);
    await settle();
    assert.equal(alertOf(form), T("err_network"));
    assert.equal(s.writes().length, sent);
    s.go(false);
    await settle();
    assert.ok(form.isConnected, "coming back keeps the form");
    assert.equal($(form, "input[type=password]").value, PW);
    confirm(form);
    await settle();
    assert.ok(!form.isConnected, "done, so the form is gone");
    const last = s.writes().at(-1);
    assert.equal(`${last.method} ${last.path}`, KEY[name]);
    if (name === "invite") {
      assert.equal(last.body.role, "owner");
      assert.ok(last.body.expires_at > Date.now() + 29 * DAY, "30 days, as chosen before the refusals");
    } else assert.deepEqual(last.body, { role: { role: "owner" }, disable: { disabled: true }, enable: { disabled: false }, delete: {} }[name]);
  });
}

test("the passkey choice is offered; a browser without passkeys says so plainly and sends nothing", async () => {
  const s = await ready();
  const form = ASKS.role(s);
  const [password, passkey] = form.querySelectorAll(".reauth .seg button");
  assert.deepEqual([password.textContent, passkey.textContent], [en["admin.account.confirm_password"], en["admin.account.confirm_passkey"]]);
  passkey.click();
  form.dispatchEvent(new win.Event("submit", { bubbles: true, cancelable: true }));
  await settle();
  // happy-dom has no passkeys: the refusal is plain, and nothing was sent.
  assert.ok(alertOf(form).length > 0 && !/unsupported|\{/.test(alertOf(form)), alertOf(form));
  assert.equal(s.writes().length, 0);
  assert.ok(form.isConnected);
});

test("a change that had already landed (204, no body) still updates the row", async () => {
  const s = await ready();
  const call = s.api.call;
  s.api.call = async (method, path, body) => {
    const r = await call(method, path, body);
    return method === "PUT" ? { ok: true, value: undefined } : r;
  };
  confirm(ASKS.role(s));
  await settle();
  assert.equal($(row(s.box, "minh"), ".usr-badges").textContent, T("role_owner"));
  confirm(ASKS.disable(s));
  await settle();
  assert.match($(row(s.box, "minh"), ".usr-badges").textContent, new RegExp(T("state_disabled")));
});

test("revoking an invitation only takes access away: no proof is asked", async () => {
  const s = await ready();
  $(s.box, ".inv [data-act=revoke]").click();
  assert.equal($(pop(), "input[type=password]"), null);
  btn(pop(), T("inv_revoke_submit")).click();
  await settle();
  assert.deepEqual(s.writes().map((c) => `${c.method} ${c.path}`), ["DELETE /api/v1/invites/2"]);
});
