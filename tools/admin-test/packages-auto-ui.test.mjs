// The row's switch "Update patch versions automatically" (web/admin/src/packages/auto.ts) in happy-dom against a fake Api: one switch on the
// row in use, saved at once as the whole list of switched-on packages, following the server's list, undone with a notice when the save fails,
// and nothing sent offline.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/settings/appearance" });
for (const k of ["document", "Node", "HTMLElement", "Blob", "File", "addEventListener", "removeEventListener", "requestAnimationFrame"]) {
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
    if (kv) en[`${section}.${kv[1]}`] = kv[2].replace(/\\"/g, '"').replace(/\\u00a0/g, "\u00a0");
  }
}

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { mountPackages } from ${JSON.stringify(src("packages/index.ts"))};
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

const settle = async () => {
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
};
const NEWS = "Fixed the footer.\nNew: dark mode.\n<script>window.pwned = 1</script><b>bold</b>";
const OFFER = { version: "1.3.0", size: 2 * 1024 * 1024, changelog: NEWS };
const row = (id, version, status, signed = true, update) => ({ kind: "theme", id, version, hash: "a".repeat(64), status, installed_at: 1, signed, ...(update ? { update } : {}) });
const ROWS = [row("ink/paper", "1.2.0", "active", true, OFFER), row("ink/paper", "1.1.0", "previous"), row("studio/harbor", "0.3.0", "installed", false)];
const AFTER = [row("ink/paper", "1.3.0", "active"), row("ink/paper", "1.2.0", "previous"), row("ink/paper", "1.1.0", "installed"), ROWS[2]];
const SAVE = "PUT /api/v1/settings/package_auto_update";
const no = (code, status, extra = {}) => ({ ok: false, error: { code, status, ...extra } });

/** Mounts the panel over `rows`; `answers[UPDATE]` is a list of answers given in turn (a function: called, to hold one). */
async function mount(rows = ROWS, answers = [], { offline = false, kind = "theme" } = {}) {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en }, async () => ({ messages: {}, fallback: {} }));
  m.closePop(false);
  document.body.replaceChildren();
  const calls = [];
  const changed = { n: 0 };
  const api = {
    call: async (method, path, body) => {
      calls.push([method, path, body]);
      if (method === "GET") return { ok: true, value: { packages: structuredClone(rows) } };
      const a = answers.shift() ?? { ok: true, value: { packages: structuredClone(AFTER) } };
      return typeof a === "function" ? a() : a;
    },
    putBlob: async () => no("internal", 500),
  };
  const box = document.createElement("div");
  document.body.append(box);
  m.mountPackages(box, api, { kind, offline: () => offline, changed: () => changed.n++ });
  await settle();
  return { box, calls, changed, sent: () => calls.filter((c) => `${c[0]} ${c[1]}` === SAVE) };
}
const sw = (box) => [...box.querySelectorAll("input.sw")];

test("one switch per package, on the row in use, off by default", async () => {
  const { box } = await mount();
  assert.deepEqual(sw(box).map((s) => [s.closest(".pk").dataset.pkg, s.checked]), [["ink/paper@1.2.0", false]]);
  assert.match(box.textContent, /Update patch versions automatically/);
  assert.match(box.querySelector(".pk-auto .hint").textContent, /Each one is new code, and it runs without asking you\./);
});

test("turning it on saves the whole list at once and keeps the switch on", async () => {
  const { box, sent } = await mount([...ROWS.slice(0, 2), { ...row("ink/other", "2.0.0", "active"), auto_update: true }, row("studio/harbor", "0.3.0", "installed", false)], [{ ok: true, value: undefined }]);
  const mine = sw(box).find((s) => s.closest(".pk").dataset.pkg === "ink/paper@1.2.0");
  mine.checked = true;
  mine.dispatchEvent(new window.Event("change", { bubbles: true }));
  await settle();
  assert.equal(sent().length, 1);
  assert.deepEqual(sent()[0][2], { value: ["theme:ink/other", "theme:ink/paper"] });
  assert.equal(sw(box).find((s) => s.closest(".pk").dataset.pkg === "ink/paper@1.2.0").checked, true);
});

test("a switched-on package shows on, and turning it off sends the list without it", async () => {
  const { box, sent } = await mount(ROWS.map((r) => (r.id === "ink/paper" ? { ...r, auto_update: true } : r)), [{ ok: true, value: undefined }]);
  const s = sw(box)[0];
  assert.equal(s.checked, true);
  s.checked = false;
  s.dispatchEvent(new window.Event("change", { bubbles: true }));
  await settle();
  assert.deepEqual(sent()[0][2], { value: [] });
  assert.equal(sw(box)[0].checked, false);
});

test("a failed save puts the switch back and says so; offline sends nothing", async () => {
  const { box, sent } = await mount(ROWS, [no("internal", 500)]);
  const s = sw(box)[0];
  s.checked = true;
  s.dispatchEvent(new window.Event("change", { bubbles: true }));
  await settle();
  assert.equal(sent().length, 1);
  assert.equal(sw(box)[0].checked, false);
  assert.match(box.textContent, /Couldn't save this/);
  const off = await mount(ROWS, [], { offline: true });
  const o = sw(off.box)[0];
  o.checked = true;
  o.dispatchEvent(new window.Event("change", { bubbles: true }));
  await settle();
  assert.equal(off.sent().length, 0);
  assert.equal(sw(off.box)[0].checked, false);
});
