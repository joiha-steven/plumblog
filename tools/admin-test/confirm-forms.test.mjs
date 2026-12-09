// The confirms that hold a field (remove a passkey: the password; rename a tag: name and address) are real
// forms whose submit button is the action, so Enter in the field submits through the same path as a click:
// validation, the busy state, one request. The shared confirm adds no Enter key of its own (ui.ts), so an
// IME's composing Enter, which the browser never turns into a submit, is not turned into one either.
// Merge's field is a combobox where Enter picks a suggestion; its Merge button stays an explicit click.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/account" });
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
const allLoaded = async () => ({ messages: {}, fallback: {} });
const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { reauthForm } from ${JSON.stringify(src("auth/reauth.ts"))};
      export { mountTaxonomy } from ${JSON.stringify(src("taxonomy/index.ts"))};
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
console.error = () => {};
const key = (el, init) => {
  const ev = new win.KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
  el.dispatchEvent(ev);
  return ev;
};

function passkeyForm() {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en }, allLoaded);
  m.closePop(false);
  document.body.replaceChildren();
  const runs = [];
  let release;
  const form = m.reauthForm({
    api: {},
    me: { id: 1, login: "lan" },
    kind: "remove",
    id: "pk-remove",
    cls: "confirm reauth-pop",
    lead: [],
    submit: "Remove passkey",
    busy: "Removing...",
    danger: true,
    run: (how) => (runs.push(how), new Promise((r) => (release = () => r({ ok: true, value: undefined })))),
    done: () => {},
    cancel: () => {},
  });
  document.body.append(form);
  return { form, runs, finish: () => release() };
}
const submit = async (form) => {
  form.dispatchEvent(new win.Event("submit", { bubbles: true, cancelable: true }));
  await settle();
};

test("remove a passkey: the field is in a form and the action is its submit button", () => {
  const { form } = passkeyForm();
  const pw = form.querySelector('input[type="password"]');
  const go = [...form.querySelectorAll("button")].find((b) => b.textContent === "Remove passkey");
  assert.ok(pw && form.contains(pw), "the field is inside the form");
  assert.equal(go.type, "submit");
  assert.ok(go.classList.contains("danger"));
});

test("remove a passkey: Enter in the field is not handled by us, composing or not", () => {
  const { form } = passkeyForm();
  const pw = form.querySelector('input[type="password"]');
  assert.equal(key(pw, { key: "Enter" }).defaultPrevented, false, "left to the browser's implicit submit");
  assert.equal(key(pw, { key: "Process", isComposing: true }).defaultPrevented, false);
  assert.equal(key(pw, { key: "Enter", isComposing: true }).defaultPrevented, false, "a composing Enter is the IME's, never a submit of ours");
});

test("remove a passkey: an empty password shows the error and sends nothing", async () => {
  const { form, runs } = passkeyForm();
  await submit(form);
  assert.equal(runs.length, 0);
  assert.equal(form.querySelector(".auth-alert").textContent, en["admin.account.err_password_empty"]);
  assert.equal(form.querySelector('input[type="password"]').getAttribute("aria-invalid"), "true");
});

test("remove a passkey: a submit with the password sends once; a second while busy sends nothing", async () => {
  const { form, runs, finish } = passkeyForm();
  const pw = form.querySelector('input[type="password"]');
  pw.value = "correct horse battery";
  await submit(form);
  await submit(form);
  assert.equal(runs.length, 1);
  assert.deepEqual(runs[0], { password: "correct horse battery", login: "lan" });
  assert.equal(form.getAttribute("aria-busy"), "true");
  finish();
  await settle();
});

// --- rename a tag ---

const TAGS = [{ id: 1, slug: "travel", name: "Travel" }];
function renameForm() {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en }, allLoaded);
  m.closePop(false);
  document.body.replaceChildren();
  const calls = [];
  let release;
  const api = {
    call: async (method, path, body) => {
      calls.push({ method, path, body });
      // The Tags screen also reads the sections; these tests are not about them.
      if (path === "/api/v1/tags/sections" && method === "GET") return { ok: true, value: { sections: [] } };
      if (method === "GET" && path.startsWith("/api/v1/tags")) return { ok: true, value: { tags: TAGS, next_cursor: null } };
      if (method === "PATCH") return new Promise((r) => (release = () => r({ ok: true, value: { id: 1, slug: body.slug ?? "travel", name: body.name ?? "Travel" } })));
      throw new Error(`unexpected ${method} ${path}`);
    },
  };
  const box = document.createElement("div");
  document.body.append(box);
  m.mountTaxonomy(box, "tags", api);
  return { box, calls, finish: () => release?.() };
}

test("rename a tag: Enter is the form's own submit: one PATCH however many times it is sent, nothing for no change", async () => {
  const { box, calls, finish } = renameForm();
  await settle();
  box.querySelector(".row-act .ib").click();
  await settle();
  [...document.querySelectorAll(".pop .menu-item")][0].click();
  await settle();
  const form = document.querySelector("form.confirm");
  const slug = form.querySelector("#tx-slug");
  assert.ok(form.contains(slug) && form.querySelector('button[type="submit"]'));
  assert.equal(key(slug, { key: "Enter" }).defaultPrevented, false);
  assert.equal(key(slug, { key: "Enter", isComposing: true }).defaultPrevented, false);
  // No change: closes, writes nothing.
  form.dispatchEvent(new win.Event("submit", { bubbles: true, cancelable: true }));
  await settle();
  assert.equal(calls.filter((c) => c.method === "PATCH").length, 0);
  assert.equal(document.querySelector("form.confirm"), null, "closed");
  // Again, with a new address: twice sent, once written.
  box.querySelector(".row-act .ib").click();
  await settle();
  [...document.querySelectorAll(".pop .menu-item")][0].click();
  await settle();
  const form2 = document.querySelector("form.confirm");
  form2.querySelector("#tx-slug").value = "trips";
  form2.dispatchEvent(new win.Event("submit", { bubbles: true, cancelable: true }));
  form2.dispatchEvent(new win.Event("submit", { bubbles: true, cancelable: true }));
  await settle();
  assert.deepEqual(calls.filter((c) => c.method === "PATCH"), [{ method: "PATCH", path: "/api/v1/tags/1", body: { slug: "trips" } }]);
  finish();
  await settle();
});
