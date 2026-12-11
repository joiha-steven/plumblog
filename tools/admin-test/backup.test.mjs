// The weekly backup's status in the admin (web/admin/src/backup/index.ts) in happy-dom against a fake Api:
// the plugin row's line and the Posts warning for each state the API answers, and a failed read.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/" });
for (const k of ["document", "Node", "HTMLElement"]) Object.defineProperty(globalThis, k, { value: win[k], configurable: true, writable: true });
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
    contents: `export * from ${JSON.stringify(src("backup/index.ts"))};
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
m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en }, async () => ({ messages: {}, fallback: {} }));

const NOW = Math.floor(Date.now() / 1000);
const OK = { at: NOW - 2 * 86_400, run: "20261208T032000Z", bytes: 54_300_000, parts: 102, encrypted: false };
const ON = { enabled: true, in_progress: null, last_ok: OK, last_error: null, stale: false };
const FAILED = { ...ON, last_error: { at: NOW - 3600, code: "backup.verify_failed" } };
const STATES = {
  off: { ...FAILED, enabled: false, stale: false },
  never: { ...ON, last_ok: null },
  progress: { ...ON, in_progress: { phase: "dump", parts: 37, checked: 0, started_at: NOW - 5400 } },
  verify: { ...ON, in_progress: { phase: "verify", parts: 102, checked: 64, started_at: NOW - 9 * 3600 } },
  healthy: ON,
  failed: FAILED,
  retrying: { ...FAILED, in_progress: { phase: "dump", parts: 3, checked: 0, started_at: NOW - 600 } },
  stale: { ...ON, last_ok: { ...OK, at: NOW - 12 * 86_400 }, stale: true },
};
const api = (r) => ({ call: async (method, path) => (assert.deepEqual([method, path], ["GET", "/api/v1/backup"]), r) });
const ok = (name) => api({ ok: true, value: STATES[name] });
const failedRead = api({ ok: false, error: { code: "internal", status: 500 } });
const quiet = async (f) => {
  const was = console.error;
  console.error = () => undefined;
  try {
    return await f();
  } finally {
    console.error = was;
  }
};

async function note(a) {
  const line = document.createElement("div");
  line.hidden = true;
  await m.mountNote(line, a);
  return line;
}
async function banner(a) {
  const slot = document.createElement("div");
  slot.hidden = true;
  await m.mountBanner(slot, a);
  return slot;
}

test("plugin off: no line on the row and no warning, even with a failure stored", async () => {
  assert.equal((await note(ok("off"))).hidden, true);
  const slot = await banner(ok("off"));
  assert.equal(slot.hidden, true);
  assert.equal(slot.childElementCount, 0);
});

test("on, never run: says the first copy is coming, no warning", async () => {
  const line = await note(ok("never"));
  assert.equal(line.hidden, false);
  assert.equal(line.textContent, en["admin.backup.note_none"]);
  assert.equal((await banner(ok("never"))).hidden, true);
});

test("in progress: parts written, then parts read back; no warning", async () => {
  assert.match((await note(ok("progress"))).textContent, /Backing up now \(started .+\): 37 parts saved so far\.Last backup: /);
  assert.match((await note(ok("verify"))).textContent, /64 of 102 parts read back/);
  assert.equal((await banner(ok("progress"))).hidden, true);
});

test("healthy: the last good copy's time and size, no warning", async () => {
  const line = await note(ok("healthy"));
  assert.match(line.textContent, /^Last backup: .+, 52\sMB\.$/);
  assert.equal(line.querySelectorAll("span").length, 1);
  assert.equal((await banner(ok("healthy"))).hidden, true);
});

test("encrypted: the last good copy says it is encrypted", async () => {
  const line = await note(api({ ok: true, value: { ...ON, last_ok: { ...OK, encrypted: true } } }));
  assert.match(line.textContent, /^Last backup: .+, 52\sMB, encrypted\.$/);
});

test("failed: a plain warning on Posts with what to do, and the reason on the row", async () => {
  const slot = await banner(ok("failed"));
  assert.equal(slot.hidden, false);
  const b = slot.querySelector(".banner.warn");
  assert.equal(b.dataset.backup, "failed");
  assert.equal(b.getAttribute("role"), "status");
  assert.match(b.textContent, /The weekly backup failed \(.+\)\. The copy did not match the site when it was read back\./);
  assert.equal(b.querySelector("code").textContent, "blog backup");
  assert.equal(b.querySelector("a.btn").getAttribute("href"), "/admin/settings/log");
  assert.match((await note(ok("failed"))).textContent, /The last backup failed \(.+\)\. The copy did not match/);
});

test("a failure followed by a new run under way: no warning while it retries", async () => {
  assert.equal((await banner(ok("retrying"))).hidden, true);
  assert.doesNotMatch((await note(ok("retrying"))).textContent, /failed/);
});

test("stale: the warning says no copy in 9 days", async () => {
  const b = (await banner(ok("stale"))).querySelector(".banner.warn");
  assert.equal(b.dataset.backup, "stale");
  assert.match(b.textContent, new RegExp(en["admin.backup.banner_stale"].replace(/[.()]/g, "\\$&")));
  assert.match((await note(ok("stale"))).textContent, /more than 9 days/);
});

test("an unknown code reads as the plain failure", () => {
  const b = m.banner({ ...FAILED, last_error: { at: NOW, code: "backup.something_new" } });
  assert.match(b.textContent, new RegExp(en["admin.backup.reason_failed"].replace(/\./g, "\\.")));
});

test("a failed read: the row says so, Posts shows nothing", async () => {
  const line = await quiet(() => note(failedRead));
  assert.equal(line.hidden, false);
  assert.equal(line.textContent, en["admin.backup.note_unread"]);
  assert.equal((await quiet(() => banner(failedRead))).hidden, true);
});
