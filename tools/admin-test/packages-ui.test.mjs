// Uploaded themes in Settings > Appearance > Installed (web/admin/src/packages/index.ts) in happy-dom against a fake Api:
// each version's action, one-click rollback, the question before an unsigned theme runs, the upload and its refusals,
// and nothing at all for a role without theme.manage.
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
const row = (id, version, status, signed = true) => ({ kind: "theme", id, version, hash: "a".repeat(64), status, installed_at: 1, signed });
const ROWS = [row("ink/paper", "1.2.0", "active"), row("ink/paper", "1.1.0", "previous"), row("studio/harbor", "0.3.0", "installed", false)];

/**
 * Mounts the panel over `rows`; `answers` overrides a route's answer (a function: called for it, to hold the answer).
 * Returns the box, the calls and how often `changed` ran.
 */
async function mount(rows = ROWS, answers = {}, { remount = false, offline = false } = {}) {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en }, async () => ({ messages: {}, fallback: {} }));
  m.closePop(false);
  document.body.replaceChildren();
  const calls = [];
  const changed = { n: 0 };
  let current = structuredClone(rows);
  const api = {
    call: async (method, path, body) => {
      calls.push([method, path, body]);
      const a = answers[`${method} ${path}`];
      if (a) return typeof a === "function" ? a() : a;
      if (method === "GET") return { ok: true, value: { packages: current } };
      current = current.map((r) => ({ ...r, status: body.default ? (r.status === "active" ? "previous" : "installed") : r.id === body.id && r.version === body.version ? "active" : r.status === "active" ? "previous" : "installed" }));
      return { ok: true, value: { packages: current } };
    },
    putBlob: async (path, blob, method) => {
      calls.push([method, path, blob.type]);
      const a = answers.upload;
      return (typeof a === "function" ? a() : a) ?? { ok: true, value: row("test/fresh", "1.0.0", "installed", false) };
    },
  };
  const box = document.createElement("div");
  document.body.append(box);
  // `remount`: as Appearance does (options/index.ts), a switch draws the block afresh, focus passed through.
  const o = { kind: "theme", offline: () => offline, changed: (focus) => (changed.n++, remount && m.mountPackages(box, api, { ...o, focus })) };
  m.mountPackages(box, api, o);
  await settle();
  return { box, calls, changed };
}
const rowsOf = (box) => [...box.querySelectorAll(".pk")].map((r) => [r.querySelector(".pk-name").textContent, r.querySelector(".pk-meta")?.textContent ?? "", [...r.querySelectorAll(".pk-end button, .pk-end .usr-tag")].map((b) => b.textContent).join("|")]);
const button = (box, text) => [...box.querySelectorAll("button")].find((b) => b.textContent === text);
const confirmBtn = (box, text) => [...box.querySelectorAll(".confirm button")].find((b) => b.textContent === text);
const no = (code, status) => ({ ok: false, error: { code, status } });

test("each version shows its state and its one action", async () => {
  const { box } = await mount();
  assert.deepEqual(rowsOf(box), [
    ["ink/paper1.2.0", "Active", "Stop using"],
    ["ink/paper1.1.0", "Previous theme", "Roll back"],
    ["studio/harbor0.3.0", "Not signed", "Use"],
  ]);
  const empty = await mount([]);
  assert.match(empty.box.textContent, /No uploaded themes yet/);
  assert.equal(empty.box.querySelector(".pk-list").getAttribute("role"), null, "no list role without items (aria-required-children)");
});

test("roll back is one click; the list and the theme above are read again", async () => {
  const { box, calls, changed } = await mount();
  button(box, "Roll back").click();
  await settle();
  assert.deepEqual(calls.at(-1), ["PUT", "/api/v1/packages/themes/active", { id: "ink/paper", version: "1.1.0" }]);
  assert.equal(changed.n, 1);
  assert.deepEqual(rowsOf(box)[1].slice(1), ["Active", "Stop using"]);
});

test("an unsigned theme runs only after the owner says so", async () => {
  const { box, calls } = await mount();
  button(box, "Use").click();
  await settle();
  assert.equal(calls.filter((c) => c[0] === "PUT").length, 0, "nothing switched yet");
  assert.match(box.textContent, /Use a theme that isn't signed\?/);
  assert.match(box.textContent, /Nothing proves who made studio\/harbor 0\.3\.0/);
  assert.match(box.textContent, /studio\/harbor may run its own code on your blog/, "the same question says what its code can do");
  assert.equal(box.querySelectorAll(".confirm").length, 1);
  button(box, "Use it anyway").click();
  await settle();
  assert.deepEqual(calls.at(-1), ["PUT", "/api/v1/packages/themes/active", { id: "studio/harbor", version: "0.3.0" }]);
});

test("a signed theme's first Use says what its code can do and asks once; Cancel switches nothing", async () => {
  const { box, calls } = await mount([...ROWS.slice(0, 2), row("ink/paper", "1.3.0", "installed")]);
  const puts = () => calls.filter((c) => c[0] === "PUT");
  button(box, "Use").click();
  await settle();
  const words = box.querySelector(".confirm").textContent;
  assert.match(words, /Let ink\/paper run its own code\?/);
  assert.match(words, /can read and change what you and your readers see there, also while you're signed in/);
  assert.doesNotMatch(words, /Nothing proves/);
  button(box, "Cancel").click();
  await settle();
  assert.deepEqual([puts().length, box.querySelector(".confirm")], [0, null]);
  button(box, "Use").click();
  await settle();
  [...box.querySelectorAll(".confirm button")].find((b) => b.textContent === "Use").click();
  await settle();
  assert.deepEqual(puts().map((c) => c[2]), [{ id: "ink/paper", version: "1.3.0" }]);
  assert.equal(box.querySelector(".confirm"), null);
});

test("going back to the default theme asks first; a refused switch says why in the question", async () => {
  const gone = { ok: false, error: { code: "store.not_found", status: 404 } };
  const { box, calls } = await mount(ROWS, { "PUT /api/v1/packages/themes/active": gone });
  button(box, "Stop using").click();
  await settle();
  assert.match(box.textContent, /Switch back to the default theme\?/);
  [...box.querySelectorAll(".confirm button")].find((b) => b.textContent === "Use the default theme").click();
  await settle();
  assert.deepEqual(calls.at(-1)[2], { default: true });
  assert.match(box.querySelector(".confirm [role=alert]").textContent, /isn't installed anymore/);
});

test("upload: a zip is posted as a zip; an unsigned one is installed with a warning, not used", async () => {
  const { box, calls } = await mount();
  const input = box.querySelector("input[type=file]");
  Object.defineProperty(input, "files", { value: [new File(["PK"], "fresh.zip")], configurable: true });
  input.dispatchEvent(new win.Event("change"));
  await settle();
  assert.deepEqual(calls.at(-1), ["POST", "/api/v1/packages/zip", "application/zip"]);
  assert.match(box.textContent, /Installed test\/fresh 1\.0\.0\./);
  assert.match(box.querySelector("[role=status]").textContent, /Nothing proves who made test\/fresh 1\.0\.0/);
  assert.ok(button(box, "Use it now"), "offered, not done");
  assert.equal(calls.filter((c) => c[0] === "PUT").length, 0);
  assert.equal(rowsOf(box).length, 4);
});

test("upload: refusals in plain words; a file over 25 MB is never sent", async () => {
  for (const [code, status, words] of [
    ["package.key_changed", 409, /signed with a different key/],
    ["package.invalid", 400, /isn't a theme package a blog can install/],
    ["store.conflict", 409, /already installed with different content/],
  ]) {
    const { box } = await mount(ROWS, { upload: { ok: false, error: { code, status } } });
    const input = box.querySelector("input[type=file]");
    Object.defineProperty(input, "files", { value: [new File(["PK"], "x.zip")], configurable: true });
    input.dispatchEvent(new win.Event("change"));
    await settle();
    assert.match(box.querySelector("[role=alert]").textContent, words, code);
  }
  const { box, calls } = await mount();
  const input = box.querySelector("input[type=file]");
  const big = new File(["PK"], "big.zip");
  Object.defineProperty(big, "size", { value: 25 * 1024 * 1024 + 1 });
  Object.defineProperty(input, "files", { value: [big], configurable: true });
  input.dispatchEvent(new win.Event("change"));
  await settle();
  assert.match(box.querySelector("[role=alert]").textContent, /over 25\u00a0MB/);
  assert.equal(calls.filter((c) => c[0] === "POST").length, 0);
});

test("a role without theme.manage sees nothing here", async () => {
  const no = { ok: false, error: { code: "auth.forbidden", status: 403 } };
  const { box } = await mount(ROWS, { "GET /api/v1/packages": no });
  assert.equal(box.childNodes.length, 0);
});

/** An answer the test releases when it wants: `[hold, release]`. */
const held = () => {
  let release;
  const p = new Promise((r) => (release = r));
  return [() => p, release];
};
const pickZip = (box) => {
  const input = box.querySelector("input[type=file]");
  Object.defineProperty(input, "files", { value: [new File(["PK"], "fresh.zip")], configurable: true });
  input.dispatchEvent(new win.Event("change"));
};

test("while a switch is in flight its question stays: Escape and Cancel are off, and a late failure is read in it", async () => {
  const [hold, release] = held();
  const { box } = await mount(ROWS, { "PUT /api/v1/packages/themes/active": hold });
  button(box, "Stop using").click();
  await settle();
  [...box.querySelectorAll(".confirm button")].find((b) => b.textContent === "Use the default theme").click();
  await settle();
  assert.ok([...box.querySelectorAll(".confirm button")].every((b) => b.disabled), "Cancel and the answer are off");
  document.dispatchEvent(new win.KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  await settle();
  assert.ok(box.querySelector(".confirm"), "Escape does not close it while the write is out");
  release({ ok: false, error: { code: "internal", status: 500 } });
  await settle();
  assert.ok(box.querySelector(".confirm [role=alert]").textContent.length > 0, "the failure is said where it is read");
  assert.ok([...box.querySelectorAll(".confirm button")].every((b) => !b.disabled), "and the question can be closed again");
});

test("one write at a time: the rows and Upload are off while an upload or a switch is out, never a silent no-op", async () => {
  const [hold, release] = held();
  const up = await mount(ROWS, { upload: hold });
  pickZip(up.box);
  await settle();
  assert.equal(button(up.box, "Roll back").disabled, true);
  assert.equal(button(up.box, "Upload a theme").disabled, true);
  release({ ok: true, value: row("test/fresh", "1.0.0", "installed", false) });
  await settle();
  assert.equal(button(up.box, "Roll back").disabled, false);
  assert.equal(button(up.box, "Upload a theme").disabled, false);
  const [hold2, release2] = held();
  const sw = await mount(ROWS, { "PUT /api/v1/packages/themes/active": hold2 });
  button(sw.box, "Roll back").click();
  await settle();
  assert.equal(button(sw.box, "Upload a theme").disabled, true);
  assert.equal(button(sw.box, "Use").disabled, true);
  release2({ ok: true, value: { packages: ROWS } });
  await settle();
  assert.equal(button(sw.box, "Upload a theme").disabled, false);
});

test("after a switch, focus is on the version switched to; back to the default, on the block's heading", async () => {
  // Appearance draws the block again after a switch: focus must land in the new one, not on a removed button.
  const a = await mount(ROWS, {}, { remount: true });
  button(a.box, "Roll back").click();
  await settle();
  assert.equal(document.activeElement?.closest(".pk")?.dataset.pkg, "ink/paper@1.1.0");
  assert.equal(document.activeElement?.textContent, "Stop using");
  assert.ok(a.box.contains(document.activeElement), "in the block drawn after the switch");
  const b = await mount(ROWS, {}, { remount: true });
  button(b.box, "Stop using").click();
  await settle();
  [...b.box.querySelectorAll(".confirm button")].find((x) => x.textContent === "Use the default theme").click();
  await settle();
  assert.equal(document.activeElement?.textContent, "Uploaded themes");
  assert.ok(b.box.contains(document.activeElement));
});

test("an upload closes an open question instead of leaving it locked for the upload's length", async () => {
  const [hold, release] = held();
  const { box } = await mount(ROWS, { upload: hold });
  button(box, "Stop using").click();
  await settle();
  assert.ok(box.querySelector(".confirm"));
  pickZip(box);
  await settle();
  assert.equal(box.querySelector(".confirm"), null, "the question is gone, not frozen");
  assert.equal(button(box, "Stop using").disabled, true, "the row waits for the upload");
  release({ ok: true, value: row("test/fresh", "1.0.0", "installed", false) });
  await settle();
  assert.equal(button(box, "Stop using").disabled, false);
});

test("a call that rejects instead of answering still frees the block, and says so", async () => {
  const errors = [];
  const e = console.error;
  console.error = (...a) => errors.push(a.join(" "));
  try {
    const { box } = await mount(ROWS, { "PUT /api/v1/packages/themes/active": () => Promise.reject(new Error("boom")), upload: () => Promise.reject(new Error("boom")) });
    button(box, "Roll back").click();
    await settle();
    assert.equal(button(box, "Upload a theme").disabled, false, "after a switch");
    pickZip(box);
    await settle();
    assert.equal(button(box, "Roll back").disabled, false, "after an upload");
    assert.equal(errors.filter((x) => /failed unexpectedly/.test(x)).length, 2);
  } finally {
    console.error = e;
  }
});

test("Remove shows only on installed rows, under the state line; the end keeps its one action", async () => {
  const { box } = await mount();
  const state = [...box.querySelectorAll(".pk")].map((r) => [r.querySelector(".pk-end").textContent, [...r.querySelectorAll("button")].some((b) => b.textContent === "Remove")]);
  assert.ok(state.some(([, has]) => has));
  for (const [end, has] of state) assert.equal(has, end === "Use", `row with "${end}"`);
});

test("a theme's Remove is the same key as a plugin's: the bordered row key on its own line under the text", async () => {
  const { box } = await mount();
  const keys = [...box.querySelectorAll(".pk button")].filter((b) => b.textContent === "Remove");
  assert.ok(keys.length >= 1);
  // A flush quiet key reaches the edge of a phone screen (docs/design.md: a row action is `btn danger`).
  assert.deepEqual([...new Set(keys.map((b) => b.className))], ["btn danger"]);
  assert.ok(keys.every((b) => b.parentElement.className === "btn-row" && b.closest(".pk-main")));
});

test("Remove asks first, then deletes by the encoded path; the list is drawn again, a toast, focus on the heading", async () => {
  const { box, calls } = await mount(ROWS, { "DELETE /api/v1/packages/themes/studio/harbor/0.3.0": () => ({ ok: true, value: { packages: ROWS.filter((r) => !(r.id === "studio/harbor" && r.version === "0.3.0")) } }) });
  const before = box.querySelectorAll(".pk").length;
  button(box, "Remove").click();
  await settle();
  assert.equal(calls.filter((c) => c[0] === "DELETE").length, 0, "nothing sent before the answer");
  assert.ok(box.textContent.includes("Remove studio/harbor 0.3.0?"));
  assert.match(box.textContent, /deleted from this blog\. You can upload the zip again later/);
  confirmBtn(box, "Remove").click();
  await settle();
  assert.deepEqual(calls.at(-1).slice(0, 2), ["DELETE", "/api/v1/packages/themes/studio/harbor/0.3.0"]);
  assert.equal(box.querySelectorAll(".pk").length, before - 1);
  assert.equal(box.querySelector(".confirm"), null);
  assert.equal(document.querySelector(".toast")?.textContent, "Removed studio/harbor 0.3.0.");
  assert.equal(document.activeElement?.tagName, "H3");
});

test("Remove: the question opens on Cancel; Cancel sends nothing and returns to Remove", async () => {
  const { box, calls } = await mount();
  const opener = button(box, "Remove");
  opener.click();
  await settle();
  assert.equal(document.activeElement, confirmBtn(box, "Cancel"), "focus starts on Cancel, not on the red Remove");
  confirmBtn(box, "Cancel").click();
  await settle();
  assert.equal(calls.filter((c) => c[0] === "DELETE").length, 0);
  assert.equal(document.activeElement, opener, "focus goes back to the row's Remove");
});

test("Remove: in use and gone are said in the question, with what to do", async () => {
  for (const [code, status, re] of [["package.in_use", 409, /in use or kept for rolling back.*Reload the page/], ["store.not_found", 404, /isn't installed anymore\. Reload the page/]]) {
    const { box, calls } = await mount(ROWS, { "DELETE /api/v1/packages/themes/studio/harbor/0.3.0": () => no(code, status) });
    const n = box.querySelectorAll(".pk").length;
    button(box, "Remove").click();
    await settle();
    confirmBtn(box, "Remove").click();
    await settle();
    assert.equal(calls.filter((c) => c[0] === "DELETE").length, 1);
    assert.match(box.querySelector(".confirm [role=alert]").textContent, re);
    assert.equal(box.querySelectorAll(".pk").length, n, "the list is left as it was");
    assert.equal(confirmBtn(box, "Remove").disabled, false, "the question can be tried again or cancelled");
  }
});

test("Remove: no permission is said in the question; offline sends nothing", async () => {
  const denied = await mount(ROWS, { "DELETE /api/v1/packages/themes/studio/harbor/0.3.0": () => no("auth.forbidden", 403) });
  button(denied.box, "Remove").click();
  await settle();
  confirmBtn(denied.box, "Remove").click();
  await settle();
  assert.equal(denied.box.querySelector(".confirm [role=alert]").textContent, en["admin.state.no_permission_hint"]);
  const off = await mount(ROWS, {}, { offline: true });
  button(off.box, "Remove").click();
  await settle();
  confirmBtn(off.box, "Remove").click();
  await settle();
  assert.equal(off.calls.filter((c) => c[0] === "DELETE").length, 0);
  assert.equal(off.box.querySelector(".confirm [role=alert]").textContent, en["admin.state.network_title"]);
});

test("Upload first says the package can act as the owner, and what 'signed' means; no file dialog before Choose a file", async () => {
  const { box, calls } = await mount();
  const pick = box.querySelector('input[type="file"]');
  let dialogs = 0;
  pick.click = () => dialogs++;
  button(box, "Upload a theme").click();
  await settle();
  assert.match(box.textContent, /Only upload a theme you trust/);
  assert.match(box.textContent, /edit or delete posts, change settings\. Changing who has an account, or their role, still asks for your password or passkey, but such a script could also show a fake password prompt/);
  assert.match(box.textContent, /same author as the previous version, not who that is/);
  assert.equal(dialogs, 0, "nothing opens until the owner agrees");
  assert.equal(calls.filter((c) => c[0] === "POST").length, 0);
  button(box, "Cancel").click();
  await settle();
  assert.equal(dialogs, 0, "Cancel opens nothing");
  button(box, "Upload a theme").click();
  await settle();
  confirmBtn(box, "Choose a file").click();
  assert.equal(dialogs, 1);
});

test("the list says an edited copy needs its own id: the same words with no theme installed and with some", async () => {
  for (const rows of [[], ROWS]) {
    const { box } = await mount(rows);
    const hint = box.querySelector("#pkg-fork-theme");
    assert.equal(hint.textContent, en["admin.packages.fork_hint"]);
    assert.match(hint.textContent, /own id \(author\/name\)/);
    assert.ok(hint.classList.contains("hint"));
  }
});
