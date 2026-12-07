// Settings > Update (web/admin/src/update) in happy-dom against a fake Api: versions and notes, each blocked
// reason, the one-step-per-request loop, the token that never leaves memory, a dropped connection and
// Continue, failure before and after the canary (Roll back only after), the remember switch and who sees the entry.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";
import { helpProblems } from "./help-check.mjs";

const win = new Window({ url: "http://localhost/admin/settings/update" });
for (const k of ["document", "Node", "HTMLElement", "addEventListener", "removeEventListener", "requestAnimationFrame"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
for (const k of ["localStorage", "sessionStorage"]) Object.defineProperty(globalThis, k, { value: win[k], configurable: true, writable: true });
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
const T = (k, vars = {}) => en[`admin.update.${k}`].replace(/\{(\w+)\}/g, (_, n) => vars[n]);

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { mountUpdate } from ${JSON.stringify(src("update/index.ts"))};
      export * as logic from ${JSON.stringify(src("update/logic.ts"))};
      export { settingsNav } from ${JSON.stringify(src("settings.ts"))};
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
await m.loadExtra();

const tick = () => new Promise((r) => setTimeout(r, 0));
const settle = async () => {
  for (let i = 0; i < 8; i++) await tick();
};
const SECRET = "cf-secret-token-0123";
const NOTES = '<h2>Fixes</h2><ul><li>Faster feeds</li></ul><p><a href="https://example.com/x">More</a></p>';
const info = (over = {}) => ({
  running: { version: "0.1.1", version_id: "v-old" },
  latest: { version: "0.1.2", published_at: Date.UTC(2026, 11, 8), url: "https://example.com/r", notes_html: NOTES },
  available: true,
  blocked: null,
  error: null,
  min_from: null,
  remember_token: false,
  batch_files: 5,
  run: null,
  ...over,
});
const FLOW = [
  ["verify_sums", {}],
  ["fetch_blob", {}],
  ["upload_assets", { files_done: 5, files_total: 20 }],
  ["bookmark", {}],
  ["migrate", { migration: "0035_x.sql" }],
  ["upload_version", {}],
  ["deploy_canary", {}],
  ["health", {}],
  ["promote", {}],
  ["cleanup", {}],
];
const runAt = (i, over = {}) => ({
  id: "r1",
  version: "0.1.2",
  from_version: "0.1.1",
  step: FLOW[i][0],
  index: i,
  total: FLOW.length,
  status: "running",
  detail: FLOW[i][1],
  error: null,
  bookmark: i >= 3 ? "bm-0123" : null,
  previous_version_id: i >= 6 ? "v-old" : null,
  ...over,
});

/**
 * The server in a box. `failAt` fails that step index (the answer is a failed run); `dropAt` makes the call
 * for that step index fail with no answer, once; `hold` makes a call wait until released.
 */
function setup({ i = info(), dropStart = false, failAt = -1, failCode = "health_failed", dropAt = -1, offline = false, role = "owner" } = {}) {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en });
  m.closePop(false);
  document.body.replaceChildren();
  localStorage.clear();
  let off = offline;
  let at = i.run ? FLOW.findIndex((f) => f[0] === i.run.step) : -1;
  let dropped = false;
  let remembered = i.remember_token;
  const calls = [];
  let gate;
  const api = {
    call: async (method, path, body) => {
      calls.push({ method, path, body: body === undefined ? undefined : structuredClone(body) });
      if (gate) await gate;
      const key = `${method} ${path}`;
      if (key === "GET /api/v1/update") return { ok: true, value: { ...i, remember_token: remembered } };
      if (key === "PUT /api/v1/update/token") {
        remembered = body.remember;
        return { ok: true, value: { remember_token: remembered } };
      }
      if (key !== "POST /api/v1/update/run") throw new Error(`unexpected ${key}`);
      if (!remembered && !body.token) return { ok: false, error: { code: "update.token_missing", status: 400 } };
      switch (body.action) {
        case "start":
          if (dropStart) return { ok: false, error: { code: "network", status: 0 } };
          at = 0;
          break;
        case "next":
          if (dropAt === at + 1 && !dropped) {
            dropped = true;
            return { ok: false, error: { code: "network", status: 0 } };
          }
          at++;
          break;
        case "cancel":
          return { ok: true, value: runAt(at, { status: "cancelled" }) };
        case "rollback":
          return { ok: true, value: runAt(at, { status: "rolled_back" }) };
      }
      if (at === failAt) return { ok: true, value: runAt(at, { status: "failed", error: { code: failCode, step: FLOW[at][0], detail: "x" } }) };
      if (at >= FLOW.length) return { ok: true, value: runAt(FLOW.length - 1, { status: "done", index: FLOW.length }) };
      return { ok: true, value: runAt(at) };
    },
  };
  const page = document.createElement("div");
  document.body.append(page);
  let reloaded = 0;
  m.mountUpdate(page, api, { offline: () => off, reload: () => reloaded++ });
  return {
    box: page,
    calls,
    runs: () => calls.filter((c) => c.path === "/api/v1/update/run"),
    reloaded: () => reloaded,
    hold: () => {
      let release;
      gate = new Promise((r) => (release = r));
      return () => {
        gate = undefined;
        release();
      };
    },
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
const paste = (s, v = SECRET) => {
  const f = $(s.box, "#upd-token");
  f.value = v;
  f.dispatchEvent(new win.Event("input", { bubbles: true }));
};
const updateBtn = (s) => btn(s.box, T("start", { version: "0.1.2" }));
const leaks = () => {
  const found = [];
  for (const store of [localStorage, sessionStorage]) for (let k = 0; k < store.length; k++) if (`${store.key(k)}${store.getItem(store.key(k))}`.includes(SECRET)) found.push("storage");
  for (const el of document.querySelectorAll("*")) for (const a of el.attributes) if (a.value.includes(SECRET)) found.push(`${el.tagName}[${a.name}]`);
  if (location.href.includes(SECRET)) found.push("url");
  return found;
};

test("logic: what a run state allows", () => {
  const { canCancel, canRollback, percent } = m.logic;
  assert.equal(canCancel(runAt(4)), true);
  assert.equal(canCancel(runAt(6)), false, "from the canary on, the new version may be live");
  assert.equal(canRollback(runAt(7, { status: "failed", error: { code: "health_failed", step: "health" } })), true);
  assert.equal(canRollback(runAt(4, { status: "failed", previous_version_id: "v-old", error: { code: "migration_failed", step: "migrate" } })), false);
  assert.equal(canRollback(runAt(7, { status: "failed", previous_version_id: null })), false);
  assert.equal(percent(runAt(4)), 40);
  assert.equal(percent(runAt(9, { status: "done" })), 100);
  assert.equal(percent(runAt(2)), 23, "step 2 of 10 plus a quarter of it (5 of 20 files)");

});

test("shows the running and the new version with its date and notes; the form is described", async () => {
  const s = await ready();
  assert.match(s.box.textContent, new RegExp(T("current", { version: "0.1.1" })));
  assert.match(s.box.textContent, /Version 0\.1\.2 is ready/);
  assert.match(s.box.textContent, /Dec 8, 2026/);
  assert.equal($(s.box, ".upd-notes h2").textContent, "Fixes");
  assert.equal($(s.box, ".upd-notes a").getAttribute("rel"), "noopener noreferrer");
  assert.ok(updateBtn(s));
  const f = $(s.box, "#upd-token");
  assert.equal(f.type, "password");
  assert.equal(f.getAttribute("autocomplete"), "off");
  assert.equal(f.getAttribute("spellcheck"), "false");
  assert.match(s.box.textContent, /Workers Scripts Edit and D1 Edit/);
  assert.equal($(s.box, 'a[href="https://dash.cloudflare.com/profile/api-tokens"]').getAttribute("rel"), "noopener noreferrer");
  assert.deepEqual(helpProblems(s.box), []);
  assert.equal($(s.box, "#upd-remember").checked, false, "remember is off by default");
  assert.equal(s.runs().length, 0);
});

test("nothing newer reads as one calm line, also when the release is older or the same", async () => {
  for (const o of [{ available: false, latest: null }, { available: false, blocked: "same" }, { available: false, blocked: "older" }]) {
    const s = await ready({ i: info(o) });
    assert.match(s.box.textContent, new RegExp(T("up_to_date")));
    assert.equal($(s.box, "#upd-token"), null);
    assert.equal(s.box.textContent.includes("Version 0.1.2 is ready"), false);
  }
});

test("a blog deployed before the updater says to run blog deploy once", async () => {
  const s = await ready({ i: info({ available: true, blocked: "needs_deploy" }) });
  assert.match(s.box.textContent, /Run blog deploy once from your computer/);
  assert.equal(updateBtn(s), undefined);
});

test("each blocked reason says one plain thing and offers no Update button", async () => {
  for (const [blocked, text] of [["min_from", T("blocked_min_from")], ["no_pack", T("blocked_tool")], ["format", T("blocked_tool")]]) {
    const s = await ready({ i: info({ available: true, blocked, min_from: "0.1.1" }) });
    assert.match(s.box.textContent, new RegExp(text.replace(/[.?]/g, "\\$&")));
    assert.ok($(s.box, `a[href^="https://github.com/"]`), "a link to how to update with the tool");
    assert.equal(updateBtn(s), undefined);
    assert.equal($(s.box, "#upd-token"), null);
  }
  const s = await ready({ i: info({ available: false, latest: null, blocked: "github_unreachable" }) });
  assert.match(s.box.textContent, /Couldn't check/);
  const before = s.calls.length;
  btn(s.box, T("check_again")).click();
  await settle();
  assert.equal(s.calls.length, before + 1);
  assert.equal(s.calls.at(-1).path, "/api/v1/update");
});

test("start sends the token and version, then next until done; the token never lands in storage or attributes", async () => {
  const s = await ready();
  paste(s);
  updateBtn(s).click();
  const seen = [];
  const peek = setInterval(() => seen.push(...leaks()), 0);
  await settle();
  await settle();
  clearInterval(peek);
  const runs = s.runs();
  assert.deepEqual(runs[0].body, { action: "start", version: "0.1.2", token: SECRET });
  assert.ok(runs.slice(1).every((r) => r.body.action === "next" && r.body.token === SECRET));
  assert.equal(runs.length, FLOW.length + 1, "one step per call");
  assert.match(s.box.textContent, new RegExp(T("done", { version: "0.1.2" })));
  assert.deepEqual([...seen, ...leaks()], []);
  assert.equal($(s.box, "#upd-token"), null, "the field is gone with the run");
  assert.equal(document.body.innerHTML.includes(SECRET), false);
  btn(s.box, T("reload")).click();
  assert.equal(s.reloaded(), 1);
});

test("progress shows the bar and the step in plain words", async () => {
  const s = await ready();
  paste(s);
  const release = s.hold();
  updateBtn(s).click();
  await settle();
  release();
  const gone = s.hold(); // stop after the first step answers
  await tick();
  await tick();
  const bar = $(s.box, '[role="progressbar"]');
  assert.ok(bar, "a progress bar while running");
  assert.equal(bar.getAttribute("aria-valuenow") !== null, true);
  assert.match($(s.box, ".upd-step").textContent, /Checking the signature|Downloading the update/);
  gone();
  await settle();
});

test("a step shows its detail: files so far and the migration's file name", async () => {
  const s = await ready({ i: info({ run: runAt(2) }) });
  assert.match($(s.box, ".upd-step").textContent, /Uploading files 5 of 20/);
  const t2 = await ready({ i: info({ run: runAt(4) }) });
  assert.match($(t2.box, ".upd-step").textContent, /Updating the database \(0035_x\.sql\)/);
  assert.equal($(t2.box, '[role="progressbar"]').getAttribute("aria-valuenow"), "40");
});

test("no token: nothing is sent and the field says why", async () => {
  const s = await ready();
  updateBtn(s).click();
  await settle();
  assert.equal(s.runs().length, 0);
  assert.equal($(s.box, "#upd-token-err").textContent, T("token_empty"));
  assert.equal($(s.box, "#upd-token-err").hidden, false);
});

test("a dropped connection keeps the run; Continue sends next and finishes", async () => {
  const s = await ready({ dropAt: 3 });
  paste(s);
  updateBtn(s).click();
  await settle();
  assert.match(s.box.textContent, /Lost the connection\. Your blog is still on version 0\.1\.1/);
  const cont = btn(s.box, T("continue"));
  assert.ok(cont);
  assert.equal($(s.box, "#upd-token"), null, "the run still holds the token");
  const n = s.runs().length;
  cont.click();
  await settle();
  await settle();
  assert.equal(s.runs()[n].body.action, "next");
  assert.equal(s.runs()[n].body.token, SECRET);
  assert.match(s.box.textContent, new RegExp(T("done", { version: "0.1.2" })));
});

test("a start that never got an answer shows the loss and the form again, with nothing to continue", async () => {
  const s = await ready({ dropStart: true });
  paste(s);
  updateBtn(s).click();
  await settle();
  assert.match(s.box.textContent, /Lost the connection\. Your blog is still on version 0\.1\.1\. Try again/);
  assert.equal(btn(s.box, T("continue")), undefined);
  assert.ok(updateBtn(s));
  assert.deepEqual(leaks().filter((x) => x === "storage" || x === "url"), []);
});

test("a run already going when the page opens shows its progress and Continue; it needs the token again", async () => {
  const s = await ready({ i: info({ run: runAt(1) }) });
  assert.match(s.box.textContent, /An update to version 0\.1\.2 is in progress/);
  assert.ok($(s.box, '[role="progressbar"]'));
  btn(s.box, T("continue")).click();
  await settle();
  assert.equal(s.runs().length, 0, "no token yet, no request");
  paste(s);
  btn(s.box, T("continue")).click();
  await settle();
  await settle();
  assert.equal(s.runs()[0].body.action, "next");
  assert.match(s.box.textContent, new RegExp(T("done", { version: "0.1.2" })));
});

test("a failure after the canary offers Roll back, the restore point and the command; Roll back sends rollback", async () => {
  const s = await ready({ failAt: 7 });
  paste(s);
  updateBtn(s).click();
  await settle();
  await settle();
  assert.match(s.box.textContent, new RegExp(T("err_health_failed")));
  assert.match(s.box.textContent, /It stopped at: Testing the new version/);
  assert.equal($(s.box, ".upd-bar"), null);
  assert.equal($(s.box, 'input[aria-label="Database restore point"]').value, "blog rollback --db bm-0123");
  btn(s.box, T("copy")).click();
  await settle();
  assert.equal(copied, "blog rollback --db bm-0123");
  btn(s.box, T("rollback")).click();
  await settle();
  const last = s.runs().at(-1).body;
  assert.deepEqual(last, { action: "rollback", token: SECRET });
  assert.match(s.box.textContent, /Rolled back\. Your blog is on version 0\.1\.1 again/);
  assert.deepEqual(leaks(), []);
});

test("the roll back sentence depends on the failed step: canary and health reached nobody, promote did", async () => {
  const s = await ready({ failAt: 7 });
  paste(s);
  updateBtn(s).click();
  await settle();
  await settle();
  assert.match(s.box.textContent, /No visitor saw the new version\. Roll back to remove it and stay on version 0\.1\.1\./);
  assert.equal(s.box.textContent.includes("already reached"), false);
  const p = await ready({ failAt: 8 });
  paste(p);
  updateBtn(p).click();
  await settle();
  await settle();
  assert.match(p.box.textContent, /The new version already reached some visitors/);
  assert.equal(p.box.textContent.includes("No visitor saw"), false);
});

test("a failure before the canary has no Roll back; it says what went wrong and offers Try again", async () => {
  const s = await ready({ failAt: 4, failCode: "migration_failed" });
  paste(s);
  updateBtn(s).click();
  await settle();
  await settle();
  assert.match(s.box.textContent, new RegExp(T("err_migration_failed")));
  assert.equal(btn(s.box, T("rollback")), undefined);
  assert.ok(btn(s.box, T("start_again")));
  assert.equal(btn(s.box, T("cancel")), undefined);
  assert.ok($(s.box, 'input[aria-label="Database restore point"]'), "the restore point is shown once there is one");
  assert.equal($(s.box, "#upd-token") !== null, true, "the token was dropped with the run, so it is asked again");
  assert.equal($(s.box, "#upd-token").value, "");
});

test("an unknown error code is shown inside a plain sentence", async () => {
  const s = await ready({ failAt: 1, failCode: "brand_new_code" });
  paste(s);
  updateBtn(s).click();
  await settle();
  assert.match(s.box.textContent, /The update failed \(brand_new_code\)/);
});

test("Cancel before the canary sends cancel with the next request", async () => {
  const s = await ready();
  paste(s);
  const release = s.hold();
  updateBtn(s).click();
  await tick();
  const cancel = btn(s.box, T("cancel"));
  assert.ok(cancel, "Cancel is offered while a step before the canary runs");
  cancel.click();
  release();
  await settle();
  await settle();
  assert.equal(s.runs().at(-1).body.action, "cancel");
  assert.match(s.box.textContent, /The update was cancelled\. Your blog is still on version 0\.1\.1/);
});

test("remember: needs a token, asks plainly, then PUTs with remember true; Forget sends remember false", async () => {
  const s = await ready();
  $(s.box, "#upd-remember").checked = true;
  $(s.box, "#upd-remember").dispatchEvent(new win.Event("change", { bubbles: true }));
  await settle();
  assert.equal(s.calls.filter((c) => c.method === "PUT").length, 0);
  assert.equal($(s.box, "#upd-remember").checked, false);
  assert.equal($(s.box, "#upd-token-err").hidden, false);
  paste(s);
  $(s.box, "#upd-remember").checked = true;
  $(s.box, "#upd-remember").dispatchEvent(new win.Event("change", { bubbles: true }));
  await settle();
  const ask = document.querySelector(".pop, .confirm.inline");
  assert.match(ask.textContent, /separate Cloudflare account just for the blog/);
  assert.match(ask.textContent, /can change every Worker and database/);
  assert.equal(s.calls.filter((c) => c.method === "PUT").length, 0, "nothing is saved before the answer");
  btn(ask, "Cancel").click();
  await settle();
  assert.equal($(s.box, "#upd-remember").checked, false);
  $(s.box, "#upd-remember").checked = true;
  $(s.box, "#upd-remember").dispatchEvent(new win.Event("change", { bubbles: true }));
  await settle();
  btn(document.querySelector(".pop, .confirm.inline"), T("remember_confirm")).click();
  await settle();
  const puts = s.calls.filter((c) => c.method === "PUT");
  assert.deepEqual(puts.map((c) => c.body), [{ token: SECRET, remember: true }]);
  assert.match(s.box.textContent, new RegExp(T("remembered")));
  assert.equal($(s.box, "#upd-token").closest("[hidden]") !== null, true, "the field is hidden while the saved token is used");
  assert.deepEqual(leaks(), []);
  // With a saved token an update needs no token in the request.
  updateBtn(s).click();
  await settle();
  await settle();
  assert.deepEqual(s.runs()[0].body, { action: "start", version: "0.1.2" });
  assert.ok(s.runs().slice(1).every((r) => r.body.token === undefined));
});

test("forget sends remember false and brings the field back", async () => {
  const s = await ready({ i: info({ remember_token: true }) });
  assert.match(s.box.textContent, new RegExp(T("remembered")));
  btn(s.box, T("forget")).click();
  await settle();
  assert.deepEqual(s.calls.filter((c) => c.method === "PUT").map((c) => c.body), [{ remember: false }]);
  assert.equal($(s.box, "#upd-token").closest("[hidden]"), null);
});

test("while a run goes, leaving the page asks first; once it ends it does not", async () => {
  const s = await ready();
  paste(s);
  const release = s.hold();
  updateBtn(s).click();
  await tick();
  const e = new win.Event("beforeunload", { cancelable: true });
  win.dispatchEvent(e);
  assert.equal(e.defaultPrevented, true);
  release();
  await settle();
  await settle();
  const after = new win.Event("beforeunload", { cancelable: true });
  win.dispatchEvent(after);
  assert.equal(after.defaultPrevented, false);
});

test("the loop stops when the screen is gone", async () => {
  const s = await ready();
  paste(s);
  const release = s.hold();
  updateBtn(s).click();
  await tick();
  s.box.replaceChildren();
  release();
  await settle();
  assert.equal(s.runs().length, 1, "no step after the screen left");
});

test("offline: nothing can be sent until the connection is back", async () => {
  const s = await ready({ offline: true });
  assert.equal(updateBtn(s).disabled, true);
  assert.equal($(s.box, "p.hint:not([hidden])").textContent.length > 0, true);
  s.go(false);
  assert.equal(updateBtn(s).disabled, false);
});

test("only the owner has the Update entry in the settings list", () => {
  const owner = [...m.settingsNav("owner", "general").querySelectorAll("a")].map((a) => a.getAttribute("href"));
  assert.ok(owner.includes("/admin/settings/update"));
  assert.equal(m.settingsNav("writer", "general").querySelectorAll("a").length, 0);
  assert.equal([...m.settingsNav("admin", "general").querySelectorAll("a")].some((a) => a.getAttribute("href") === "/admin/settings/update"), false);
});
