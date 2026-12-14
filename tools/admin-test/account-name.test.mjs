// Changing your display name on the account page (web/admin/src/auth/profile.ts, issue #898) in
// happy-dom with a fake Api: the trimmed name is sent and shown in the row and the shell's account
// entry; empty, too long and control-character names are refused before any request; a refused or
// offline save keeps the panel open with a plain message and the old name.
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
    contents: `export { mountName } from ${JSON.stringify(src("auth/profile.ts"))};
      export { initI18n } from ${JSON.stringify(src("i18n.ts"))};
      export { loadExtra } from ${JSON.stringify(src("ui.ts"))};`,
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
m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en });

const settle = () => new Promise((r) => setTimeout(r, 10));

/** The name row and its edit panel over a fake Api; `answer` is what PATCH /api/auth/me returns. */
function mount(answer) {
  const calls = [];
  const me = { id: 1, login: "lan", slug: "lan", display_name: "Lan", bio: "", role: "writer" };
  const call = async (method, path, body) => {
    calls.push({ method, path, body });
    return answer(body);
  };
  // The shell's account entry: <span class="who"><b>name</b>...</span>.
  const shell = document.createElement("span");
  shell.className = "who";
  shell.append(document.createElement("b"));
  shell.firstChild.textContent = me.display_name;
  const box = document.createElement("div");
  const { row, edit } = m.mountName(me, { call });
  box.append(row, edit);
  document.body.replaceChildren(shell, box);
  const button = (text) => [...box.querySelectorAll("button")].find((b) => b.textContent === text);
  const open = () => {
    button(en["admin.account.name_change"]).click();
    return box.querySelector("#acct-name");
  };
  const save = async (value) => {
    const input = box.querySelector("#acct-name") ?? open();
    input.value = value;
    box.querySelector("form").dispatchEvent(new win.Event("submit", { cancelable: true }));
    await settle();
    return input;
  };
  const alert = () => box.querySelector(".auth-alert")?.textContent ?? "";
  const shown = () => box.querySelector("#acct-name-v").textContent;
  return { me, calls, shell, box, open, save, alert, shown };
}
const ok = (body) => ({ ok: true, value: { user: { id: 1, display_name: body.display_name } } });

test("the panel opens with the current name; a save sends it trimmed and renames the row and the shell", async () => {
  const s = mount(ok);
  assert.equal(s.open().value, "Lan");
  s.box.querySelector("button.btn:not(.primary)").click(); // Cancel
  await s.save("  \u0110\u1ed7 Th\u1ecb Lan  ");
  assert.deepEqual(s.calls, [{ method: "PATCH", path: "/api/auth/me", body: { display_name: "\u0110\u1ed7 Th\u1ecb Lan" } }]);
  assert.equal(s.shown(), "\u0110\u1ed7 Th\u1ecb Lan");
  assert.equal(s.shell.textContent, "\u0110\u1ed7 Th\u1ecb Lan");
  assert.equal(s.me.display_name, "\u0110\u1ed7 Th\u1ecb Lan");
  assert.equal(s.box.querySelector("form"), null, "the panel closes");
});

test("empty, too long and control-character names are refused before any request", async () => {
  const s = mount(ok);
  for (const [value, key] of [
    ["   ", "admin.account.err_display_name_empty"],
    ["x".repeat(101), "admin.account.err_display_name_long"],
    ["Lan\tLan", "admin.account.err_display_name_chars"],
    ["\u200b", "admin.account.err_display_name_empty"],
    [" \u200b\u200d\ufeff\u00ad ", "admin.account.err_display_name_empty"],
    ["Lan\u202e", "admin.account.err_display_name_chars"],
    ["\u2066Lan\u2069", "admin.account.err_display_name_chars"],
  ]) {
    const input = await s.save(value);
    assert.equal(s.alert(), en[key].replace("{max}", "100"), JSON.stringify(value));
    assert.equal(input.getAttribute("aria-invalid"), "true");
  }
  assert.equal(s.calls.length, 0);
  assert.equal(s.shown(), "Lan");
  // 100 characters, not bytes: a 100-letter Vietnamese name is sent.
  await s.save("\u1ec7".repeat(100));
  assert.equal(s.calls.length, 1);
});

test("on the demo the read-only toast is the only message", async () => {
  const s = mount(() => ({ ok: false, error: { code: "demo.read_only", status: 403 } }));
  const input = await s.save("Lan B");
  assert.equal(s.alert(), "");
  assert.equal(input.getAttribute("aria-invalid"), null);
  assert.ok(s.box.querySelector("form"));
  assert.equal(s.shown(), "Lan");
});

test("the same name closes the panel without a request", async () => {
  const s = mount(ok);
  await s.save(" Lan ");
  assert.equal(s.calls.length, 0);
  assert.equal(s.box.querySelector("form"), null);
});

test("a refused or offline save keeps the panel and the old name, with a plain message", async () => {
  for (const [error, key] of [
    // An expired session and a refusal each say what to do, not "the blog answered oddly".
    [{ code: "auth.unauthenticated", status: 401 }, "admin.account.err_name_signed_out"],
    [{ code: "auth.forbidden", status: 403 }, "admin.account.err_name_forbidden"],
    [{ code: "input.invalid", status: 400 }, "admin.auth.err_input"],
    [{ code: "network", status: 0 }, "admin.auth.err_network"],
  ]) {
    const s = mount(() => ({ ok: false, error }));
    await s.save("Lan B");
    assert.equal(s.alert(), en[key], error.code);
    assert.equal(s.shown(), "Lan");
    assert.equal(s.shell.textContent, "Lan");
    assert.ok(s.box.querySelector("form"), "the panel stays open to try again");
    assert.equal(s.box.querySelector("button.primary").disabled, false);
  }
});
