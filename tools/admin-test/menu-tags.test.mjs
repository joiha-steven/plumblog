// Settings > Appearance > Main menu (web/admin/src/options/menu.ts): the up-to-6 tags a theme
// shows as its menu, stored as the setting `site_menu_tags`. In happy-dom against a fake Api,
// with the real English text.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/settings/appearance" });
for (const k of ["document", "location", "history", "Node", "HTMLElement", "addEventListener", "removeEventListener", "requestAnimationFrame", "ResizeObserver", "innerHeight"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
Object.defineProperty(globalThis, "navigator", { get: () => ({ onLine: true }), configurable: true });
document.documentElement.lang = "en";
console.error = () => {};

// Flat `key = "text"` lines, and plural tables as `key.one`, `key.other`.
const en = {};
{
  let section = "";
  for (const line of readFileSync(new URL("../../locales/en.toml", import.meta.url), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) en[`${section}.${kv[1]}`] = kv[2].replace(/\\"/g, '"');
    const pl = /^(\w+) = \{ (.+) \}$/.exec(line);
    if (pl) for (const f of pl[2].matchAll(/(\w+) = "((?:[^"\\]|\\.)*)"/g)) en[`${section}.${pl[1]}.${f[1]}`] = f[2];
  }
}

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { mountMenu } from ${JSON.stringify(src("options/menu.ts"))};
      export { mountSettings, settingsNav } from ${JSON.stringify(src("settings.ts"))};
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

const tick = () => new Promise((r) => setTimeout(r, 0));
const settle = async () => {
  for (let i = 0; i < 20; i++) await tick();
};
const ok = (value) => ({ ok: true, value });
const err = (code, status) => ({ ok: false, error: { code, status } });
const NAMES = { 1: "Alpha", 2: "Beta", 3: "Gamma", 4: "Delta", 5: "Echo", 6: "Foxtrot", 7: "Coffee", 8: "Tea" };

/**
 * A fake Api: the setting `site_menu_tags` holds `stored`; tags are NAMES (any other id is 404).
 * `fail` maps "METHOD path" to an error result; `onPut` may answer a write itself.
 */
function fakeApi({ stored = [], fail = {}, offline = false } = {}) {
  const calls = [];
  const api = {
    calls,
    state: { stored, offline },
    call: async (method, path, body) => {
      calls.push({ method, path, body });
      const bad = fail[`${method} ${path.replace(/\?.*/, "")}`];
      if (bad) return bad;
      if (method === "GET" && path === "/api/v1/settings") return ok({ settings: { site_menu_tags: api.state.stored }, plans: {} });
      if (method === "PUT" && path === "/api/v1/settings/site_menu_tags") {
        api.state.stored = body.value;
        return ok(undefined);
      }
      let hit = /^\/api\/v1\/tags\/(\d+)$/.exec(path);
      if (method === "GET" && hit) return NAMES[hit[1]] ? ok({ id: Number(hit[1]), slug: `t${hit[1]}`, name: NAMES[hit[1]] }) : err("store.not_found", 404);
      if (method === "GET" && path.startsWith("/api/v1/tags?")) {
        return ok({ tags: Object.entries(NAMES).map(([id, name]) => ({ id: Number(id), slug: `t${id}`, name })), next_cursor: null });
      }
      throw new Error(`unexpected ${method} ${path}`);
    },
  };
  return api;
}

async function mount(api, { area = "menu" } = {}) {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en }, async () => ({ messages: {}, fallback: {} }));
  document.body.replaceChildren();
  const box = document.createElement("div");
  document.body.append(box);
  if (area === "menu") m.mountMenu(box, api, () => api.state.offline);
  await settle();
  return box;
}
const names = (box) => [...box.querySelectorAll(".chips .tag > span")].map((x) => x.textContent);
const puts = (api) => api.calls.filter((c) => c.method === "PUT");
const click = (el) => el.dispatchEvent(new win.Event("click", { bubbles: true }));
const keyOf = (box, label) => box.querySelector(`button[aria-label="${label}"]`);
const saveBtn = (box) => [...box.querySelectorAll("button")].find((b) => b.textContent === en["admin.options.menu_save"]);
const statusText = (box) => box.querySelector(".btn-row [role=status]").textContent;
const field = (box) => box.querySelector("#menu-add");
function type(input, text) {
  input.focus();
  input.value = text;
  input.dispatchEvent(new win.Event("input", { bubbles: true }));
}

test("the stored tags show as chips in the stored order, with a named list and keys per chip", async () => {
  const api = fakeApi({ stored: [3, 1, 2] });
  const box = await mount(api);
  assert.deepEqual(names(box), ["#Gamma", "#Alpha", "#Beta"]);
  assert.equal(box.querySelector(".chips").getAttribute("role"), "list");
  assert.equal(box.querySelector(".chips").getAttribute("aria-label"), "Tags in the main menu");
  assert.equal(api.calls.filter((c) => c.path === "/api/v1/settings").length, 1, "settings are read once");
  for (const label of ["Move #Alpha up", "Move #Alpha down", "Remove #Alpha from the menu"]) assert.ok(keyOf(box, label), label);
  assert.equal(keyOf(box, "Move #Gamma up").disabled, true, "the first cannot move up");
  assert.equal(keyOf(box, "Move #Beta down").disabled, true, "the last cannot move down");
  assert.equal(saveBtn(box).disabled, true, "nothing changed: Save is off");
  assert.equal(box.querySelector(".chips").hidden, false);
});

test("an empty menu says so and Save stays off", async () => {
  const box = await mount(fakeApi({ stored: [] }));
  assert.deepEqual(names(box), []);
  const none = [...box.querySelectorAll("p.hint")].find((p) => p.textContent === en["admin.options.menu_empty"]);
  assert.ok(none && !none.hidden);
  assert.equal(box.querySelector(".chips").hidden, true);
  assert.equal(saveBtn(box).disabled, true);
  assert.equal(field(box).disabled, false);
});

test("a tag that was deleted is dropped from view, said so, and the saved array lacks it", async () => {
  const api = fakeApi({ stored: [1, 99, 4] });
  const box = await mount(api);
  assert.deepEqual(names(box), ["#Alpha", "#Delta"]);
  assert.match(box.textContent, /1 tag that no longer exists was removed from this list/);
  assert.equal(saveBtn(box).disabled, false, "the list differs from the stored one: Save is on");
  click(saveBtn(box));
  await settle();
  assert.deepEqual(puts(api).map((c) => [c.path, c.body]), [["/api/v1/settings/site_menu_tags", { value: [1, 4] }]]);
  assert.doesNotMatch(box.textContent, /no longer exists/);
  assert.equal(statusText(box), "Saved.");
  assert.equal(saveBtn(box).disabled, true);
});

test("a read of a tag that fails for another reason fails the section, with Try again", async () => {
  const api = fakeApi({ stored: [1, 2], fail: { "GET /api/v1/tags/2": err("internal", 500) } });
  const box = await mount(api);
  assert.ok(box.querySelector("[role=alert]"));
  assert.equal(saveBtn(box), undefined, "no form over a half-read list");
  const retry = box.querySelector("[role=alert] button");
  assert.equal(retry.textContent, "Try again");
});

test("a failed load shows Try again; it reloads and shows the chips", async () => {
  const fail = { "GET /api/v1/settings": err("network", 0) };
  const api = fakeApi({ stored: [2, 1], fail });
  const box = await mount(api);
  assert.ok(box.querySelector("[role=alert]"), "the failure is shown");
  assert.equal(saveBtn(box), undefined);
  delete fail["GET /api/v1/settings"];
  click(box.querySelector("[role=alert] button"));
  await settle();
  assert.equal(box.querySelector("[role=alert]"), null);
  assert.deepEqual(names(box), ["#Beta", "#Alpha"]);
});

test("remove, move up and move down change the saved order; Save sends exactly the array", async () => {
  const api = fakeApi({ stored: [1, 2, 3, 4] });
  const box = await mount(api);
  click(keyOf(box, "Move #Gamma up"));
  assert.deepEqual(names(box), ["#Alpha", "#Gamma", "#Beta", "#Delta"]);
  click(keyOf(box, "Move #Alpha down"));
  assert.deepEqual(names(box), ["#Gamma", "#Alpha", "#Beta", "#Delta"]);
  click(keyOf(box, "Remove #Beta from the menu"));
  assert.deepEqual(names(box), ["#Gamma", "#Alpha", "#Delta"]);
  assert.equal(saveBtn(box).disabled, false);
  assert.equal(puts(api).length, 0, "nothing is written before Save");
  click(saveBtn(box));
  await settle();
  assert.deepEqual(puts(api).map((c) => c.body), [{ value: [3, 1, 4] }]);
  assert.equal(statusText(box), "Saved.");
  assert.equal(saveBtn(box).disabled, true);
});

test("moving back to the stored order turns Save off again (Save follows the form)", async () => {
  const box = await mount(fakeApi({ stored: [1, 2] }));
  click(keyOf(box, "Move #Beta up"));
  assert.equal(saveBtn(box).disabled, false);
  click(keyOf(box, "Move #Beta down"));
  assert.deepEqual(names(box), ["#Alpha", "#Beta"]);
  assert.equal(saveBtn(box).disabled, true);
});

test("focus stays on the moved chip; at an end it moves to the chip's other key", async () => {
  const box = await mount(fakeApi({ stored: [1, 2, 3] }));
  keyOf(box, "Move #Beta down").focus();
  click(keyOf(box, "Move #Beta down"));
  assert.deepEqual(names(box), ["#Alpha", "#Gamma", "#Beta"]);
  // Beta is last now: Down is off, so Up takes the focus, on the same chip.
  assert.equal(document.activeElement, keyOf(box, "Move #Beta up"));
  click(keyOf(box, "Move #Beta up"));
  assert.equal(document.activeElement, keyOf(box, "Move #Beta up"), "still on Beta, whose Up key is on");
  assert.deepEqual(names(box), ["#Alpha", "#Beta", "#Gamma"]);
});

test("a move is said in the status line (one live region), with the new position, and Save stays on", async () => {
  const box = await mount(fakeApi({ stored: [1, 2, 3] }));
  const live = box.querySelectorAll("[role=status]");
  const line = [...live].find((n) => n.tagName === "SPAN");
  assert.ok(line, "the Save line is the polite status node");
  click(keyOf(box, "Move #Alpha down"));
  assert.equal(line.textContent, "#Alpha moved to position 2 of 3.");
  assert.equal(box.querySelectorAll("[role=status]").length, live.length, "no new live region is made per move");
  click(keyOf(box, "Move #Alpha down"));
  assert.equal(line.textContent, "#Alpha moved to position 3 of 3.");
  assert.equal(document.activeElement.getAttribute("data-act"), "up", "focus stays on the moved row's button (its Up key once Down is off)");
  assert.equal(document.activeElement.closest("[data-id]").getAttribute("data-id"), "1");
});

test("every key is a real button, so Tab, Enter and Space operate it", async () => {
  const box = await mount(fakeApi({ stored: [1, 2] }));
  const keys = [...box.querySelectorAll(".chips button")];
  assert.equal(keys.length, 6);
  for (const b of keys) {
    assert.equal(b.tagName, "BUTTON");
    assert.equal(b.type, "button");
    assert.ok(b.getAttribute("aria-label"));
  }
});

test("adding: type to search, Enter picks; the tag joins the end and the field is emptied", async () => {
  const api = fakeApi({ stored: [1] });
  const box = await mount(api);
  type(field(box), "cof");
  await settle();
  const options = [...box.querySelectorAll("[role=option]")];
  assert.deepEqual(options.map((o) => o.textContent), ["#Coffee"], "options read with the # as elsewhere");
  field(box).dispatchEvent(new win.KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true, cancelable: true }));
  field(box).dispatchEvent(new win.KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
  await settle();
  assert.deepEqual(names(box), ["#Alpha", "#Coffee"]);
  assert.equal(field(box).value, "");
  type(field(box), "alp");
  await settle();
  assert.deepEqual([...box.querySelectorAll("[role=option]")], [], "a tag already in the menu is not offered again");
  click(saveBtn(box));
  await settle();
  assert.deepEqual(puts(api).map((c) => c.body), [{ value: [1, 7] }]);
});

test("six tags fill the menu: the field is disabled with a hint; removing one frees it", async () => {
  const box = await mount(fakeApi({ stored: [1, 2, 3, 4, 5, 6] }));
  assert.equal(field(box).disabled, true);
  const hint = [...box.querySelectorAll("p.hint")].find((p) => /menu is full \(6 tags\)/.test(p.textContent));
  assert.ok(hint && !hint.hidden, "the full hint shows");
  click(keyOf(box, "Remove #Echo from the menu"));
  assert.equal(field(box).disabled, false);
  assert.equal(hint.hidden, true);
});

test("a failed save keeps the edits, shows the error in the status line and allows another try", async () => {
  const fail = { "PUT /api/v1/settings/site_menu_tags": err("internal", 500) };
  const api = fakeApi({ stored: [1, 2], fail });
  const box = await mount(api);
  click(keyOf(box, "Move #Beta up"));
  click(saveBtn(box));
  await settle();
  assert.deepEqual(names(box), ["#Beta", "#Alpha"], "the edits stay");
  assert.match(statusText(box), /internal/, "the plain message carries the code for the log reader");
  assert.equal(box.querySelector(".btn-row .err")?.getAttribute("role"), "status");
  assert.notEqual(statusText(box), "Saved.");
  assert.equal(saveBtn(box).disabled, false, "Save is on: nothing was saved");
  for (const k of Object.keys(fail)) delete fail[k];
  click(saveBtn(box));
  await settle();
  assert.deepEqual(api.state.stored, [2, 1]);
  assert.equal(statusText(box), "Saved.");
});

test("a refused value (400) and a network loss each say so plainly", async () => {
  const fail = { "PUT /api/v1/settings/site_menu_tags": err("input.invalid", 400) };
  const box = await mount(fakeApi({ stored: [1, 2], fail }));
  click(keyOf(box, "Remove #Alpha from the menu"));
  click(saveBtn(box));
  await settle();
  assert.equal(statusText(box), en["admin.settings.err_invalid"]);
  fail["PUT /api/v1/settings/site_menu_tags"] = err("network", 0);
  click(saveBtn(box));
  await settle();
  assert.equal(statusText(box), en["admin.settings.err_network"]);
});

test("while saving, Save and the keys are off (no double write)", async () => {
  const api = fakeApi({ stored: [1, 2] });
  let release;
  const gate = new Promise((r) => (release = r));
  const call = api.call;
  api.call = async (method, ...rest) => {
    if (method === "PUT") await gate;
    return call(method, ...rest);
  };
  const box = await mount(api);
  click(keyOf(box, "Move #Beta up"));
  click(saveBtn(box));
  await tick();
  assert.equal(statusText(box), "Saving...");
  assert.equal(saveBtn(box).disabled, true);
  assert.ok([...box.querySelectorAll(".chips button")].every((b) => b.disabled));
  click(saveBtn(box));
  release();
  await settle();
  assert.equal(puts(api).length, 1);
  assert.equal(statusText(box), "Saved.");
});

test("offline: Save is off and the line says so; online again turns it back on", async () => {
  const api = fakeApi({ stored: [1, 2], offline: true });
  const box = await mount(api);
  click(keyOf(box, "Move #Beta up"));
  assert.equal(saveBtn(box).disabled, true);
  // The move is said, and the offline notice is kept after it.
  assert.equal(statusText(box), `#Beta moved to position 1 of 2. ${en["admin.settings.offline"]}`);
  api.state.offline = false;
  window.dispatchEvent(new win.Event("online"));
  assert.equal(saveBtn(box).disabled, false);
  assert.equal(statusText(box), "");
  click(saveBtn(box));
  await settle();
  assert.equal(puts(api).length, 1);
});

test("Appearance: the menu sits in the Options tab; the section reads the settings once", async () => {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en }, async () => ({ messages: {}, fallback: {} }));
  const api = fakeApi({ stored: [2, 1] });
  const base = api.call;
  api.call = async (method, path, body) => {
    if (path === "/api/v1/themes?lang=en") return ok({ themes: [] });
    if (path === "/api/v1/site/icons") return ok({ hash: "0", sizes: [] });
    if (/^\/api\/v1\/themes\/[^/]+\/declarations/.test(path)) return ok({ name: "spring", version: "1", lang: "en", groups: [], options: [] });
    if (/^\/api\/v1\/themes\/[^/]+\/options$/.test(path)) return ok({ options: {} });
    return base(method, path, body);
  };
  document.body.replaceChildren();
  const box = document.createElement("div");
  document.body.append(box);
  m.mountSettings(box, api, { role: "owner", userId: 1, offline: () => false, section: "appearance", head: document.createElement("div") });
  await settle();
  const panel = box.querySelector("#th-p-options");
  assert.ok(panel.querySelector("#menu-title"), "the menu is in the Options panel");
  assert.equal(panel.querySelector("#menu-title").textContent, "Main menu");
  assert.deepEqual(names(panel), ["#Beta", "#Alpha"]);
  assert.equal(api.calls.filter((c) => c.path === "/api/v1/settings").length, 1);
});

test("writers: the Appearance link is not in their settings list, and a forbidden theme list ends the section before the menu reads anything", async () => {
  assert.equal([...m.settingsNav("writer", "general").querySelectorAll("a")].length, 0);
  assert.ok([...m.settingsNav("owner", "general").querySelectorAll("a")].some((a) => a.getAttribute("href") === "/admin/settings/appearance"));
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en }, async () => ({ messages: {}, fallback: {} }));
  const api = fakeApi({ stored: [1] });
  const base = api.call;
  api.call = async (method, path, body) => {
    if (path.startsWith("/api/v1/themes")) return err("auth.forbidden", 403);
    return base(method, path, body);
  };
  document.body.replaceChildren();
  const box = document.createElement("div");
  document.body.append(box);
  m.mountSettings(box, api, { role: "writer", userId: 1, offline: () => false, section: "appearance", head: document.createElement("div") });
  await settle();
  assert.equal(box.querySelector("#menu-title"), null);
  assert.equal(api.calls.some((c) => c.path === "/api/v1/settings"), false, "no read of the setting for a writer");
});
