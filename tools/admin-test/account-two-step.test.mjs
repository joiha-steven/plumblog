// The account page's "Two-step sign-in" section (web/admin/src/auth/two-step.ts and its parts) in
// happy-dom with a fake Api: the three states, setup (password, QR code and key, code, recovery
// codes shown once), new recovery codes, turning off, and every plain failure message.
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
const copied = [];
Object.defineProperty(globalThis, "navigator", { value: { onLine: true, clipboard: { writeText: async (x) => void copied.push(x) } }, configurable: true, writable: true });

document.documentElement.lang = "en";
const en = {};
{
  let section = "";
  for (const line of readFileSync(new URL("../../locales/en.toml", import.meta.url), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) en[`${section}.${kv[1]}`] = kv[2].replace(/\\"/g, '"');
    // A plural message: `key = { one = "...", other = "..." }` gives `key.one` and `key.other`.
    const pl = /^(\w+) = \{(.*)\}$/.exec(line);
    if (pl) for (const [, form, text] of pl[2].matchAll(/(\w+) = "((?:[^"\\]|\\.)*)"/g)) en[`${section}.${pl[1]}.${form}`] = text;
  }
}

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { mountTwoStep } from ${JSON.stringify(src("auth/two-step.ts"))};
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

const PARAMS = { site_id: "s", stretch_iterations: 600000, turnstile_site_key: null };
const wait = async (cond, what) => {
  for (let i = 0; i < 400; i++) {
    if (cond()) return;
    await new Promise((r) => setTimeout(r, 10));
  }
  assert.fail(`timed out: ${what}`);
};
const CODES = Array.from({ length: 10 }, (_, i) => `abcd${i}-efgh${i}`);
const URI = "otpauth://totp/plumblog:lan?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP&issuer=plumblog";
const SECRET = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const bad = (code, status = 401) => ({ ok: false, error: { code, status } });
const me = { id: 1, login: "lan", slug: "lan", display_name: "Lan", bio: "", role: "writer" };

/**
 * The section over a fake Api. `state` is what GET /api/auth/me reports (null: it fails; undefined
 * `two_step`: an older Worker); `answers[action]` is the reply of that two-step route.
 */
async function section(state, answers = {}) {
  const calls = [];
  const world = { state };
  const call = async (method, path, body) => {
    calls.push({ method, path, body });
    if (path === "/api/auth/params") return { ok: true, value: PARAMS };
    if (path === "/api/auth/me") return world.state === null ? bad("network", 0) : { ok: true, value: { user: me, passkeys: [], two_step: world.state } };
    const action = /two-step\/(\w+)$/.exec(path)?.[1];
    const r = typeof answers[action] === "function" ? answers[action](body, world) : answers[action];
    return r ?? bad("network", 0);
  };
  const box = document.createElement("div");
  document.body.replaceChildren(box);
  const el = m.mountTwoStep(me, { call });
  box.append(el);
  await wait(() => calls.some((c) => c.path === "/api/auth/me"), "the read");
  await new Promise((r) => setTimeout(r, 20));
  const q = (sel) => el.querySelector(sel);
  const button = (text) => [...el.querySelectorAll("button")].find((b) => b.textContent === text);
  const alert = () => el.querySelector("form .auth-alert")?.textContent ?? "";
  const submit = () => el.querySelector("form").dispatchEvent(new win.Event("submit", { cancelable: true }));
  const type = (sel, v) => (q(sel).value = v);
  const sent = (action) => calls.filter((c) => c.path === `/api/auth/two-step/${action}`);
  return { el, q, button, alert, submit, type, sent, calls, world };
}

const OFF = { on: false, recovery_left: 0, has_password: true };
const on = (n = 10) => ({ on: true, recovery_left: n, has_password: true });

test("a passkey-only account sees one hint and no button", async () => {
  const s = await section({ on: false, recovery_left: 0, has_password: false });
  assert.equal(s.q(".hint").textContent, en["admin.account.two_step_no_password"]);
  assert.equal(s.el.querySelectorAll("button").length, 0);
});

test("an older Worker without two-step hides the section", async () => {
  const s = await section(undefined);
  assert.equal(s.el.hidden, true);
});

test("a failed read shows a retry, not a guess", async () => {
  const s = await section(null);
  assert.ok(s.button(en["admin.state.retry"]));
});

test("off: a hint and Turn on; the panel asks for the password, and names a wrong one", async () => {
  const s = await section(OFF, { setup: bad("auth.invalid_credentials") });
  assert.equal(s.q(".hint").textContent, en["admin.account.two_step_hint"]);
  s.button(en["admin.account.two_step_turn_on"]).click();
  assert.ok(s.q(".acct-panel #ts-setup-password"), "a quiet panel with the password");
  s.submit();
  assert.equal(s.alert(), en["admin.account.err_password_empty"]);
  assert.equal(s.sent("setup").length, 0, "nothing sent without a password");
  s.type("#ts-setup-password", "wrong one");
  s.submit();
  await wait(() => s.alert() === en["admin.account.err_wrong_password"], "the wrong-password message");
  assert.equal(s.q("#ts-setup-password").getAttribute("aria-invalid"), "true");
});

test("setup shows the QR code as SVG, the key in groups of four, then the recovery codes once", async () => {
  const s = await section(OFF, {
    setup: { ok: true, value: { secret: SECRET, uri: URI } },
    enable: (body, w) => ((w.state = on()), { ok: true, value: { recovery_codes: CODES, ended: 1 } }),
  });
  s.button(en["admin.account.two_step_turn_on"]).click();
  s.type("#ts-setup-password", "a long enough password");
  s.submit();
  await wait(() => s.q("svg.qr"), "the QR code");
  const setup = s.sent("setup")[0].body;
  assert.ok(setup.current_password && setup.current_password !== "a long enough password", "the password leaves stretched");
  const svg = s.q("svg.qr");
  assert.equal(svg.namespaceURI, "http://www.w3.org/2000/svg");
  // Drawn in the browser from the URI: a 37-module code plus the quiet zone.
  assert.equal(svg.getAttribute("viewBox"), "0 0 45 45");
  assert.match(svg.querySelector("path").getAttribute("d"), /^M\d+,\d+h\d+v1h-\d+z/);
  assert.equal(s.q(".ts-key").textContent, "JBSW Y3DP EHPK 3PXP JBSW Y3DP EHPK 3PXP");
  assert.ok(s.q("#ts-enable-code"), "the code field");
  assert.ok(s.el.textContent.includes(en["admin.account.two_step_signs_out"]), "the other-devices warning is on screen before turning on");
  s.button(en["admin.account.two_step_copy"]).click();
  await wait(() => copied.at(-1) === SECRET, "the copied key (no spaces)");
  s.type("#ts-enable-code", "123456");
  s.submit();
  await wait(() => s.q(".ts-codes"), "the codes");
  const items = [...s.el.querySelectorAll(".ts-codes li")].map((li) => li.textContent);
  assert.deepEqual(items, CODES);
  assert.equal(s.sent("enable")[0].body.current_password, undefined, "enable sends only the code");
  assert.ok(s.el.textContent.includes(en["admin.account.two_step_codes_hint"]));
  s.button(en["admin.account.two_step_copy_all"]).click();
  await wait(() => copied.at(-1) === CODES.join("\n"), "all codes copied");
  s.button(en["admin.account.two_step_done"]).click();
  await wait(() => s.q(".ts-status"), "the on state");
  assert.equal(s.q(".ts-codes"), null, "the codes are gone after Done");
  assert.equal(s.q(".ts-status").textContent, en["admin.account.two_step_on"]);
});

test("a setup URI too long for a QR code goes back to the off state with a plain message", async () => {
  const s = await section(OFF, { setup: { ok: true, value: { secret: SECRET, uri: "otpauth://totp/" + "x".repeat(3000) } } });
  s.button(en["admin.account.two_step_turn_on"]).click();
  s.type("#ts-setup-password", "pw");
  s.submit();
  await wait(() => s.button(en["admin.account.two_step_turn_on"]), "the off state again");
  assert.equal(s.q("svg.qr"), null);
  assert.equal(s.q("#ts-enable-code"), null);
});

test("a wrong code while turning on names it and keeps the panel", async () => {
  const s = await section(OFF, {
    setup: { ok: true, value: { secret: SECRET, uri: URI } },
    enable: bad("auth.two_step_wrong"),
  });
  s.button(en["admin.account.two_step_turn_on"]).click();
  s.type("#ts-setup-password", "pw");
  s.submit();
  await wait(() => s.q("#ts-enable-code"), "the code step");
  s.submit();
  assert.equal(s.alert(), en["admin.auth.err_two_step_empty"]);
  s.type("#ts-enable-code", "000000");
  s.submit();
  await wait(() => s.alert(), "the message");
  assert.equal(s.alert(), en["admin.auth.err_two_step_wrong"]);
  assert.equal(s.q("#ts-enable-code").getAttribute("aria-invalid"), "true");
  assert.ok(s.q("svg.qr"), "the QR code stays for another try");
});

test("on: status, codes left (a warning at three or fewer) and the two buttons", async () => {
  const s = await section(on(7));
  assert.equal(s.q(".ts-status").textContent, en["admin.account.two_step_on"]);
  assert.equal(s.q(".ts-left").textContent, "Recovery codes left: 7");
  assert.ok(!s.q(".ts-left").classList.contains("ts-warn"));
  assert.ok(s.button(en["admin.account.two_step_new_codes"]));
  assert.ok(s.button(en["admin.account.two_step_turn_off"]).classList.contains("danger"), "the row-action danger key");
  const low = await section(on(3));
  assert.ok(low.q(".ts-left").classList.contains("ts-warn"));
  assert.ok(low.q(".ts-left").textContent.startsWith("Recovery codes left: 3"));
});

test("on: wrong codes since the last sign-in get a warning line, none get no line", async () => {
  assert.equal((await section(on(7))).q(".ts-wrong"), null);
  assert.equal((await section({ ...on(7), wrong_since_sign_in: 0 })).q(".ts-wrong"), null);
  const one = await section({ ...on(7), wrong_since_sign_in: 1 });
  assert.equal(one.q(".ts-wrong").textContent, "1 wrong code was entered since the last correct code. If that wasn't you, change your password.");
  assert.ok(one.q(".ts-wrong").classList.contains("ts-warn"));
  const many = await section({ ...on(7), wrong_since_sign_in: 12 });
  assert.equal(many.q(".ts-wrong").textContent, "12 wrong codes were entered since the last correct code. If that wasn't you, change your password.");
});

test("new recovery codes: the password and a code, then the new codes once", async () => {
  const s = await section(on(2), { recovery: { ok: true, value: { recovery_codes: CODES } } });
  s.button(en["admin.account.two_step_new_codes"]).click();
  s.type("#ts-recovery-password", "pw");
  s.type("#ts-recovery-code", "abcd-efgh-ijkl-mnop");
  s.submit();
  await wait(() => s.q(".ts-codes"), "the new codes");
  const body = s.sent("recovery")[0].body;
  assert.equal(body.code, "abcd-efgh-ijkl-mnop");
  assert.ok(body.current_password);
  assert.equal(s.el.querySelectorAll(".ts-codes li").length, 10);
  s.world.state = on(10);
  s.button(en["admin.account.two_step_done"]).click();
  await wait(() => s.q(".ts-left") && !s.q(".ts-codes"), "back to the on state");
  assert.equal(s.q(".ts-left").textContent, "Recovery codes left: 10");
});

test("turning off: a wrong code and a wrong password are named; success returns to off", async () => {
  let answer = bad("auth.two_step_wrong");
  const s = await section(on(), { disable: (b, w) => (answer.ok ? ((w.state = OFF), answer) : answer) });
  s.button(en["admin.account.two_step_turn_off"]).click();
  s.submit();
  assert.equal(s.alert(), en["admin.account.err_password_empty"]);
  s.type("#ts-disable-password", "pw");
  s.submit();
  assert.equal(s.alert(), en["admin.auth.err_two_step_empty"]);
  s.type("#ts-disable-code", "123456");
  s.submit();
  await wait(() => s.alert() === en["admin.auth.err_two_step_wrong"], "the wrong-code message");
  assert.equal(s.q("#ts-disable-code").getAttribute("aria-invalid"), "true");
  answer = bad("auth.invalid_credentials");
  s.submit();
  await wait(() => s.alert() === en["admin.account.err_wrong_password"], "the wrong-password message");
  answer = { ok: true, value: undefined };
  s.submit();
  await wait(() => s.button(en["admin.account.two_step_turn_on"]), "the off state");
  assert.equal(s.q(".ts-status"), null);
});

test("offline, locked and a change made elsewhere each get a plain message", async () => {
  let answer = bad("network", 0);
  const s = await section(on(), { disable: () => answer });
  s.button(en["admin.account.two_step_turn_off"]).click();
  s.type("#ts-disable-password", "pw");
  s.type("#ts-disable-code", "123456");
  s.submit();
  await wait(() => s.alert(), "the offline message");
  assert.equal(s.alert(), en["admin.auth.err_network"]);
  answer = bad("auth.locked", 429);
  s.submit();
  await wait(() => s.alert() === en["admin.auth.err_locked"], "the locked message");
  answer = bad("store.conflict", 409);
  s.submit();
  await wait(() => s.alert() === en["admin.account.err_two_step_conflict"], "the conflict message");
  answer = bad("two_step.no_password", 409);
  s.submit();
  await wait(() => s.alert() === en["admin.auth.err_two_step_no_password"], "the no-password message");
});
