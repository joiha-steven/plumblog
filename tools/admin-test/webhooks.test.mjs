// Settings > Webhooks (web/admin/src/webhooks) in happy-dom against a fake Api: list, create with the
// secret shown once, switch, delete and new secret with a confirm, field errors under their fields, a vanished
// webhook, offline, and the pure error mapping.
import assert from "node:assert/strict";
import { helpProblems } from "./help-check.mjs";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/settings/webhooks" });
for (const k of ["document", "Node", "HTMLElement", "addEventListener", "removeEventListener"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
Object.defineProperty(globalThis, "location", { value: win.location, configurable: true, writable: true });
let copied;
Object.defineProperty(globalThis, "navigator", { value: { onLine: true, clipboard: { writeText: async (s) => void (copied = s) } }, configurable: true, writable: true });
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
const T = (k, vars = {}) => en[`admin.webhooks.${k}`].replace(/\{(\w+)\}/g, (_, n) => vars[n]);

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { mountWebhooks } from ${JSON.stringify(src("webhooks/index.ts"))};
      export * as logic from ${JSON.stringify(src("webhooks/logic.ts"))};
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
const shut = (e) => e.hidden === true; // what an inline question stands in for is hidden while it is open
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
await m.loadExtra(); // the part that places an inline question, as after the first paint

const tick = () => new Promise((r) => setTimeout(r, 0));
const settle = async () => {
  for (let i = 0; i < 6; i++) await tick();
};
const hook = (id, url, events = ["post.published"], enabled = true, last_delivery = null) => ({ id, url, events, enabled, created_at: Date.UTC(2026, 0, id), last_delivery });
const last = (state, attempts, status, error, event = "post.published") => ({ event, created_at: Date.UTC(2026, 5, 3, 14, 5), state, attempts, status, error });
const HOOKS = () => [hook(1, "https://a.example.com/x"), hook(2, "https://b.example.com/y", ["post.updated", "post.deleted"], false)];

/** `refuse["METHOD /path"]` answers that call with an error. */
function setup({ hooks = HOOKS(), offline = false, refuse = {} } = {}) {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en });
  m.closePop(false);
  // An inline question lives in its row, so the last test's page goes too.
  document.body.replaceChildren();
  let off = offline;
  const calls = [];
  const api = {
    call: async (method, path, body) => {
      calls.push({ method, path, body });
      const key = `${method} ${path}`;
      if (refuse[key]) return { ok: false, error: refuse[key] };
      let r;
      if (key === "GET /api/v1/webhooks") return { ok: true, value: { webhooks: hooks } };
      if (key === "POST /api/v1/webhooks") return { ok: true, value: { ...hook(9, body.url, body.events), secret: "whsec_SECRET" } };
      if ((r = /^PATCH \/api\/v1\/webhooks\/(\d+)$/.exec(key))) return { ok: true, value: { ...hooks.find((x) => x.id === Number(r[1])), enabled: body.enabled } };
      if (/^DELETE \/api\/v1\/webhooks\/\d+$/.test(key)) return { ok: true, value: undefined };
      if ((r = /^POST \/api\/v1\/webhooks\/(\d+)\/secret$/.exec(key))) {
        const { last_delivery: _, ...bare } = hooks.find((x) => x.id === Number(r[1]));
        return { ok: true, value: { ...bare, secret: "whsec_NEW" } };
      }
      throw new Error(`unexpected ${key}`);
    },
  };
  // The page: its header (where "Add webhook" goes) above the section box.
  const page = document.createElement("div");
  const head = document.createElement("header");
  const box = document.createElement("div");
  page.append(head, box);
  document.body.append(page);
  m.mountWebhooks(box, api, { offline: () => off, head });
  return {
    box: page,
    head,
    calls,
    writes: () => calls.filter((c) => c.method !== "GET"),
    go: (v) => {
      off = v;
      win.dispatchEvent(new win.Event(v ? "offline" : "online"));
    },
  };
}
const $ = (el, s) => el.querySelector(s);
const btn = (root, text) => [...root.querySelectorAll("button")].find((b) => b.textContent === text);
const ready = async (o) => {
  const s = setup(o);
  await settle();
  return s;
};
const addForm = async (s) => {
  btn(s.box, T("add")).click();
  await settle();
  return $(s.box, "form");
};
const type = (input, v) => {
  input.value = v;
  input.dispatchEvent(new win.Event("input", { bubbles: true }));
};
const tickBox = (form, event) => {
  const cb = $(form, `input[value="${event}"]`);
  cb.checked = true;
  cb.dispatchEvent(new win.Event("change", { bubbles: true }));
};
const submit = async (form) => {
  form.dispatchEvent(new win.Event("submit", { bubbles: true, cancelable: true }));
  await settle();
};

test("error mapping: field errors go under their field, an unknown code shows itself", () => {
  const { classify, fieldOf } = m.logic;
  const f = (code, status, field) => classify({ code, status, field });
  assert.equal(f("webhook.url_blocked", 400, "url"), "url");
  assert.equal(f("input.invalid", 400, "events"), "events");
  assert.equal(f("input.invalid", 400, "url"), "url");
  assert.equal(f("input.invalid", 400), "input");
  assert.equal(f("webhook.key_invalid", 503), "key");
  assert.equal(f("webhook.limit_reached", 409), "limit");
  assert.equal(f("store.not_found", 404), "gone");
  assert.equal(f("network", 0), "network");
  assert.equal(f("auth.forbidden", 403), "forbidden");
  assert.equal(f("something.new", 500), "other");
  assert.deepEqual([fieldOf("url"), fieldOf("events"), fieldOf("key")], ["url", "events", undefined]);
  assert.deepEqual(m.logic.pickEvents(new Set(["post.deleted", "post.published"])), ["post.published", "post.deleted"]);
});

test("each row says how its last delivery went, in words; no delivery yet says so", async () => {
  const text = async (d) => $((await ready({ hooks: [hook(1, "https://a.example.com/x", ["post.published"], true, d)] })).box, ".wh-last").textContent;
  // The time shown is when the delivery was queued, and the line says so.
  const when = /queued Jun 3, 2026/;
  assert.equal(await text(null), T("last_none"));
  const waiting = await text(last("waiting", 0, null, null));
  assert.match(waiting, when);
  assert.match(waiting, /waiting to be sent/);
  assert.match(await text(last("delivered", 1, 204, null)), /delivered \(HTTP 204\)/);
  assert.match(await text(last("delivered", 1, null, null)), /delivered$/);
  assert.match(await text(last("retrying", 2, 503, "status")), /will retry \(attempt 2: the receiver answered with an error, HTTP 503\)/);
  assert.match(await text(last("retrying", 1, null, null)), /being sent now/);
  assert.match(await text(last("failed", 5, null, "timeout", "post.deleted")), new RegExp(`${T("event_deleted")}.*gave up \\(no answer in time\\)`));
  const s = await ready({ hooks: [hook(1, "https://a.example.com/x", ["post.published"], true, last("failed", 5, 410, "status"))] });
  assert.match($(s.box, ".wh-last").textContent, /gave up \(the receiver answered with an error, HTTP 410\)/);
  assert.equal($(s.box, ".wh-last").dataset.state, "failed");
});

test("a webhook on a port other than 443 says in words that nothing is sent, and an enabled one offers Use port 443", async () => {
  const s = await ready({ hooks: [hook(1, "https://a.example.com:8443/x", ["post.published"], true, last("failed", 1, null, "url_blocked")), hook(2, "https://b.example.com:443/y"), hook(3, "https://c.example.com/z"), hook(4, "https://d.example.com:8080/w", ["post.published"], false)] });
  const note = (id) => $(s.box, `.item[data-id="${id}"] .wh-port`);
  const item = (id) => $(s.box, `.item[data-id="${id}"]`);
  assert.equal(note(1).textContent, T("port_refused", { port: "8443" }));
  assert.equal(note(1).dataset.state, "failed", "also in the failure colour, never only in it");
  assert.equal(note(2), null, "443 written out is the allowed port");
  assert.equal(note(3), null);
  assert.ok(btn(item(1), T("port_fix")));
  assert.equal(btn(item(2), T("port_fix")), undefined, "no button where the port is fine");
  // A switched-off one sends nothing anyway: it says so and offers no action.
  assert.equal(note(4).textContent, T("port_refused_off", { port: "8080" }));
  assert.equal(btn(item(4), T("port_fix")), undefined);
  // The switch, New secret and Delete stay.
  assert.ok(btn(item(1), T("delete")));
});

const fixPort = async (s, id = 1) => {
  btn($(s.box, `.item[data-id="${id}"]`), T("port_fix")).click();
  await settle();
  return $(s.box, `.item[data-id="${id}"] .confirm.inline`);
};
const PORTED = () => [hook(1, "https://a.example.com:8443/x?k=1", ["post.published", "post.deleted"]), hook(2, "https://b.example.com/y")];

test("Use port 443 asks first, saying the receiver needs the new secret; cancel sends nothing", async () => {
  const s = await ready({ hooks: PORTED() });
  const pop = await fixPort(s);
  assert.ok(pop.textContent.includes(T("port_fix_title")));
  assert.ok(pop.textContent.includes(T("port_fix_hint", { url: "https://a.example.com/x?k=1" })));
  assert.match(pop.textContent, /new secret/);
  assert.equal(document.querySelector(".pop"), null, "inline, in the row, not a popover over its neighbours");
  assert.equal(shut($(s.box, '.item[data-id="1"] .wh-fix')), true, "in place of the button, which is hidden while it is open");
  btn(pop, "Cancel").click();
  await settle();
  assert.equal(s.writes().length, 0);
  assert.equal($(s.box, ".confirm.inline"), null);
  assert.equal(shut($(s.box, '.item[data-id="1"] .wh-fix')), false, "the button is back");
});

test("Escape closes the Use port 443 question and writes nothing", async () => {
  const s = await ready({ hooks: PORTED() });
  const pop = await fixPort(s);
  pop.dispatchEvent(new win.KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
  await settle();
  assert.equal($(s.box, ".confirm.inline"), null);
  assert.equal(s.writes().length, 0);
  assert.ok($(s.box, '.item[data-id="1"] [data-act="fix-port"]'));
});

test("Use port 443: creates the same address without the port with the same events, then deletes the old, shows the new secret once", async () => {
  const s = await ready({ hooks: PORTED() });
  const pop = await fixPort(s);
  btn(pop, T("port_fix_submit")).click();
  await settle();
  assert.deepEqual(s.writes(), [
    { method: "POST", path: "/api/v1/webhooks", body: { url: "https://a.example.com/x?k=1", events: ["post.published", "post.deleted"] } },
    { method: "DELETE", path: "/api/v1/webhooks/1", body: undefined },
  ]);
  assert.deepEqual([...s.box.querySelectorAll(".item")].map((r) => r.dataset.id).sort(), ["2", "9"], "the old row is gone, the new one listed");
  assert.equal($(s.box, "input[readonly]").value, "whsec_SECRET", "the new secret, shown once");
  assert.equal($(s.box, ".wh-port"), null);
  assert.equal($(s.box, '[role="alert"].auth-alert').textContent, "");
});

test("Use port 443 when the create is refused: nothing changed, the old row stays, no delete is sent, no secret", async () => {
  const s = await ready({ hooks: PORTED(), refuse: { "POST /api/v1/webhooks": { code: "webhook.limit_reached", status: 409, message: "x" } } });
  const pop = await fixPort(s);
  btn(pop, T("port_fix_submit")).click();
  await settle();
  assert.deepEqual(s.writes().map((c) => c.method), ["POST"]);
  assert.ok(pop.textContent.includes(T("port_fix_none")));
  assert.ok(pop.textContent.includes(T("err_limit")));
  assert.deepEqual([...s.box.querySelectorAll(".item")].map((r) => r.dataset.id), ["2", "1"]);
  assert.equal($(s.box, "input[readonly]"), null);
  assert.equal(btn(pop, T("port_fix_submit")).disabled, false, "the owner can try again");
});

test("Use port 443 when the old one cannot be deleted: the new one stays with its secret, the old row says to delete it", async () => {
  const s = await ready({ hooks: PORTED(), refuse: { "DELETE /api/v1/webhooks/1": { code: "storage.failed", status: 500, message: "x" } } });
  const pop = await fixPort(s);
  btn(pop, T("port_fix_submit")).click();
  await settle();
  assert.deepEqual(s.writes().map((c) => c.method), ["POST", "DELETE"]);
  assert.deepEqual([...s.box.querySelectorAll(".item")].map((r) => r.dataset.id).sort(), ["1", "2", "9"]);
  assert.equal($(s.box, "input[readonly]").value, "whsec_SECRET");
  assert.equal($(s.box, '[role="alert"].auth-alert').textContent, T("port_fix_old_left"));
  assert.ok(btn($(s.box, '.item[data-id="1"]'), T("delete")), "its normal Delete is still there");
});

test("offline: Use port 443 is off, and a question left open sends nothing", async () => {
  const s = await ready({ hooks: PORTED() });
  s.go(true);
  assert.equal(btn($(s.box, '.item[data-id="1"]'), T("port_fix")).disabled, true);
  s.go(false);
  const pop = await fixPort(s);
  s.go(true);
  btn(pop, T("port_fix_submit")).click();
  await settle();
  assert.equal(s.writes().length, 0);
});

test("only an https address with an explicit port other than 443 is refused by port", () => {
  const p = m.logic.refusedPort;
  assert.deepEqual(
    ["https://a.example/x", "https://a.example:443/", "https://a.example:8443/", "https://[2606:4700::1111]:22/", "http://127.0.0.1:8788/hook", "not a url"].map(p),
    [null, null, "8443", "22", null, null],
  );
  const w = m.logic.withoutPort;
  assert.deepEqual(["https://a.example:8443/x?k=1", "https://[2606:4700::1111]:22/", "https://a.example/", "http://a.example:80/", "nope"].map(w), ["https://a.example/x?k=1", "https://[2606:4700::1111]/", null, null, null]);
});

test("a very long or unknown error code and event are shown as they are, in a span that may wrap", async () => {
  const code = `new_code_${"x".repeat(300)}`;
  const { box } = await ready({ hooks: [hook(1, "https://a.example.com/x", ["post.published"], true, last("failed", 5, null, code, "post.future"))] });
  const el = $(box, ".wh-last");
  assert.ok(el.textContent.includes(code) && el.textContent.includes("post.future"));
  assert.ok(!$(box, ".wh-last").textContent.includes("undefined"));
});

test("switching a webhook keeps its last delivery on the row", async () => {
  const s = await ready({ hooks: [hook(1, "https://a.example.com/x", ["post.published"], true, last("delivered", 1, 200, null))] });
  $(s.box, ".sw").checked = false;
  $(s.box, ".sw").dispatchEvent(new win.Event("change", { bubbles: true }));
  await settle();
  assert.match($(s.box, ".wh-last").textContent, /delivered \(HTTP 200\)/);
});

test("the last-delivery sentence follows the delivery state", () => {
  const k = (state, status, error) => m.logic.lastKind({ ...last(state, 1, status, error) });
  assert.deepEqual(
    [m.logic.lastKind(null), k("waiting", null, null), k("delivered", 200, null), k("delivered", null, null), k("retrying", 500, "status"), k("retrying", null, null), k("failed", null, "timeout")],
    ["none", "waiting", "delivered_status", "delivered", "retrying", "sending", "failed"],
  );
});

test("lists newest first with events, state and date; the long address is one line with the whole text in its title", async () => {
  const long = `https://example.com/${"a".repeat(300)}`;
  const { box } = await ready({ hooks: [...HOOKS(), hook(3, long)] });
  const rows = [...box.querySelectorAll(".item")];
  assert.deepEqual(rows.map((r) => r.dataset.id), ["3", "2", "1"]);
  assert.equal($(rows[0], ".wh-url").getAttribute("title"), long);
  assert.match($(rows[1], ".pk-meta").textContent, new RegExp(`^${T("event_updated")}, ${T("event_deleted")}\u00a0\u00b7\u00a0${T("state_off")}\u00a0\u00b7\u00a0`));
  assert.equal($(rows[1], ".sw").checked, false);
  assert.equal($(rows[2], ".sw").checked, true);
  assert.match($(rows[2], ".pk-meta").textContent, /2026/);
  // Facts are one line of text; the last delivery is a line of its own.
  assert.equal(rows[2].querySelectorAll(".pk-meta").length, 2);
  assert.equal(rows[2].querySelectorAll(".pk-meta > span").length, 1);
});

test("empty list says what webhooks are for", async () => {
  const { box } = await ready({ hooks: [] });
  assert.equal(box.querySelectorAll(".item").length, 0);
  assert.match($(box, ".empty").textContent, new RegExp(T("empty")));
});

test("a failed list shows the retry state and never the add button", async () => {
  const s = await ready({ refuse: { "GET /api/v1/webhooks": { code: "internal", status: 500 } } });
  assert.ok($(s.box, "[role=alert] .empty"));
  assert.equal(btn(s.head, T("add")).hidden, true);
});

test("Add webhook is in the page header, a primary action; its form opens under the heading, above the list", async () => {
  const s = await ready();
  const add = btn(s.head, T("add"));
  assert.ok(add.classList.contains("primary") && !add.hidden);
  assert.equal(add.getAttribute("aria-label"), T("add"), "named while its label folds away on phones");
  const form = await addForm(s);
  assert.ok(form.compareDocumentPosition($(s.box, ".wh-list")) & win.Node.DOCUMENT_POSITION_FOLLOWING);
  add.click();
  assert.equal(s.box.querySelectorAll("form").length, 1, "a second press opens no second form");
});

test("creating sends the url and the events in API order, shows the secret once, and the row is listed", async () => {
  const s = await ready();
  const form = await addForm(s);
  type($(form, "input[type=url]"), "  https://new.example.com/h  ");
  tickBox(form, "post.deleted");
  tickBox(form, "post.published");
  await submit(form);
  assert.deepEqual(s.writes(), [{ method: "POST", path: "/api/v1/webhooks", body: { url: "https://new.example.com/h", events: ["post.published", "post.deleted"] } }]);
  assert.equal($(s.box, "input[readonly]").value, "whsec_SECRET");
  assert.ok(s.box.textContent.includes(T("secret_once")));
  assert.equal($(s.box, ".item").dataset.id, "9");
  btn(s.box, T("copy")).click();
  await settle();
  assert.equal(copied, "whsec_SECRET");
  btn(s.box, T("done")).click();
  assert.equal($(s.box, "input[readonly]"), null);
  assert.ok(!s.box.textContent.includes("whsec_SECRET"));
});

test("a webhook can ask for waiting comments, named in plain words, and it is sent as comment.pending", async () => {
  const s = await ready();
  const form = await addForm(s);
  assert.ok(form.textContent.includes(T("event_comment_pending")), "the option is offered with its own words");
  type($(form, "input[type=url]"), "https://new.example.com/h");
  tickBox(form, "comment.pending");
  await submit(form);
  assert.deepEqual(s.writes(), [{ method: "POST", path: "/api/v1/webhooks", body: { url: "https://new.example.com/h", events: ["comment.pending"] } }]);
});

test("a webhook can ask for comments that go live and for replies, named in plain words, sent as comment.approved and comment.replied", async () => {
  const s = await ready();
  const form = await addForm(s);
  assert.ok(form.textContent.includes(T("event_comment_approved")), "approved is offered with its own words");
  assert.ok(form.textContent.includes(T("event_comment_replied")), "replied is offered with its own words");
  type($(form, "input[type=url]"), "https://new.example.com/h");
  tickBox(form, "comment.approved");
  tickBox(form, "comment.replied");
  await submit(form);
  assert.deepEqual(s.writes(), [{ method: "POST", path: "/api/v1/webhooks", body: { url: "https://new.example.com/h", events: ["comment.approved", "comment.replied"] } }]);
});

test("an empty address or no event is caught before any call, under its field", async () => {
  const s = await ready();
  const form = await addForm(s);
  await submit(form);
  assert.equal($(form, "#wh-url-err").textContent, T("err_url_empty"));
  assert.equal($(form, "input[type=url]").getAttribute("aria-invalid"), "true");
  type($(form, "input[type=url]"), "https://x.example.com");
  await submit(form);
  assert.equal($(form, "#wh-ev-err").textContent, T("err_events"));
  assert.equal(s.writes().length, 0);
});

test("the server's refusals land under the address, under the events, or in the form's alert", async () => {
  const cases = [
    [{ code: "webhook.url_blocked", status: 400, field: "url" }, "#wh-url-err", T("err_url")],
    [{ code: "input.invalid", status: 400, field: "events" }, "#wh-ev-err", T("err_events")],
    [{ code: "webhook.key_invalid", status: 503 }, ".auth-alert", T("err_key")],
    [{ code: "webhook.limit_reached", status: 409 }, ".auth-alert", T("err_limit")],
    [{ code: "brand.new", status: 500 }, ".auth-alert", T("err_other", { code: "brand.new" })],
  ];
  for (const [error, where, text] of cases) {
    const s = await ready({ refuse: { "POST /api/v1/webhooks": error } });
    const form = await addForm(s);
    type($(form, "input[type=url]"), "https://x.example.com");
    tickBox(form, "post.updated");
    await submit(form);
    assert.equal($(form, where).textContent, text, error.code);
    assert.equal($(s.box, "input[readonly]"), null, "no secret on a refusal");
    assert.equal(s.box.querySelectorAll(".item").length, 2, "nothing was added");
  }
});

test("the switch sends PATCH and keeps the row; a refusal puts it back", async () => {
  const s = await ready();
  const sw = () => $(s.box.querySelector('.item[data-id="2"]'), ".sw");
  sw().checked = true;
  sw().dispatchEvent(new win.Event("change", { bubbles: true }));
  await settle();
  assert.deepEqual(s.writes(), [{ method: "PATCH", path: "/api/v1/webhooks/2", body: { enabled: true } }]);
  assert.equal(sw().checked, true);
  assert.match($(s.box.querySelector('.item[data-id="2"]'), ".pk-meta").textContent, new RegExp(T("state_on")));

  const f = await ready({ refuse: { "PATCH /api/v1/webhooks/1": { code: "internal", status: 500 } } });
  const sw1 = $(f.box.querySelector('.item[data-id="1"]'), ".sw");
  sw1.checked = false;
  sw1.dispatchEvent(new win.Event("change", { bubbles: true }));
  await settle();
  assert.equal($(f.box.querySelector('.item[data-id="1"]'), ".sw").checked, true);
  assert.match($(f.box, ".auth-alert").textContent, /internal/);
});

test("the whole 44 px area around a switch toggles it, not only the 36x20 knob", async () => {
  const s = await ready();
  const row = s.box.querySelector('.item[data-id="2"]');
  const hit = $(row, ".sw-hit");
  assert.equal(hit.tagName, "LABEL", "a span around the switch would look tappable but do nothing");
  hit.click();
  await settle();
  assert.deepEqual(s.writes(), [{ method: "PATCH", path: "/api/v1/webhooks/2", body: { enabled: true } }]);
});

test("delete asks first; confirming sends DELETE and drops the row; cancel sends nothing", async () => {
  const s = await ready();
  btn(s.box.querySelector('.item[data-id="1"]'), T("delete")).click();
  await settle();
  assert.match(document.querySelector(".pop, .confirm.inline").textContent, /a\.example\.com/);
  btn(document.querySelector(".pop, .confirm.inline"), "Cancel")?.click();
  assert.equal(s.writes().length, 0);
  btn(s.box.querySelector('.item[data-id="1"]'), T("delete")).click();
  await settle();
  btn(document.querySelector(".pop, .confirm.inline"), T("delete_submit")).click();
  await settle();
  assert.deepEqual(s.writes(), [{ method: "DELETE", path: "/api/v1/webhooks/1", body: undefined }]);
  assert.deepEqual([...s.box.querySelectorAll(".item")].map((r) => r.dataset.id), ["2"]);
});

test("a webhook that is already gone (404): the row goes, the list is read again", async () => {
  const s = await ready({ refuse: { "PATCH /api/v1/webhooks/1": { code: "store.not_found", status: 404 } } });
  const sw = $(s.box.querySelector('.item[data-id="1"]'), ".sw");
  sw.checked = false;
  sw.dispatchEvent(new win.Event("change", { bubbles: true }));
  await settle();
  assert.equal(s.calls.filter((c) => c.method === "GET").length, 2);
});

test("offline: the list stays, every control that writes is off and the reason shows; back online it all returns", async () => {
  const s = await ready({ offline: true });
  const writers = () => [...s.box.querySelectorAll(".item .sw, .item [data-act]"), btn(s.head, T("add"))];
  assert.ok(writers().length >= 5);
  assert.ok(writers().every((b) => b.disabled));
  assert.equal($(s.box, "p[hidden]"), null);
  s.go(false);
  assert.ok(writers().every((b) => !b.disabled));
  assert.ok($(s.box, "p.hint[hidden]"));
});

const rotate = async (s, id) => {
  btn(s.box.querySelector(`.item[data-id="${id}"]`), T("rotate")).click();
  await settle();
  return document.querySelector(".pop, .confirm.inline");
};

test("new secret asks first and says the receiver rejects deliveries until updated; cancel sends nothing", async () => {
  const s = await ready();
  const pop = await rotate(s, 1);
  assert.match(pop.textContent, new RegExp(T("rotate_title").replace("?", "\\?")));
  assert.ok(pop.textContent.includes(T("rotate_hint", { url: "https://a.example.com/x" })));
  assert.ok(pop.textContent.includes("The receiving service will reject deliveries until you paste the new secret there."));
  btn(pop, "Cancel").click();
  await settle();
  assert.equal(s.writes().length, 0);
  assert.equal($(s.box, "input[readonly]"), null);
});

test("confirming a new secret posts once, shows it once with Copy like after create, and keeps the row and its last delivery", async () => {
  const s = await ready({ hooks: [hook(1, "https://a.example.com/x", ["post.published"], false, last("delivered", 1, 204, null)), hook(2, "https://b.example.com/y")] });
  btn(await rotate(s, 1), T("rotate_submit")).click();
  await settle();
  assert.deepEqual(s.writes(), [{ method: "POST", path: "/api/v1/webhooks/1/secret", body: undefined }]);
  assert.equal(document.querySelector(".pop, .confirm.inline"), null, "the confirm closed");
  assert.equal($(s.box, "input[readonly]").value, "whsec_NEW");
  assert.equal(s.box.querySelectorAll("input[readonly]").length, 1);
  assert.ok(s.box.textContent.includes(T("secret_once")));
  assert.ok(s.box.textContent.includes(T("secret_title", { host: "a.example.com" })));
  const row = s.box.querySelector('.item[data-id="1"]');
  assert.match($(row, ".wh-last").textContent, /delivered \(HTTP 204\)/);
  assert.equal($(row, ".sw").checked, false);
  assert.deepEqual([...s.box.querySelectorAll(".item")].map((r) => r.dataset.id), ["2", "1"]);
  btn(s.box, T("copy")).click();
  await settle();
  assert.equal(copied, "whsec_NEW");
  btn(s.box, T("done")).click();
  assert.ok(!s.box.textContent.includes("whsec_NEW"), "shown once: gone after done");
});

test("a refused new secret says why in the confirm, shows no secret; a bad key gets its own words", async () => {
  for (const [error, text] of [
    [{ code: "webhook.key_invalid", status: 503 }, T("err_key")],
    [{ code: "internal", status: 500 }, T("err_other", { code: "internal" })],
    [{ code: "network", status: 0 }, T("err_network")],
  ]) {
    const s = await ready({ refuse: { "POST /api/v1/webhooks/1/secret": error } });
    const pop = await rotate(s, 1);
    btn(pop, T("rotate_submit")).click();
    await settle();
    assert.equal($(pop, ".auth-alert").textContent, text, error.code);
    assert.equal($(s.box, "input[readonly]"), null);
    assert.equal(s.box.querySelectorAll(".item").length, 2);
    m.closePop(false);
  }
});

test("a new secret for a webhook already gone (404): the row goes, the list is read again, no secret", async () => {
  const s = await ready({ refuse: { "POST /api/v1/webhooks/1/secret": { code: "store.not_found", status: 404 } } });
  btn(await rotate(s, 1), T("rotate_submit")).click();
  await settle();
  assert.equal(document.querySelector(".pop, .confirm.inline"), null);
  assert.equal(s.calls.filter((c) => c.method === "GET").length, 2);
  assert.equal($(s.box, "input[readonly]"), null);
});

test("offline: New secret is off, and a confirm left open sends nothing", async () => {
  const s = await ready();
  const pop = await rotate(s, 1);
  s.go(true);
  assert.ok([...s.box.querySelectorAll('[data-act="rotate"]')].every((b) => b.disabled));
  btn(pop, T("rotate_submit")).click();
  await settle();
  assert.equal(s.writes().length, 0);
});

test("help: the add form's address and events are described and the help does not repeat the hint", async () => {
  const s = await ready();
  const form = await addForm(s);
  assert.deepEqual(helpProblems(form), []);
  assert.equal(form.querySelectorAll("button.help-btn").length, 2);
  assert.match($(form, "#wh-new-url").getAttribute("aria-describedby"), /wh-new-url-hint wh-new-url-help/);
});
