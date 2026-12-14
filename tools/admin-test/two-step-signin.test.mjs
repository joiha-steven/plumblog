// The sign-in card's code step (web/admin/src/auth/two-step-signin.ts, screens.ts) in happy-dom
// with a fake Api: a correct password on a two-step account swaps the fields for one code field;
// the code (or a recovery code) signs in; a wrong code stays, an expired challenge returns to the
// password, Back clears the password, and a lost connection says so.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/signin" });
for (const k of ["document", "Node", "HTMLElement", "addEventListener", "removeEventListener"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
const moved = [];
Object.defineProperty(globalThis, "location", {
  value: { reload() {}, replace: (u) => moved.push(u), assign: (u) => moved.push(u), pathname: "/admin/signin", search: "" },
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
const CHALLENGE = "c".repeat(43);
const wait = async (cond, what) => {
  for (let i = 0; i < 400; i++) {
    if (cond()) return;
    await new Promise((r) => setTimeout(r, 10));
  }
  assert.fail(`timed out: ${what}`);
};

/** The sign-in page over a fake Api; `two` answers POST /api/auth/login/two-step. */
function signin(two, query = "") {
  moved.length = 0;
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en });
  const calls = [];
  const call = async (method, path, body) => {
    calls.push({ method, path, body });
    if (path === "/api/auth/params") return { ok: true, value: PARAMS };
    if (path === "/api/auth/login") return { ok: true, value: { two_step: true, challenge: CHALLENGE } };
    if (path === "/api/auth/login/two-step") return two(body);
    return { ok: false, error: { code: "network", status: 0 } };
  };
  const box = document.createElement("div");
  document.body.replaceChildren(box);
  m.mountAuth({ api: { call }, kind: "signin", root: box, site: "S", query: new URLSearchParams(query) });
  const alert = () => box.querySelector(".auth-alert")?.textContent ?? "";
  const submit = () => box.querySelector("form").dispatchEvent(new win.Event("submit", { cancelable: true }));
  /** Types the password, signs in, and waits for the code step. */
  const toStep = async () => {
    box.querySelector("#login").value = "lan";
    box.querySelector("#password").value = "a long enough password";
    submit();
    await wait(() => box.querySelector("#two-step-code"), "the code step");
  };
  const code = (v) => {
    box.querySelector("#two-step-code").value = v;
    submit();
  };
  const button = (text) => [...box.querySelectorAll("button")].find((b) => b.textContent === text);
  return { box, calls, alert, toStep, code, button };
}

const ok = { ok: true, value: { user: { id: 1 } } };
const bad = (code, status = 401) => ({ ok: false, error: { code, status } });

test("a correct password on a two-step account swaps the fields for one code field", async () => {
  const s = signin(async () => ok);
  await s.toStep();
  assert.equal(s.box.querySelector("#password"), null, "the password form is gone");
  const input = s.box.querySelector("#two-step-code");
  assert.equal(input.getAttribute("inputmode"), "numeric");
  assert.equal(input.getAttribute("autocomplete"), "one-time-code");
  assert.ok(input.classList.contains("mono"));
  assert.equal(s.box.querySelector('label[for="two-step-code"]').textContent, en["admin.auth.two_step_code"]);
  assert.ok(s.button(en["admin.auth.two_step_verify"]), "Verify");
  assert.ok(s.button(en["admin.auth.two_step_back"]), "Back");
  assert.equal(moved.length, 0, "no redirect before the code");
});

test("the code signs in with the challenge, then the page moves on to next", async () => {
  const s = signin(async () => ok, "next=%2Fadmin%2Fposts");
  await s.toStep();
  s.code("123 456");
  await wait(() => moved.length, "the redirect");
  assert.deepEqual(moved, ["/admin/posts"]);
  const sent = s.calls.find((c) => c.path === "/api/auth/login/two-step");
  assert.deepEqual(sent.body, { challenge: CHALLENGE, code: "123 456" });
});

test("a wrong code stays on the step with a plain message and the field marked", async () => {
  const s = signin(async () => bad("auth.two_step_wrong"));
  await s.toStep();
  s.code("000000");
  await wait(() => s.alert(), "the message");
  assert.equal(s.alert(), en["admin.auth.err_two_step_wrong"]);
  assert.equal(s.box.querySelector("#two-step-code").getAttribute("aria-invalid"), "true");
  assert.equal(moved.length, 0);
  assert.ok(s.button(en["admin.auth.two_step_verify"]) && !s.button(en["admin.auth.two_step_verify"]).disabled, "can try again");
});

test("an expired challenge goes back to the password form and says to sign in again", async () => {
  const s = signin(async () => bad("auth.two_step_expired"));
  await s.toStep();
  s.code("123456");
  await wait(() => s.box.querySelector("#password"), "the password form");
  assert.equal(s.box.querySelector("#password").value, "", "the password is cleared");
  assert.equal(s.alert(), en["admin.auth.err_two_step_expired"]);
  assert.equal(s.box.querySelector("#two-step-code"), null);
});

test("Back returns to the password form with the password cleared", async () => {
  const s = signin(async () => ok);
  await s.toStep();
  s.button(en["admin.auth.two_step_back"]).click();
  assert.ok(s.box.querySelector("#password"));
  assert.equal(s.box.querySelector("#password").value, "");
  assert.equal(s.alert(), "");
  assert.equal(s.calls.filter((c) => c.path === "/api/auth/login/two-step").length, 0);
});

test("the recovery toggle switches the field to text and sends the recovery code", async () => {
  const s = signin(async () => ok);
  await s.toStep();
  s.button(en["admin.auth.two_step_use_recovery"]).click();
  const input = s.box.querySelector("#two-step-code");
  assert.equal(input.getAttribute("inputmode"), "text");
  assert.equal(s.box.querySelector('label[for="two-step-code"]').textContent, en["admin.auth.two_step_recovery_code"]);
  assert.ok(s.button(en["admin.auth.two_step_use_app"]), "the toggle offers the way back");
  s.button(en["admin.auth.two_step_use_app"]).click();
  assert.equal(input.getAttribute("inputmode"), "numeric");
  s.button(en["admin.auth.two_step_use_recovery"]).click();
  s.code("abcd-efgh-ijkl-mnop");
  await wait(() => moved.length, "the redirect");
  assert.equal(s.calls.at(-1).body.code, "abcd-efgh-ijkl-mnop");
});

test("an empty code is refused before any request", async () => {
  const s = signin(async () => ok);
  await s.toStep();
  s.code("  ");
  assert.equal(s.alert(), en["admin.auth.err_two_step_empty"]);
  assert.equal(s.calls.filter((c) => c.path === "/api/auth/login/two-step").length, 0);
});

test("offline says so and keeps the step; too many tries says to wait", async () => {
  let answer = bad("network", 0);
  const s = signin(async () => answer);
  await s.toStep();
  s.code("123456");
  await wait(() => s.alert(), "the offline message");
  assert.equal(s.alert(), en["admin.auth.err_network"]);
  assert.ok(s.box.querySelector("#two-step-code"), "still on the step");
  answer = bad("auth.locked", 429);
  s.code("123456");
  await wait(() => s.alert() === en["admin.auth.err_locked"], "the locked message");
});
