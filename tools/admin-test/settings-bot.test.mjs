// Settings > Comments > Bot check (web/admin/src/settings-bot.ts, settings-bot-ask.ts) in happy-dom
// against a fake Api: every state it can be found in, the question before a press, the wait for the
// version that runs with the secret, each refusal with its way on, offline, and the second choice.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/settings/comments" });
for (const k of ["document", "Node", "HTMLElement", "addEventListener", "removeEventListener", "requestAnimationFrame"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
Object.defineProperty(globalThis, "location", { value: win.location, configurable: true, writable: true });
Object.defineProperty(globalThis, "navigator", {
  value: { onLine: true },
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
const T = (k, vars = {}) => en[`admin.comments.bot.${k}`].replace(/\{(\w+)\}/g, (_, n) => vars[n]);

const root = new URL("../../", import.meta.url);
const src = (f) => JSON.stringify(new URL(`web/admin/src/${f}`, root).pathname);
const out = await build({
  stdin: { contents: `export { botSection } from ${src("settings-bot.ts")}; export { initI18n } from ${src("i18n.ts")}; export { loadExtra, closePop, openPop } from ${src("ui.ts")};`, resolveDir: new URL("tools/", root).pathname, loader: "ts" },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  nodePaths: [new URL("tools/node_modules", root).pathname],
});
const code = out.outputFiles[0].text;
/** A page load each: the wait outlives a redraw, so the module keeps it. */
let loads = 0;
const load = async () => {
  const m = await import(`data:text/javascript;base64,${Buffer.from(`${code}\n//${++loads}`).toString("base64")}`);
  await m.loadExtra();
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en }, async () => ({ messages: {}, fallback: {} }));
  return m;
};

const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => setTimeout(r, 0));
};
const PW = "typed-password";
const SETUP = "/api/v1/comments/setup";
const PRESS = "/api/v1/update/turnstile";
const ME = { id: 1, login: "lan", slug: "lan", display_name: "Lan", bio: "", role: "owner" };
const now = (over = {}) => ({ turnstile: "site_key", token_stored: true, admin_updates: true, version_id: "v1", deployed_by_cli: false, edit_minutes: 15, rate_count: 5, rate_minutes: 10, mail: "off", ...over });
const NEW = now({ turnstile: "ready", version_id: "v2" });
const MADE = { widget_created: true, host_added: false, secret_stored: true, site_key_stored: true, version_id: "v1" };
const NONE = { widget_created: false, host_added: false, secret_stored: false, site_key_stored: false, version_id: "v1" };

/** `reads`: the answers to each `GET .../setup` in turn (the last one stays); `answer`: the press's, or an error. */
async function setup({ first = now(), reads = [first], answer = MADE, offline = false, m, ...more } = {}) {
  m ??= await load();
  m.closePop(false);
  let off = offline;
  const calls = [];
  const queue = [...reads];
  let pauses = 0;
  const reply = (v) => (v?.error ? { ok: false, error: { status: 409, ...v.error } } : { ok: true, value: v });
  const api = {
    call: async (method, path, body) => {
      calls.push({ method, path, body });
      if (path === "/api/auth/params") return { ok: true, value: { site_id: "S", stretch_iterations: 600000, turnstile_site_key: null } };
      if (path === SETUP) return reply(more.read ? more.read() : queue.length > 1 ? queue.shift() : queue[0]);
      if (path === PRESS) return reply(typeof answer === "function" ? await answer(body) : answer);
      throw new Error(`unexpected ${method} ${path}`);
    },
  };
  const box = m.botSection(api, first, {
    me: ME,
    offline: () => off,
    pause: async (ms) => {
      assert.ok(ms >= 1000, "never a tight loop");
      pauses++;
      await more.onPause?.(pauses);
      await new Promise((r) => setTimeout(r, 0));
    },
  });
  document.body.replaceChildren(box);
  const button = (text) => [...document.querySelectorAll("button")].find((b) => b.textContent === text);
  return {
    m,
    box,
    calls,
    button,
    buttons: () => [...box.querySelectorAll("button")].map((b) => b.textContent),
    text: () => box.textContent,
    state: () => box.querySelector(".st").textContent,
    links: () => [...box.querySelectorAll("a")].map((a) => a.getAttribute("href")),
    presses: () => calls.filter((c) => c.path === PRESS).map((c) => c.body),
    reads: () => calls.filter((c) => c.path === SETUP).length,
    pauses: () => pauses,
    go: (v) => ((off = v), win.dispatchEvent(new win.Event(v ? "offline" : "online"))),
    /** Presses `label`, types the password and confirms. */
    async confirm(label) {
      button(label).click();
      await settle();
      const form = document.querySelector("#set-bot-ask-password").closest("form");
      form.querySelector("#set-bot-ask-password").value = PW;
      form.dispatchEvent(new win.Event("submit", { bubbles: true, cancelable: true }));
      await settle();
      return form;
    },
  };
}
const TOKEN_PAGE = "/admin/settings/update?for=comments";

test("off: comments are refused, and one button turns it on", async () => {
  const s = await setup();
  assert.equal(s.state(), T("off"));
  assert.ok(s.text().includes(T("off_text")));
  assert.deepEqual([s.buttons(), s.links()], [[T("turn_on")], []]);
  assert.ok(s.button(T("turn_on")).classList.contains("primary"));
  assert.equal(s.calls.length, 0, "drawing it asks nothing");
});

test("no token, or updates off: no button that would only fail, but the one place to fix it", async () => {
  for (const [first, says, not] of [
    [now({ token_stored: false }), [/Turnstile \| Edit/, /Workers Scripts \| Edit/, /D1 \| Edit/], [T("needs_switch"), T("needs_switch_too")]],
    [now({ token_stored: false, admin_updates: false }), [/Turnstile \| Edit/, T("needs_switch_too")], [T("needs_switch")]],
    [now({ admin_updates: false }), [T("needs_switch")], [T("needs_switch_too")]],
  ]) {
    const s = await setup({ first });
    assert.deepEqual([s.buttons(), s.links()], [[], [TOKEN_PAGE]]);
    for (const x of says) assert.ok(x instanceof RegExp ? x.test(s.text()) : s.text().includes(x), String(x));
    for (const x of not) assert.ok(!s.text().includes(x), x);
  }
});

test("on: a blog set up elsewhere has nothing to press; with a token, only a quiet Check again", async () => {
  for (const off of [{ token_stored: false }, { admin_updates: false }]) {
    const s = await setup({ first: now({ turnstile: "ready", ...off }) });
    assert.deepEqual([s.state(), s.buttons(), s.links()], [T("on"), [], []]);
  }
  const s = await setup({ first: now({ turnstile: "ready" }) });
  assert.deepEqual(s.buttons(), [T("again")]);
  assert.ok(!s.button(T("again")).classList.contains("primary"));
});

test("a blog that does not know its address says so and offers no press", async () => {
  const s = await setup({ first: now({ turnstile: "origin" }) });
  assert.ok(s.text().includes(T("origin")));
  assert.deepEqual([s.buttons(), s.links()], [[], []]);
});

test("a press asks who it is, waits for the version that runs with the secret, then says it is on", async () => {
  const seen = [];
  let s;
  const old = now({ turnstile: "ready" }); // the key is stored, but this copy still holds the old secret
  s = await setup({ reads: [old, NEW, old, NEW, NEW], onPause: () => void seen.push([s.state(), s.buttons(), s.button(T("busy")).disabled, s.text().includes(T("wait"))]) });
  s.button(T("turn_on")).click();
  await settle();
  assert.deepEqual(s.presses(), [], "nothing is sent before the proof");
  await s.confirm(T("turn_on"));
  assert.equal(s.presses().length, 1);
  assert.equal(document.activeElement, s.box.querySelector("[role=status]"), "the question held the focus: it goes on at the wait");
  assert.deepEqual(Object.keys(s.presses()[0]), ["current_password"]);
  assert.notEqual(s.presses()[0].current_password, PW, "stretched, never as typed");
  await settle();
  assert.equal(s.reads(), 5, "until two answers in a row come from the new version");
  assert.ok(seen.length >= 4 && seen.every((x) => x[0] === T("off") && x[2] && x[3]), JSON.stringify(seen));
  assert.deepEqual(seen[0][1], [T("busy")]);
  assert.deepEqual([s.state(), s.buttons()], [T("on"), [T("again")]]);
  assert.equal(s.box.querySelector("[role=status]").textContent, T("done"));
});

test("the version that took the press is the one to wait past, not the one the page was drawn with", async () => {
  const v1b = now({ turnstile: "ready", version_id: "v1b" });
  const s = await setup({ first: now({ turnstile: "ready" }), reads: [v1b, v1b, NEW, NEW], answer: { ...NONE, secret_stored: true, version_id: "v1b" } });
  await s.confirm(T("again"));
  await settle();
  assert.equal(s.reads(), 4);
  assert.equal(s.box.querySelector("[role=status]").textContent, T("fixed"));
});

test("Check again: nothing missing says so and needs no new version; a failed read in between is no answer", async () => {
  const on = now({ turnstile: "ready" });
  const s = await setup({ first: on, reads: [{ error: { code: "network", status: 0 } }, on, on], answer: NONE });
  await s.confirm(T("again"));
  await settle();
  assert.deepEqual([s.reads(), s.state()], [3, T("on")]);
  assert.equal(s.box.querySelector("[role=status]").textContent, T("same"));
});

test("too slow: says it is set up but not running yet; Check again looks again and finds it", async () => {
  let state = now();
  const s = await setup({ read: () => state });
  await s.confirm(T("turn_on"));
  for (let i = 0; i < 20; i++) await settle();
  assert.ok(s.pauses() >= 40 && s.pauses() < 60, `about two minutes, then it stops: ${s.pauses()}`);
  assert.ok(s.box.querySelector("[role=alert]").textContent.includes(T("slow")));
  assert.deepEqual([s.buttons(), s.state()], [[T("again")], T("off")]);
  state = NEW;
  const n = s.reads();
  s.button(T("again")).click();
  assert.equal(document.activeElement, s.box.querySelector("[role=status]"), "the button is gone: the focus stays here");
  await settle();
  assert.equal(s.reads(), n + 2);
  assert.deepEqual([s.presses().length, s.state()], [1, T("on")], "no second press");
});

test("a redraw (the network came back) goes on waiting; a page left behind stops asking", async () => {
  const s = await setup({ reads: [now()], onPause: (n) => (n === 2 ? s.box.remove() : null) });
  await s.confirm(T("turn_on"));
  await settle();
  const left = s.reads();
  await settle();
  assert.deepEqual([left, s.reads()], [2, 2], "the read after the pause is not sent");
  const again = await setup({ m: s.m, reads: [NEW] });
  await settle();
  assert.deepEqual([again.state(), again.box.querySelector("[role=status]").textContent, again.presses().length], [T("on"), T("done"), 0]);
});

test("each refusal of the setup says why on the page, with the one way on", async () => {
  const WIDGETS = "https://dash.cloudflare.com/?to=/:account/turnstile";
  for (const [code, key, link] of [
    ["update.token_missing", "err_token_missing", TOKEN_PAGE],
    ["update.token_rejected", "err_token_rejected", TOKEN_PAGE],
    ["update.token_needs_turnstile", "err_token_needs", TOKEN_PAGE],
    ["update.account_mismatch", "err_account", TOKEN_PAGE],
    ["update.too_many_workers", "err_many", TOKEN_PAGE],
    ["update.admin_disabled", "err_switch", TOKEN_PAGE],
    ["update.rollback_first", "err_rollback", TOKEN_PAGE],
    ["update.newest_not_live", "err_not_live"],
    ["update.run_busy", "err_busy"],
    ["update.turnstile_ambiguous", "err_ambiguous", WIDGETS],
    ["update.needs_deploy", "err_deploy"],
    ["update.cloudflare_error", "err_cloudflare"],
    ["update.state_unreadable", "err_storage"],
    ["settings.origin_missing", "origin"],
    ["auth.forbidden", "err_forbidden"],
    ["internal", "err_other"],
  ]) {
    const s = await setup({ answer: { error: { code } } });
    await s.confirm(T("turn_on"));
    const alert = s.box.querySelector("[role=alert]");
    assert.ok(alert?.textContent.includes(T(key, { code })), `${code}: ${s.text()}`);
    assert.deepEqual(s.links(), link ? [link] : [], code);
    assert.equal(document.querySelector("#set-bot-ask-password"), null, `${code}: the question closes`);
    assert.deepEqual([s.buttons(), s.button(T("turn_on")).disabled], [[T("turn_on")], false], `${code}: it can be pressed again`);
    assert.equal(s.reads(), 1, `${code}: one look at what is true now, no wait`);
    assert.equal(document.activeElement, alert, `${code}: the focus is on what to do next`);
  }
});

test("a wrong password, a lost connection and the demo's refusal stay in the question, with nothing lost", async () => {
  for (const [code, status, says] of [
    ["auth.invalid_credentials", 401, en["admin.account.err_wrong_password"]],
    ["network", 0, T("err_network")],
    ["demo.read_only", 403, undefined],
  ]) {
    const s = await setup({ answer: { error: { code, status } } });
    const form = await s.confirm(T("turn_on"));
    assert.ok(form.isConnected, code);
    const text = form.querySelector("[role=alert]").textContent;
    assert.ok(says ? text === says : text.length > 10 && !text.includes("demo.read_only"), `${code}: ${text}`);
    assert.equal(s.box.querySelector(".err"), null, code);
  }
});

test("a widget that is not ours: left alone, and replacing it is a second choice that says what it costs", async () => {
  const on = now({ turnstile: "ready" });
  const s = await setup({ first: on, reads: [on, NEW, NEW], answer: (b) => (b.replace === true ? MADE : { error: { code: "update.turnstile_elsewhere" } }) });
  await s.confirm(T("again"));
  assert.ok(s.box.querySelector("[role=alert]").textContent.includes(T("err_elsewhere")));
  assert.ok(s.button(T("replace")).classList.contains("danger"));
  s.button(T("replace")).click();
  await settle();
  assert.ok(document.querySelector(".confirm").textContent.includes(T("ask_replace_body")));
  await s.confirm(T("replace"));
  await settle();
  assert.deepEqual(s.presses().map((b) => b.replace), [undefined, true]);
  assert.deepEqual([s.state(), s.box.querySelector(".err")], [T("on"), null]);
});

test("offline nothing can be pressed; back online it can", async () => {
  const s = await setup({ offline: true });
  assert.equal(s.button(T("turn_on")).disabled, true);
  s.go(false);
  assert.equal(s.button(T("turn_on")).disabled, false);
  s.go(true);
  assert.equal(s.button(T("turn_on")).disabled, true);
});

const gate = () => {
  let open;
  const shut = new Promise((r) => (open = r));
  return { shut, open };
};
const NET = { error: { code: "network", status: 0 } };
const chip = (s) => (s.box.querySelector(".st").hidden ? null : s.state());

test("a refusal after something was changed: the page says what is true now, or that it cannot tell", async () => {
  const on = now({ turnstile: "ready" });
  const refuse = (b) => ({ error: { code: b.replace ? "update.cloudflare_error" : "update.turnstile_elsewhere" } });
  // Replace took the old key away, then storing the secret failed: every comment is refused.
  const s = await setup({ first: on, reads: [on, now()], answer: refuse });
  await s.confirm(T("again"));
  await s.confirm(T("replace"));
  assert.deepEqual([chip(s), s.buttons()], [T("off"), [T("turn_on")]]);
  assert.ok(s.text().includes(T("off_text")) && s.text().includes(T("err_cloudflare")) && !s.text().includes(T("ready")));
  // The same, and the state cannot be read: neither On nor Off, and Check again presses for real.
  const lost = await setup({ first: on, reads: [NET], answer: refuse });
  await lost.confirm(T("again"));
  assert.deepEqual([chip(lost), lost.buttons()], [null, [T("again"), T("replace")]]);
  assert.ok(lost.text().includes(T("unknown")) && lost.text().includes(T("err_elsewhere")));
  for (const k of ["ready", "off_text"]) assert.ok(!lost.text().includes(T(k)), k);
  await lost.confirm(T("again"));
  assert.equal(lost.presses().length, 2);
});

test("a connection that drops keeps the question and its password; a press it cuts off says so", async () => {
  const g = gate();
  const s = await setup({ first: now({ turnstile: "ready" }), read: () => NET, answer: () => g.shut.then(() => NET) });
  s.button(T("again")).click();
  await settle();
  const pw = document.querySelector("#set-bot-ask-password");
  pw.value = PW;
  s.go(true);
  assert.deepEqual([pw.isConnected, pw.value], [true, PW]);
  // Offline nothing is sent at all.
  const form = pw.closest("form");
  const submit = async () => (form.dispatchEvent(new win.Event("submit", { bubbles: true, cancelable: true })), await settle());
  const n = s.calls.length;
  await submit();
  assert.equal(s.calls.length, n);
  assert.equal(form.querySelector("[role=alert]").textContent, T("err_network"));
  assert.equal(chip(s), T("on"), "nothing was sent, so nothing changed");
  // Sent, and the answer is lost: said in the question; what changed is not known.
  s.go(false);
  await submit();
  s.go(true);
  g.open();
  await settle();
  assert.deepEqual([form.isConnected, form.querySelector("[role=alert]").textContent, pw.value], [true, T("err_network"), PW]);
  assert.deepEqual([chip(s), s.text().includes(T("unknown")), s.text().includes(T("ready"))], [null, true, false]);
  s.go(false);
  s.button(en["admin.common.cancel"]).click();
  assert.deepEqual([s.buttons(), s.button(T("again")).disabled], [[T("again")], false]);
  assert.equal(document.activeElement, s.button(T("again")));
});

test("a press the owner left: its answer closes no other question, and the page shown meanwhile learns it", async () => {
  for (const [answer, reads, check] of [
    [MADE, [NEW], (s) => assert.deepEqual([s.state(), s.box.querySelector("[role=status]").textContent], [T("on"), T("done")])],
    [{ error: { code: "update.cloudflare_error" } }, [now()], (s) => assert.ok(s.box.querySelector("[role=alert]").textContent.includes(T("err_cloudflare")))],
    [NET, [now()], (s) => assert.ok(s.box.querySelector("[role=alert]").textContent.includes(T("err_network")))],
  ]) {
    const g = gate();
    const s = await setup({ reads, answer: () => g.shut.then(() => answer) });
    await s.confirm(T("turn_on"));
    // Another page and back, while the press is on its way.
    const again = await setup({ m: s.m, reads });
    assert.deepEqual([again.buttons(), again.button(T("busy")).disabled], [[T("busy")], true], "no second press");
    const other = document.createElement("button");
    document.body.append(other);
    const ask = Object.assign(document.createElement("div"), { className: "other" });
    s.m.openPop(other, ask, "other");
    other.focus();
    g.open();
    await settle();
    await settle();
    assert.ok(ask.isConnected, "the other question stays");
    assert.equal(document.activeElement, other, "and so does the focus");
    check(again);
    // Nobody on the page when it came: the next visit says it.
    s.m.closePop(false);
  }
  const g = gate();
  const s = await setup({ answer: () => g.shut.then(() => ({ error: { code: "update.cloudflare_error" } })) });
  await s.confirm(T("turn_on"));
  document.body.replaceChildren();
  g.open();
  await settle();
  const later = await setup({ m: s.m });
  await settle();
  assert.ok(later.box.querySelector("[role=alert]").textContent.includes(T("err_cloudflare")));
});

test("too slow for good: Check again looks, then presses for real, with no reload", async () => {
  const s = await setup({ first: now({ turnstile: "ready" }), read: () => now({ turnstile: "ready" }), answer: { ...NONE, secret_stored: true } });
  await s.confirm(T("again"));
  for (let i = 0; i < 20; i++) await settle();
  assert.equal(s.state(), T("off"), "ready, but from the version that still runs the old secret");
  const n = s.reads();
  s.button(T("again")).click();
  await settle();
  assert.equal(s.reads(), n + 3);
  assert.equal(document.activeElement, document.querySelector("#set-bot-ask-password"));
  const form = document.activeElement.closest("form");
  form.querySelector("#set-bot-ask-password").value = PW;
  form.dispatchEvent(new win.Event("submit", { bubbles: true, cancelable: true }));
  await settle();
  assert.equal(s.presses().length, 2);
});

test("a missing piece on a blog deployed from a terminal: blog setup is named too", async () => {
  for (const turnstile of ["site_key", "secret"]) {
    assert.ok((await setup({ first: now({ turnstile, deployed_by_cli: true }) })).text().includes(T("cli_too")));
    assert.ok(!(await setup({ first: now({ turnstile }) })).text().includes(T("cli_too")));
  }
  assert.ok(!(await setup({ first: now({ turnstile: "ready", deployed_by_cli: true }) })).text().includes(T("cli_too")));
});

test("while a press waits, Escape and another question leave it open; left before it is sent, it is never sent", async () => {
  const g = gate();
  const s = await setup({ answer: () => g.shut.then(() => ({ error: { code: "auth.invalid_credentials", status: 401 } })) });
  const form = await s.confirm(T("turn_on"));
  for (const b of form.querySelectorAll("button")) b.disabled = false; // not what holds it
  document.dispatchEvent(new win.KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  const other = document.createElement("div");
  assert.equal(s.m.openPop(s.box, other, "other"), undefined);
  assert.ok(form.isConnected && !other.isConnected);
  g.open();
  await settle();
  assert.equal(form.querySelector("[role=alert]").textContent, en["admin.account.err_wrong_password"]);
  document.dispatchEvent(new win.KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  assert.ok(!form.isConnected, "answered: it closes again");

  const left = await setup();
  left.button(T("turn_on")).click();
  await settle();
  const ask = document.querySelector("#set-bot-ask-password");
  ask.value = PW;
  ask.closest("form").dispatchEvent(new win.Event("submit", { bubbles: true, cancelable: true }));
  const back = await setup({ m: left.m });
  await settle();
  assert.deepEqual([left.presses().length, back.buttons(), back.button(T("turn_on")).disabled], [0, [T("turn_on")], false]);
});
