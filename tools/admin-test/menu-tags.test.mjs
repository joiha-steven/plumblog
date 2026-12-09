// Settings > Appearance > Main menu and Footer menu (web/admin/src/options/menu.ts): the up-to-8
// tags, pages, links and list pages a theme shows as its menus, stored as the settings `site_menu`
// (a site with only the deprecated `site_menu_tags` opens with those tags) and `site_footer_menu`
// (never saved: the list pages and the feed). In happy-dom against a fake Api, with the real
// English text.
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
    contents: `export { mountMenu, mountMenus } from ${JSON.stringify(src("options/menu.ts"))};
      export { mountSettings, settingsNav } from ${JSON.stringify(src("settings.ts"))};
      export { initI18n } from ${JSON.stringify(src("i18n.ts"))};
      export { urlError } from ${JSON.stringify(src("options/menu-add.ts"))};
      export { holdLeave } from ${JSON.stringify(src("settings-leave.ts"))};`,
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
const NAMES = { 1: "Alpha", 2: "Beta", 3: "Gamma", 4: "Delta", 5: "Echo", 6: "Foxtrot", 7: "Coffee", 8: "Tea", 9: "Juliett" };
/** Posts by id; the published pages are what the page list offers. */
const POSTS = { 20: { title: "About", status: "published" }, 21: { title: "Now", status: "published" }, 22: { title: "Old page", status: "draft" } };
/** Menu items of tag ids, as `site_menu` stores them. */
const tags = (...ids) => ids.map((tag) => ({ tag }));

/**
 * A fake Api: the setting `site_menu` holds `menu` (no row while undefined) and the deprecated
 * `site_menu_tags` holds `stored`; tags are NAMES and posts POSTS (any other id is 404).
 * `fail` maps "METHOD path" to an error result.
 */
function fakeApi({ stored = [], menu, footer, fail = {}, offline = false } = {}) {
  const calls = [];
  const api = {
    calls,
    state: { stored, menu, footer, offline },
    call: async (method, path, body) => {
      calls.push({ method, path, body });
      const bad = fail[`${method} ${path.replace(/\?.*/, "")}`];
      if (bad) return bad;
      if (method === "GET" && path === "/api/v1/settings") {
        const settings = { site_menu_tags: api.state.stored };
        if (api.state.menu !== undefined) settings.site_menu = api.state.menu;
        if (api.state.footer !== undefined) settings.site_footer_menu = api.state.footer;
        return ok({ settings, plans: {} });
      }
      if (method === "PUT" && path === "/api/v1/settings/site_menu") {
        api.state.menu = body.value;
        return ok(undefined);
      }
      if (method === "PUT" && path === "/api/v1/settings/site_footer_menu") {
        api.state.footer = body.value;
        return ok(undefined);
      }
      if (method === "GET" && path === "/api/v1/posts?kind=page&status=published&limit=100") {
        return ok({ posts: Object.entries(POSTS).filter(([, p]) => p.status === "published").map(([id, p]) => ({ id: Number(id), title: p.title })), next_cursor: null });
      }
      const post = /^\/api\/v1\/posts\/(\d+)$/.exec(path);
      if (method === "GET" && post) return POSTS[post[1]] ? ok({ id: Number(post[1]), ...POSTS[post[1]] }) : err("store.post_not_found", 404);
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
  if (area === "both") m.mountMenus(box, api, () => api.state.offline);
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
const mainSec = (box) => box.querySelector("section[aria-labelledby=menu-title]");
const footSec = (box) => box.querySelector("section[aria-labelledby=foot-title]");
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
  assert.equal(box.querySelector(".chips").getAttribute("aria-label"), "Items in the main menu");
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
  assert.match(box.textContent, /1 item that no longer exists or is no longer published was removed from this list/);
  assert.equal(saveBtn(box).disabled, false, "the list differs from the stored one: Save is on");
  click(saveBtn(box));
  await settle();
  assert.deepEqual(puts(api).map((c) => [c.path, c.body]), [["/api/v1/settings/site_menu", { value: tags(1, 4) }]]);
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
  assert.deepEqual(puts(api).map((c) => c.body), [{ value: tags(3, 1, 4) }]);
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
  assert.equal(document.activeElement.closest("[data-id]").getAttribute("data-id"), "tag:1");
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
  assert.deepEqual(puts(api).map((c) => c.body), [{ value: tags(1, 7) }]);
});

test("eight items fill the menu: every adder is disabled with a hint; removing one frees them", async () => {
  const box = await mount(fakeApi({ menu: tags(1, 2, 3, 4, 5, 6, 7, 8) }));
  assert.equal(field(box).disabled, true);
  assert.equal(box.querySelector("#menu-page").disabled, true);
  assert.equal(box.querySelector("#menu-link-url").disabled, true);
  const hint = [...box.querySelectorAll("p.hint")].find((p) => /menu is full \(8 items\)/.test(p.textContent));
  assert.ok(hint && !hint.hidden, "the full hint shows");
  click(keyOf(box, "Remove #Echo from the menu"));
  assert.equal(field(box).disabled, false);
  assert.equal(box.querySelector("#menu-link-url").disabled, false);
  assert.equal(hint.hidden, true);
});

test("a failed save keeps the edits, shows the error in the status line and allows another try", async () => {
  const fail = { "PUT /api/v1/settings/site_menu": err("internal", 500) };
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
  assert.deepEqual(api.state.menu, tags(2, 1));
  assert.equal(statusText(box), "Saved.");
});

test("a refused value (400) and a network loss each say so plainly", async () => {
  const fail = { "PUT /api/v1/settings/site_menu": err("input.invalid", 400) };
  const box = await mount(fakeApi({ stored: [1, 2], fail }));
  click(keyOf(box, "Remove #Alpha from the menu"));
  click(saveBtn(box));
  await settle();
  assert.equal(statusText(box), en["admin.settings.err_invalid"]);
  fail["PUT /api/v1/settings/site_menu"] = err("network", 0);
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
    // The uploaded-themes block in the Installed tab reads its own list (packages/index.ts).
    if (path === "/api/v1/packages") return ok({ packages: [] });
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
  assert.equal(panel.querySelector("#foot-title").textContent, "Footer menu", "the footer menu follows it");
  assert.deepEqual(names(mainSec(panel)), ["#Beta", "#Alpha"]);
  assert.deepEqual(names(footSec(panel)), ["Tags", "Series", "Archive", "RSS feed"]);
  assert.equal(api.calls.filter((c) => c.path === "/api/v1/settings").length, 1, "both menus share one settings read");
  assert.equal(api.calls.filter((c) => c.path.startsWith("/api/v1/posts?kind=page")).length, 1, "and one page list");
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

test("a site with only the old tag list opens with it; the first save writes site_menu", async () => {
  const api = fakeApi({ stored: [2, 1] });
  const box = await mount(api);
  assert.deepEqual(names(box), ["#Beta", "#Alpha"]);
  click(keyOf(box, "Move #Alpha up"));
  click(saveBtn(box));
  await settle();
  assert.deepEqual(puts(api).map((c) => [c.path, c.body]), [["/api/v1/settings/site_menu", { value: tags(1, 2) }]]);
});

test("once site_menu is saved it alone counts, an empty one included", async () => {
  const box = await mount(fakeApi({ stored: [2, 1], menu: [] }));
  assert.deepEqual(names(box), []);
});

test("tags, pages and links show in the stored order; a draft or deleted page drops out and is counted", async () => {
  const menu = [{ page: 20 }, { tag: 1 }, { label: "GitHub", url: "https://github.com/x" }, { page: 22 }, { page: 99 }];
  const box = await mount(fakeApi({ menu }));
  assert.deepEqual(names(box), ["About", "#Alpha", "GitHub"]);
  assert.deepEqual([...box.querySelectorAll(".chips [data-kind]")].map((c) => c.dataset.kind), ["page", "tag", "link"]);
  assert.equal(box.querySelector('[data-id="link:GitHub:https://github.com/x"] span').title, "https://github.com/x");
  assert.match(box.textContent, /2 items that no longer exist or are no longer published were removed/);
  assert.equal(saveBtn(box).disabled, false);
});

test("adding a page: the list offers published pages not yet in the menu; Add puts it last", async () => {
  const api = fakeApi({ menu: [{ page: 20 }] });
  const box = await mount(api);
  const select = box.querySelector("#menu-page");
  assert.deepEqual([...select.options].map((o) => o.textContent), [en["admin.options.menu_page_pick"], "Now"]);
  const add = [...box.querySelectorAll("button")].find((b) => b.textContent === en["admin.options.menu_page_add"]);
  assert.equal(add.disabled, true, "nothing chosen yet");
  select.value = "21";
  select.dispatchEvent(new win.Event("change", { bubbles: true }));
  assert.equal(add.disabled, false);
  click(add);
  assert.deepEqual(names(box), ["About", "Now"]);
  assert.equal(select.disabled, true, "no page left to offer");
  click(saveBtn(box));
  await settle();
  assert.deepEqual(puts(api).map((c) => c.body), [{ value: [{ page: 20 }, { page: 21 }] }]);
});

test("adding a link: a script or data address is refused under the field; a good one joins the end", async () => {
  const api = fakeApi({ menu: tags(1) });
  const box = await mount(api);
  const label = box.querySelector("#menu-link-label");
  const url = box.querySelector("#menu-link-url");
  const add = [...box.querySelectorAll("button")].find((b) => b.textContent === en["admin.options.menu_link_add"]);
  const err = box.querySelector("#menu-link-err");
  for (const bad of ["javascript:alert(1)", "data:text/html,x", "//evil.test", "about"]) {
    type(label, "Bad");
    type(url, bad);
    click(add);
    assert.equal(err.textContent, en["admin.options.menu_link_bad_url"], bad);
    assert.equal(url.getAttribute("aria-invalid"), "true");
    assert.deepEqual(names(box), ["#Alpha"], `${bad} is not added`);
  }
  type(label, "");
  type(url, "/about");
  click(add);
  assert.equal(err.textContent, en["admin.options.menu_link_bad_label"].replace("{n}", "40"));
  type(label, "  GitHub ");
  type(url, "https://github.com/x");
  click(add);
  assert.equal(err.textContent, "");
  assert.deepEqual(names(box), ["#Alpha", "GitHub"]);
  assert.equal(label.value, "");
  // The same label and address is the same link; another label on it is another, as on the Worker.
  type(label, "GitHub");
  type(url, "https://github.com/x");
  click(add);
  assert.equal(err.textContent, en["admin.options.menu_link_dup"]);
  type(label, "Code");
  type(url, "https://github.com/x");
  click(add);
  assert.equal(err.textContent, "");
  // C1 controls are refused like the Worker's (char::is_control).
  type(label, "Bad\u0085");
  type(url, "/about");
  click(add);
  assert.equal(err.textContent, en["admin.options.menu_link_bad_label"].replace("{n}", "40"));
  type(label, "Bad");
  type(url, "/ab\u0090out");
  click(add);
  assert.equal(err.textContent, en["admin.options.menu_link_bad_url"]);
  // The Worker counts the address in UTF-8 bytes (url.len() <= 500): 301 characters but 901 bytes.
  assert.equal(m.urlError(`/${"a".repeat(499)}`), null, "500 bytes fit");
  assert.equal(m.urlError(`/${"\u1ea1".repeat(166)}`), null, "499 bytes fit");
  assert.notEqual(m.urlError(`/${"\u1ea1".repeat(167)}`), null, "502 bytes do not");
  type(url, `/${"\u1ea1".repeat(300)}`);
  click(add);
  assert.equal(err.textContent, en["admin.options.menu_link_bad_url"]);
  click(saveBtn(box));
  await settle();
  assert.deepEqual(puts(api).map((c) => c.body), [
    { value: [{ tag: 1 }, { label: "GitHub", url: "https://github.com/x" }, { label: "Code", url: "https://github.com/x" }] },
  ]);
});

test("the page picker follows next_cursor, so a blog with over a hundred pages can add any of them", async () => {
  const api = fakeApi({ menu: tags(1) });
  const inner = api.call;
  api.call = async (method, path, body) => {
    if (method === "GET" && path === "/api/v1/posts?kind=page&status=published&limit=100") return { ok: true, value: { posts: [{ id: 20, title: "About" }], next_cursor: "c2" } };
    if (method === "GET" && path === "/api/v1/posts?kind=page&status=published&limit=100&cursor=c2") return { ok: true, value: { posts: [{ id: 21, title: "Now" }], next_cursor: null } };
    return inner(method, path, body);
  };
  const box = await mount(api);
  const options = [...box.querySelectorAll("#menu-page option")].map((o) => o.textContent).slice(1);
  assert.deepEqual(options, ["About", "Now"]);
});

test("unsaved menu edits hold an admin link and ask before leaving; untouched, the link goes", async (t) => {
  // settings-leave.ts asks the forms with a page Event: happy-dom's, as in a browser (Node's own is not dispatched to its listeners).
  const own = globalThis.Event;
  globalThis.Event = win.Event;
  t.after(() => (globalThis.Event = own));
  const box = await mount(fakeApi({ stored: [1, 2] }));
  const link = Object.assign(document.createElement("a"), { href: "/admin/settings/users", textContent: "People" });
  box.prepend(link);
  m.holdLeave(box);
  // Whether the click was held: happy-dom's dispatchEvent answers true even when a capturing listener prevented it.
  const held = () => {
    const e = new win.MouseEvent("click", { bubbles: true, cancelable: true, button: 0 });
    link.dispatchEvent(e);
    return e.defaultPrevented;
  };
  assert.equal(held(), false, "nothing changed: not held");
  win.history.replaceState(null, "", "/admin/settings/appearance"); // happy-dom followed that link itself
  click(keyOf(box, "Remove #Beta from the menu"));
  assert.equal(held(), true, "an unsaved removal holds the link");
  assert.equal(document.querySelector(".confirm strong").textContent, en["admin.settings.leave_title"]);
  assert.deepEqual(names(box), ["#Alpha"], "the edit is still there");
});

// --- The footer menu: the same form, its own setting and ids ---

test("footer menu: never saved, it opens with the list pages and the feed, and Save is off", async () => {
  const api = fakeApi({ stored: [1] });
  const box = await mount(api, { area: "both" });
  const foot = footSec(box);
  assert.deepEqual(names(mainSec(box)), ["#Alpha"]);
  assert.deepEqual(names(foot), ["Tags", "Series", "Archive", "RSS feed"]);
  assert.equal(foot.querySelector(".chips").getAttribute("aria-label"), "Items in the footer menu");
  assert.equal(saveBtn(foot), undefined, "its own Save label");
  const save = [...foot.querySelectorAll("button")].find((b) => b.textContent === en["admin.options.foot_save"]);
  assert.equal(save.disabled, true);
  assert.equal(foot.querySelector("#foot-index").disabled, true, "all four are in: nothing left to add");
  for (const id of ["#foot-add", "#foot-page", "#foot-link-label", "#foot-link-url"]) assert.ok(foot.querySelector(id), id);
  assert.equal(box.querySelectorAll("#menu-page").length, 1, "no id is used twice");
});

test("footer menu: remove, move, add a list page, a page and a link; Save writes site_footer_menu only", async () => {
  const api = fakeApi({});
  const box = await mount(api, { area: "both" });
  const foot = footSec(box);
  const save = () => [...foot.querySelectorAll("button")].find((b) => b.textContent === en["admin.options.foot_save"]);
  click(keyOf(foot, "Remove Series from the menu"));
  click(keyOf(foot, "Move RSS feed up"));
  assert.deepEqual(names(foot), ["Tags", "RSS feed", "Archive"]);
  const index = foot.querySelector("#foot-index");
  assert.deepEqual([...index.options].map((o) => o.textContent), [en["admin.options.menu_index_pick"], "Series"]);
  index.value = "series";
  index.dispatchEvent(new win.Event("change", { bubbles: true }));
  click([...foot.querySelectorAll("button")].find((b) => b.textContent === en["admin.options.menu_index_add"]));
  const page = foot.querySelector("#foot-page");
  page.value = "20";
  page.dispatchEvent(new win.Event("change", { bubbles: true }));
  click([...foot.querySelectorAll("button")].find((b) => b.textContent === en["admin.options.menu_page_add"]));
  type(foot.querySelector("#foot-link-label"), "GitHub");
  type(foot.querySelector("#foot-link-url"), "https://github.com/x");
  click([...foot.querySelectorAll("button")].find((b) => b.textContent === en["admin.options.menu_link_add"]));
  assert.deepEqual(names(foot), ["Tags", "RSS feed", "Archive", "Series", "About", "GitHub"]);
  assert.equal(save().disabled, false);
  click(save());
  await settle();
  assert.deepEqual(
    puts(api).map((c) => [c.path, c.body]),
    [["/api/v1/settings/site_footer_menu", { value: [{ index: "tags" }, { index: "feed" }, { index: "archive" }, { index: "series" }, { page: 20 }, { label: "GitHub", url: "https://github.com/x" }] }]],
  );
  assert.equal(foot.querySelector(".btn-row [role=status]").textContent, "Saved.");
  assert.equal(save().disabled, true);
  assert.equal(api.state.menu, undefined, "the main menu is not written");
});

test("footer menu: emptied and saved, it stays empty (no links), and a stored one loads in its order", async () => {
  const api = fakeApi({});
  const box = await mount(api, { area: "both" });
  const foot = footSec(box);
  for (const n of ["Tags", "Series", "Archive", "RSS feed"]) click(keyOf(foot, `Remove ${n} from the menu`));
  assert.equal(foot.querySelector(".chips").hidden, true);
  assert.equal(foot.querySelector(".chips + p.hint").textContent, en["admin.options.foot_empty"]);
  click([...foot.querySelectorAll("button")].find((b) => b.textContent === en["admin.options.foot_save"]));
  await settle();
  assert.deepEqual(puts(api).map((c) => c.body), [{ value: [] }]);
  const again = await mount(api, { area: "both" });
  assert.deepEqual(names(footSec(again)), [], "an empty saved menu is not the default");
  api.state.footer = [{ label: "Mail", url: "mailto:a@b.c" }, { index: "archive" }, { page: 20 }, { index: "nope" }];
  const stored = await mount(api, { area: "both" });
  assert.deepEqual(names(footSec(stored)), ["Mail", "Archive", "About"], "an unknown item is left out");
});

