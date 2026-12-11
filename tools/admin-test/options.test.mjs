// Settings > Appearance and Plugins (web/admin/src/options/) in happy-dom against a fake Api:
// each field type with its limits, only changed keys sent with typed values, per-field and
// whole-form reset, server errors on the field, offline, plugin switches, and the empty and
// unavailable states.
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, readdirSync, renameSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/settings/appearance" });
for (const k of ["document", "location", "history", "Node", "HTMLElement", "Event", "CustomEvent", "addEventListener", "removeEventListener", "requestAnimationFrame", "ResizeObserver"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });

/** The flat `section.key` table of a core locale file. */
function localeTable(lang) {
  const out = {};
  let section = "";
  for (const line of readFileSync(new URL(`../../locales/${lang}.toml`, import.meta.url), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) out[`${section}.${kv[1]}`] = kv[2];
  }
  return out;
}
const en = localeTable("en");

// The test passes all English text as core, so the area files (loadArea) have nothing to add.
const allLoaded = async () => ({ messages: {}, fallback: {} });

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { mountSettings } from ${JSON.stringify(src("settings.ts"))};
      export { initI18n } from ${JSON.stringify(src("i18n.ts"))};
      export { startThemes } from ${JSON.stringify(src("early.ts"))};`,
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

// The same entry built as the admin is: split, so options/extra.ts (the image and list controls)
// is its own file, fetched by a dynamic import(). Each load of that chunk is counted.
const dir = mkdtempSync(join(tmpdir(), "options-split-"));
await build({
  stdin: {
    contents: `export { mountSettings } from ${JSON.stringify(src("settings.ts"))};
      export { initI18n } from ${JSON.stringify(src("i18n.ts"))};
      export { startThemes } from ${JSON.stringify(src("early.ts"))};`,
    resolveDir: new URL("tools/", root).pathname,
    loader: "ts",
  },
  bundle: true,
  splitting: true,
  outdir: dir,
  chunkNames: "[name]-[hash]",
  format: "esm",
  logLevel: "silent",
  nodePaths: [new URL("tools/node_modules", root).pathname],
});
const files = readdirSync(dir);
const extraFile = files.find((f) => /^extra-/.test(f));
assert.ok(extraFile, `split build has an extra chunk (got ${files.join(", ")})`);
writeFileSync(join(dir, extraFile), `globalThis.__extraLoads = (globalThis.__extraLoads ?? 0) + 1;\n${readFileSync(join(dir, extraFile), "utf8")}`);
const ms = await import(join(dir, "stdin.js"));

/** `GET /api/v1/site/icons` when every PNG icon is current: nothing to draw. */
const ICONS_FRESH = { hash: "0".repeat(64), sizes: [180, 192, 512].map((size) => ({ size, fresh: true, src: "/icon.svg", plate: null })) };
const tick = () => new Promise((r) => setTimeout(r, 0));
const settle = async () => {
  for (let i = 0; i < 8; i++) await tick();
};

const opt = (key, type, extra = {}) => ({
  key,
  label: `L ${key}`,
  help: null,
  type,
  label_key: `options.${key}`,
  help_key: null,
  group: null,
  icon: null,
  token: null,
  was: null,
  min: null,
  max: null,
  step: null,
  default: null,
  choices: [],
  max_len: null,
  max_items: null,
  format: null,
  ...extra,
});
const choices = (...v) => v.map((value) => ({ label: `C ${value}`, value, label_key: `options.${value}` }));
const DECLS = (name, options, groups = []) => ({ name, version: "0.2.0", lang: "en", groups, options });
const THEME = DECLS(
  "spring",
  [
    opt("title", "short_text", { default: "Hello", max_len: 60, group: "look" }),
    opt("bio", "long_text", { default: "", max_len: 300, group: "look" }),
    opt("size", "number", { default: 55, min: 0, max: 120, step: 5, group: "reading" }),
    opt("dense", "toggle", { default: true, group: "reading" }),
    opt("style", "choice", { default: "a", choices: choices("a", "b", "c"), group: "look", help: "Pick one" }),
    opt("menu", "choice", { default: "a", choices: choices("a", "b", "c", "d") }),
    opt("accent", "color", { default: { light: "#8a2d6f", dark: "#e2a3d2" }, group: "look" }),
    opt("logo", "image", { default: "" }),
    opt("links", "list", { default: ["x"], max_len: 10, max_items: 3 }),
  ],
  [
    { key: "look", label: "Look", label_key: "g.look", icon: null },
    { key: "reading", label: "Reading", label_key: "g.reading", icon: null },
  ],
);
const ACTIVE = { name: "spring", version: "0.2.0", description: null, author: null, active: true, source: "embedded", available: true };

/** `routes` maps "METHOD path" to a result; GETs of the lists default to the fixtures above. */
async function mount(section, { themes = [ACTIVE], decls = THEME, stored = {}, plugins = [], pluginDecls = {}, pluginStored = {}, offline: off = false, fail = {}, hold = false, mod = m, role = "owner" } = {}) {
  mod.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en }, allLoaded);
  let offline = off;
  const calls = [];
  let release;
  const gate = new Promise((r) => (release = r));
  const ok = (value) => ({ ok: true, value });
  const api = {
    call: async (method, path, body) => {
      // Appearance saves redraw stale PNG icons (settings-icons.ts, tested in the browser): all current here.
      if (path === "/api/v1/site/icons") return ok(ICONS_FRESH);
      calls.push({ method, path, body });
      const key = `${method} ${path.split("?")[0]}`;
      if (fail[key]) return { ok: false, error: fail[key] };
      if (method === "GET") {
        // Only the `?lang=` URLs answer: the screens must ask for the list in the UI language.
        if (path === "/api/v1/themes?lang=en") return ok({ themes });
        if (path === "/api/v1/plugins?lang=en") return ok({ plugins });
        // The uploaded-themes panel under the theme list (packages/index.ts, its own tests).
        if (path === "/api/v1/packages") return ok({ packages: [] });
        let hit = /^\/api\/v1\/themes\/([^/]+)\/declarations/.exec(path);
        if (hit) return ok(decls);
        if (/^\/api\/v1\/themes\/[^/]+\/options$/.test(path)) return ok({ options: stored });
        hit = /^\/api\/v1\/plugins\/([^/]+)\/declarations/.exec(path);
        if (hit) return pluginDecls[hit[1]] ? ok(pluginDecls[hit[1]]) : { ok: false, error: { code: "store.not_found", status: 404 } };
        hit = /^\/api\/v1\/plugins\/([^/]+)\/options$/.exec(path);
        if (hit) return ok({ options: pluginStored[hit[1]] ?? {} });
      }
      if (hold) await gate;
      return ok(undefined);
    },
  };
  const box = document.createElement("div");
  document.body.append(box);
  mod.mountSettings(box, api, { role, offline: () => offline, section });
  await settle();
  const $ = (s) => box.querySelector(s);
  const type = (sel, v) => {
    const el = $(sel);
    el.value = v;
    el.dispatchEvent(new win.Event(el.tagName === "SELECT" ? "change" : "input", { bubbles: true }));
  };
  const flip = (sel) => {
    const el = $(sel);
    el.checked = !el.checked;
    el.dispatchEvent(new win.Event("change", { bubbles: true }));
  };
  const click = (el) => el.dispatchEvent(new win.MouseEvent("click", { bubbles: true, cancelable: true }));
  const save = () => $("button[type=submit]");
  const submit = async () => {
    $("form").dispatchEvent(new win.Event("submit", { bubbles: true, cancelable: true }));
    await settle();
  };
  const writes = () => calls.filter((c) => c.method !== "GET");
  return { box, $, type, flip, click, setFail: (k, v) => (v ? (fail[k] = v) : delete fail[k]), save, submit, calls, writes, release, go: (v) => { offline = v; win.dispatchEvent(new win.Event(v ? "offline" : "online")); } };
}

test("Appearance: each field type renders with its limits", async () => {
  const s = await mount("appearance");
  assert.match(s.$("header.sec").textContent, /Appearance/);
  // The theme list names the active theme and version; the header no longer repeats it.
  assert.doesNotMatch(s.$("header.sec").textContent, /version/);
  const title = s.$("#app-title");
  assert.equal(title.getAttribute("maxlength"), "60");
  assert.equal(title.getAttribute("placeholder"), "Hello");
  assert.equal(s.$("label[for=app-title]").textContent, "L title");
  assert.equal(s.$("#app-bio").tagName, "TEXTAREA");
  assert.equal(s.$("#app-bio").getAttribute("maxlength"), "300");
  const size = s.$("#app-size");
  assert.deepEqual([size.type, size.getAttribute("min"), size.getAttribute("max"), size.getAttribute("step")], ["number", "0", "120", "5"]);
  assert.equal(size.value, "55", "an absent key shows its default");
  const dense = s.$("#app-dense");
  assert.deepEqual([dense.type, dense.getAttribute("role"), dense.checked], ["checkbox", "switch", true]);
  assert.equal(s.$("#app-style").querySelectorAll("button").length, 3, "up to three choices are a segmented control");
  assert.equal(s.$("#app-menu").tagName, "SELECT", "more choices are a menu");
  assert.equal(s.$("#app-menu").querySelectorAll("option").length, 4);
  assert.equal(s.$("#app-accent-light").value, "#8a2d6f");
  assert.equal(s.$("#app-accent-dark").value, "#e2a3d2");
  assert.equal(s.box.querySelectorAll("#app-accent input[type=color]").length, 2);
  assert.equal(s.$("#app-logo").type, "number");
  assert.equal(s.$("#app-links").querySelectorAll("input").length, 1);
  assert.match(s.$("#app-links").parentElement.textContent, /Up to 3 items/);
  assert.equal(s.save().disabled, true, "nothing changed yet");
});

/** The spring theme's own width option (limits from theme.toml, label from its en locale). */
function springWidth() {
  const toml = readFileSync(new URL("themes/spring/theme.toml", root), "utf8");
  const block = /\[options\.width\]([\s\S]*?)\n\[/.exec(toml)[1];
  const key = (k) => /^"?(.*?)"?$/.exec(new RegExp(`^${k} = (.*?)(?: #.*)?$`, "m").exec(block)[1].trim())[1];
  const locale = readFileSync(new URL("themes/spring/locales/en.toml", root), "utf8");
  const text = (k) => new RegExp(`^${k} = "(.*)"$`, "m").exec(locale)[1];
  return opt("width", key("type"), {
    default: Number(key("default")),
    min: Number(key("min")),
    max: Number(key("max")),
    step: Number(key("step")),
    group: "look",
    label: text("width"),
    help: text("width_help"),
  });
}

test("Appearance: spring's text column width is a number field; out of range or fractional is refused, 900 saves only width", async () => {
  const decls = DECLS("spring", [springWidth()], [{ key: "look", label: "Look", label_key: "g.look", icon: null }]);
  const s = await mount("appearance", { decls });
  const w = s.$("#app-width");
  assert.deepEqual([w.type, w.getAttribute("min"), w.getAttribute("max"), w.getAttribute("step"), w.value], ["number", "480", "1280", "1", "608"]);
  assert.match(w.closest(".field").textContent, /Text column width/);
  assert.match(w.closest(".field").textContent, /480\u20131280/);
  s.type("#app-width", "1300");
  await s.submit();
  assert.equal(s.writes().length, 0, "1300 is not sent");
  assert.equal(w.getAttribute("aria-invalid"), "true");
  assert.match(s.$("#app-width-err").textContent, /from 480 to 1,280/);
  s.type("#app-width", "600.5");
  await s.submit();
  assert.equal(s.writes().length, 0, "600.5 is not sent");
  assert.match(s.$("#app-width-err").textContent, /steps of 1/);
  s.type("#app-width", "900");
  assert.equal(s.save().disabled, false);
  await s.submit();
  assert.deepEqual(s.writes().map((c) => [c.method, c.path, c.body]), [["PUT", "/api/v1/themes/spring/options/width", { value: 900 }]]);
});

test("Appearance: groups are sections with headings, in the declared order; help and default are described", async () => {
  const s = await mount("appearance");
  const heads = [...s.box.querySelectorAll("form h4.grp")].map((x) => x.textContent);
  assert.deepEqual(heads, ["Look", "Reading"]);
  const secs = [...s.box.querySelectorAll("form section")];
  assert.equal(secs[1].getAttribute("aria-labelledby"), s.$("form h4.grp").id);
  assert.equal(secs[0].getAttribute("aria-labelledby"), null);
  // Options without a group come first, in their own unlabelled section.
  assert.ok(s.$("form section:first-child").querySelector("#app-menu"));
  assert.deepEqual([...secs[1].querySelectorAll("label[for]")].map((x) => x.getAttribute("for")).slice(0, 2), ["app-title", "app-bio"]);
  assert.match(s.$("#app-style").getAttribute("aria-describedby"), /app-style-help/);
  assert.match(s.$("#app-style-def").textContent, /Default: C a/);
  assert.match(s.$("#app-size-def").textContent, /Default: 55/);
  assert.match(s.$("#app-dense-def").textContent, /Default: On/);
});

test("Appearance: neighbours of one kind pair up two by two in declared order; an odd toggle keeps the left half; segs, text, colors span", async () => {
  const c = { choices: choices("w", "x", "y", "z"), default: "x" };
  const seg = { choices: choices("x", "y"), default: "x" };
  const types = [["style", "choice", c], ["width", "number", { default: 1 }], ["accent", "color", { default: { light: "#000000", dark: "#ffffff" } }], ["list", "choice", c], ["index", "choice", c], ["a", "toggle", { default: false }], ["b", "toggle", { default: false }], ["c", "toggle", { default: false }], ["credit", "short_text", { default: "" }], ["look", "choice", seg], ["n", "number", { default: 1 }]];
  const s = await mount("appearance", { decls: DECLS("spring", types.map(([k, t, x]) => opt(k, t, x))) });
  const half = (k) => s.$(`#app-${k}`).closest(".field").classList.contains("half");
  assert.deepEqual(types.map(([k]) => [k, half(k)]), [["style", true], ["width", true], ["accent", false], ["list", true], ["index", true], ["a", true], ["b", true], ["c", true], ["credit", false], ["look", false], ["n", false]]);
  assert.ok(s.$("#app-c").closest(".field").classList.contains("lone"), "the odd toggle is a lone half");
  assert.ok(!s.$("#app-a").closest(".field").classList.contains("lone"));
  assert.equal(s.$("#app-look").tagName, "DIV", "two choices draw as buttons, which do not wrap: the row is theirs");
  assert.ok(s.$("#app-style").closest("section").classList.contains("cols"), "the group is a .cols box");
  const field = (k) => s.$(`#app-${k}`).closest(".field");
  assert.equal(field("style").nextElementSibling, field("width"), "no field moves");
  assert.equal(field("width").nextElementSibling, field("accent"));
});

test("Appearance: a renamed option shows what the server resolved: the carried value as its own, an invalid old value as the default", async () => {
  const renamed = DECLS("spring", [opt("size", "number", { default: 55, min: 0, max: 120, step: 5, was: ["width"] })]);
  // The options answer already carries the validated old value under the new key (the page's own lookup).
  const carried = await mount("appearance", { decls: renamed, stored: { size: 20 } });
  assert.equal(carried.$("#app-size").value, "20");
  assert.equal(carried.save().disabled, true, "nothing to save: the page already uses it");
  const bar = () => carried.$("form .save-bar");
  assert.equal(bar().hidden, true, "opening with a carried value is not an edit: no Save bar, no leave prompt");
  assert.equal(carried.$("form").dispatchEvent(new win.Event("pb-leaving", { cancelable: true })), true, "a link goes");
  // Discard puts back the value the page uses.
  carried.type("#app-size", "35");
  assert.equal(bar().hidden, false);
  const discard = [...bar().querySelectorAll("button")].find((b) => b.textContent === "Discard");
  discard.click();
  await tick();
  assert.equal(carried.$("#app-size").value, "20", "Discard keeps the carried value");
  // An old value the new declaration refuses is not returned: the form shows the default, never a value the server would refuse.
  const invalid = await mount("appearance", { decls: renamed, stored: { width: 999 } });
  assert.equal(invalid.$("#app-size").value, "55");
});

test("Appearance: only changed keys are sent, with typed values", async () => {
  const s = await mount("appearance", { stored: { size: 20 } });
  assert.equal(s.$("#app-size").value, "20");
  s.type("#app-size", "35");
  s.flip("#app-dense");
  s.type("#app-title", "  Hi there ");
  s.click(s.$("#app-style").querySelectorAll("button")[1]);
  s.type("#app-accent-light", "#112233");
  s.type("#app-logo", "7");
  s.click(s.$("#app-links").querySelector(".btn"));
  s.box.querySelectorAll("#app-links input")[1].value = "second";
  s.box.querySelectorAll("#app-links input")[1].dispatchEvent(new win.Event("input", { bubbles: true }));
  assert.equal(s.save().disabled, false);
  // The document is shared by every test: only the toasts this save adds count.
  // A new toast replaces the old one: compare the elements, not the count.
  const toastsBefore = new Set(document.querySelectorAll(".toast"));
  await s.submit();
  const w = s.writes();
  const sent = Object.fromEntries(w.map((c) => [c.path.split("/").pop(), c.body.value]));
  assert.deepEqual(sent, { accent: { light: "#112233", dark: "#e2a3d2" }, dense: false, links: ["x", "second"], logo: 7, size: 35, style: "b", title: "Hi there" });
  assert.ok(w.every((c) => c.method === "PUT" && c.path.startsWith("/api/v1/themes/spring/options/")));
  assert.equal(typeof w.find((c) => c.path.endsWith("/size")).body.value, "number");
  // Nothing left unsaved: the Save bar goes, and its confirmation outlives it as one toast.
  assert.equal(s.$("form .save-bar").hidden, true);
  await settle();
  const toasts = [...document.querySelectorAll(".toast")].filter((x) => !toastsBefore.has(x));
  assert.deepEqual(toasts.map((x) => x.textContent), ["Saved."], "exactly one new toast, and it says Saved");
  assert.equal(s.save().disabled, true, "saved: nothing left to send");
  await s.submit();
  assert.equal(s.writes().length, 7, "a second save sends nothing");
});

test("Appearance: a value the server would refuse stays on the page, with the message on its field", async () => {
  const s = await mount("appearance");
  s.type("#app-size", "500");
  await s.submit();
  assert.equal(s.writes().length, 0);
  assert.equal(s.$("#app-size").getAttribute("aria-invalid"), "true");
  assert.match(s.$("#app-size").getAttribute("aria-describedby"), /app-size-err/);
  assert.match(s.$("#app-size-err").textContent, /from 0 to 120/);
  s.type("#app-size", "7");
  assert.equal(s.$("#app-size-err").hidden, true, "editing clears the message");
  await s.submit();
  assert.match(s.$("#app-size-err").textContent, /steps of 5/);
  s.type("#app-size", "");
  await s.submit();
  assert.match(s.$("#app-size-err").textContent, /Enter a number/);
  s.type("#app-size", "55");
  s.type("#app-accent-dark", "red");
  await s.submit();
  assert.match(s.$("#app-accent-err").textContent, /color code/);
  assert.equal(s.writes().length, 0);
});

test("Appearance: a server error lands on its field, the other keys still save", async () => {
  const s = await mount("appearance", { fail: { "PUT /api/v1/themes/spring/options/title": { code: "input.invalid", status: 400 } } });
  s.type("#app-title", "x");
  s.flip("#app-dense");
  await s.submit();
  assert.equal(s.writes().length, 2);
  assert.equal(s.$("#app-title-err").hidden, false);
  assert.equal(s.$("#app-title").getAttribute("aria-invalid"), "true");
  assert.match(s.$("#app-title").getAttribute("aria-describedby"), /app-title-err/);
  assert.equal(s.$("#app-dense-err").hidden, true);
  assert.match(s.$("form .save-bar [role=status]").textContent, /not saved/);
  assert.equal(s.save().disabled, false, "the failed key can be sent again");
});

test("Appearance: per-field reset writes the declared default", async () => {
  const s = await mount("appearance", { stored: { size: 20, accent: { dark: "#000000", light: "#ffffff" } } });
  const reset = (id) => s.$(`#app-${id}`).closest(".field").querySelector("button.linkbtn");
  assert.equal(reset("title").disabled, true, "already the default");
  s.click(reset("size"));
  await settle();
  assert.deepEqual(s.writes().map((c) => [c.path, c.body]), [["/api/v1/themes/spring/options/size", { value: 55 }]]);
  assert.equal(s.$("#app-size").value, "55");
  assert.equal(reset("size").disabled, true);
  s.click(s.box.querySelector("#app-accent").closest(".field").querySelector("button.linkbtn"));
  await settle();
  assert.deepEqual(s.writes()[1].body, { value: { light: "#8a2d6f", dark: "#e2a3d2" } });
  assert.match(reset("size").getAttribute("aria-label"), /Reset L size to its default/);
});

test("Appearance: reset all asks first, then deletes every stored option", async () => {
  const s = await mount("appearance", { stored: { size: 20, title: "Mine" } });
  const ask = [...s.box.querySelectorAll("form button")].find((b) => b.textContent === "Reset all to defaults");
  s.click(ask);
  assert.equal(s.writes().length, 0, "nothing is sent before the answer");
  const q = s.$("[role=group][aria-label='Reset all to defaults']");
  assert.equal(q.hidden, false);
  const buttons = [...q.querySelectorAll("button")];
  s.click(buttons[1]);
  assert.equal(s.writes().length, 0, "cancel sends nothing");
  s.click(ask);
  s.click(s.$("[role=group][aria-label='Reset all to defaults']").querySelector("button.danger"));
  await settle();
  assert.deepEqual(s.writes().map((c) => [c.method, c.path]), [["DELETE", "/api/v1/themes/spring/options"]]);
  assert.equal(s.$("#app-size").value, "55");
  assert.equal(s.$("#app-title").value, "Hello");
  assert.match(s.$("form .reset-row [role=status]").textContent, /back to its default/);
});

test("Appearance: offline turns Save off with a message, and back on when the network returns", async () => {
  const s = await mount("appearance", { offline: true });
  assert.match(s.$("form .reset-row [role=status]").textContent, /offline/i);
  s.type("#app-title", "x");
  assert.equal(s.save().disabled, true);
  s.go(false);
  assert.equal(s.$("form .reset-row [role=status]").textContent, "");
  assert.equal(s.save().disabled, false);
  s.go(true);
  assert.equal(s.save().disabled, true);
  assert.match(s.$("form .reset-row [role=status]").textContent, /offline/i);
});

test("Appearance: a list takes up to max_items and drops blank lines", async () => {
  const s = await mount("appearance", { stored: { links: ["a", "b"] } });
  const add = () => s.$("#app-links").querySelector(".btn");
  assert.equal(s.box.querySelectorAll("#app-links input")[0].getAttribute("maxlength"), "10");
  s.click(add());
  assert.equal(add().disabled, true, "three is the limit");
  assert.equal(s.box.querySelectorAll("#app-links input")[2].getAttribute("aria-label"), "Item 3");
  s.click(s.$("#app-links").querySelector("button.ib"));
  assert.equal(add().disabled, false);
  assert.equal(s.box.querySelectorAll("#app-links input").length, 2);
  s.box.querySelectorAll("#app-links input")[1].value = "  ";
  s.box.querySelectorAll("#app-links input")[1].dispatchEvent(new win.Event("input", { bubbles: true }));
  await s.submit();
  assert.deepEqual(s.writes()[0].body, { value: ["b"] });
});

test("Appearance: a theme with no options, a failed load and a retry", async () => {
  const none = await mount("appearance", { decls: DECLS("spring", []) });
  assert.match(none.box.textContent, /This theme has no options/);
  assert.equal(none.$("form"), null);

  let fails = true;
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en }, allLoaded);
  const calls = [];
  const api = {
    call: async (method, path) => {
      calls.push(path);
      if (fails) return { ok: false, error: { code: "network", status: 0 } };
      if (path === "/api/v1/themes?lang=en") return { ok: true, value: { themes: [ACTIVE] } };
      if (path.includes("declarations")) return { ok: true, value: THEME };
      return { ok: true, value: { options: {} } };
    },
  };
  const box = document.createElement("div");
  document.body.append(box);
  m.mountSettings(box, api, { role: "owner", offline: () => false, section: "appearance" });
  await settle();
  assert.ok(box.querySelector("[role=alert]"));
  // The intro is drawn before the data arrives; a failure must replace it, not sit above the error.
  assert.equal(box.querySelector("header.sec"), null, "no half-screen: intro gone when the load fails");
  assert.equal(box.querySelector(".skel"), null);
  fails = false;
  [...box.querySelectorAll("button")].find((b) => b.textContent === "Try again" || b.className.includes("btn")).click();
  await settle();
  assert.ok(box.querySelector("form"), "retry draws the form");
});

test("Appearance: a bound theme that did not load is said plainly, with no form", async () => {
  const bad = { name: "journal", version: null, description: null, author: null, active: false, source: "pushed", available: false };
  // The server answers the alias 409 when the bound theme did not load; the list names it.
  const gone = { code: "theme.unavailable", status: 409 };
  const b = await mount("appearance", { themes: [ACTIVE, bad], fail: { "GET /api/v1/themes/_active/declarations": gone } });
  assert.match(b.$("[role=alert]").textContent, /The theme journal did not load/);
  assert.equal(b.$("form"), null);
  const rows = [...b.box.querySelectorAll("section[aria-label=Themes] .pk")];
  assert.equal(rows.length, 2, "the list stays");
  assert.match(rows[1].textContent, /journal.*Did not load/);
  assert.equal(rows[1].querySelector(".usr-tag"), null);
});

test("Appearance: a theme that did not load is a plain row; the active theme's form still shows", async () => {
  const bad = { name: "journal", version: null, description: null, author: null, active: false, source: "pushed", available: false };
  const a = await mount("appearance", { themes: [ACTIVE, bad] });
  const rows = [...a.box.querySelectorAll("section[aria-label=Themes] .pk")];
  assert.match(rows[1].textContent, /journal.*Did not load/);
  assert.equal(rows[1].querySelector(".usr-tag"), null);
  assert.ok(a.$("form"));
});

test("Appearance: every theme is a row with version, description, author and an Active badge on the active one, then one hint", async () => {
  const pushed = { name: "journal", version: "1.2.0", description: "Serif.", author: "Lan", active: false, source: "pushed", available: true };
  const s = await mount("appearance", { themes: [{ ...ACTIVE, description: "Calm.", author: "plumblog" }, pushed] });
  const sec = s.$("section[aria-label=Themes]");
  const rows = [...sec.querySelectorAll(".pk")];
  assert.deepEqual(rows.map((r) => r.querySelector(".pk-name").textContent), ["spring0.2.0", "journal1.2.0"]);
  assert.match(rows[0].textContent, /Calm\..*by plumblog.*Active/);
  assert.match(rows[1].textContent, /Serif\..*by Lan/);
  assert.doesNotMatch(rows[1].textContent, /Active/);
  assert.equal(sec.querySelector("button"), null, "no switching yet");
  assert.equal(sec.querySelector("p.hint code").textContent, "blog theme push <folder>");
  assert.equal(sec.querySelector("p.hint").textContent, "Add a theme with blog theme push <folder>");
  assert.ok(s.$("header.sec").compareDocumentPosition(sec) & 4, "the list is above the options form");
  assert.ok(sec.compareDocumentPosition(s.$("form")) & 4);
});

test("Appearance: a writer's 403 on the theme list is a plain no-permission message", async () => {
  const w = await mount("appearance", { fail: { "GET /api/v1/themes": { code: "auth.forbidden", status: 403 } } });
  assert.match(w.box.textContent, /Only the owner can open Settings/);
  assert.equal(w.$("form"), null);
});

test("Settings list shows Appearance and Plugins for the owner only", async () => {
  const s = await mount("appearance");
  assert.deepEqual([...s.box.querySelectorAll(".subnav a")].map((a) => a.textContent), ["General", "People", "Appearance", "Plugins", "Comments", "Webhooks", "Redirects", "Update", "System log"]);
  assert.equal(s.$(".subnav a[aria-current=page]").textContent, "Appearance");
  const box = document.createElement("div");
  m.mountSettings(box, { call: async () => ({ ok: false, error: { code: "network", status: 0 } }) }, { role: "writer", offline: () => false });
  assert.deepEqual([...box.querySelectorAll(".subnav a")].map((a) => a.textContent), []);
});

const PLUGINS = [
  { name: "news", version: "1.0.0", description: "News bar.", author: null, enabled: true, disabled_reason: null, updated_at: 1, available: true, missing: [] },
  { name: "bar", version: "1.0.0", description: null, author: "plumblog", enabled: false, disabled_reason: "it failed", updated_at: 2, available: true, missing: [] },
  { name: "quiet", version: "1.0.0", description: null, author: null, enabled: false, disabled_reason: null, updated_at: 3, available: true, missing: [] },
];
const PDECLS = {
  news: DECLS("news", [opt("heading", "short_text", { default: "Join", max_len: 40 })]),
  bar: DECLS("bar", [opt("thin", "toggle", { default: false })]),
  quiet: DECLS("quiet", []),
};

// Contrast ratio of two #rrggbb colors (WCAG 2), to check the "+" stays readable on any color.
const lum = (hex) => {
  const n = Number.parseInt(hex.slice(1, 7), 16);
  const c = [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((v) => (v / 255 <= 0.04045 ? v / 255 / 12.92 : ((v / 255 + 0.055) / 1.055) ** 2.4));
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
};
const contrast = (a, b) => {
  const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
};
const rgbHex = (rgb) => (rgb.startsWith("#") ? rgb : `#${rgb.match(/\d+/g).slice(0, 3).map((v) => Number(v).toString(16).padStart(2, "0")).join("")}`);
const key = (el, k) => el.dispatchEvent(new win.KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
const swatches = (s, mode) => {
  const group = s.$(`#app-accent-${mode}`).closest(".pot-row").querySelector("[role=radiogroup]");
  return { group, theme: group.querySelectorAll("[role=radio]")[0], mine: group.querySelectorAll("[role=radio]")[1] };
};

test("Appearance: a color is a radio group per mode (the theme's color, then a custom one) with its code", async () => {
  const s = await mount("appearance", { stored: { accent: { light: "#112233", dark: "#e2a3d2" } } });
  const { group, theme, mine } = swatches(s, "light");
  assert.equal(group.getAttribute("aria-labelledby"), "app-accent-light-mode");
  assert.equal(s.$("#app-accent-light-mode").textContent, "Light");
  assert.equal(group.querySelectorAll("[role=radio]").length, 2, "both swatches are radios of one group");
  assert.equal(theme.getAttribute("aria-label"), "Default: #8a2d6f");
  assert.equal(theme.style.getPropertyValue("--pot-color"), "#8a2d6f");
  assert.deepEqual([theme.getAttribute("aria-checked"), mine.getAttribute("aria-checked")], ["false", "true"], "a stored color of its own checks the custom swatch");
  assert.equal(mine.getAttribute("aria-label"), "Custom: #112233");
  assert.equal(mine.style.getPropertyValue("--pot-color"), "#112233");
  assert.deepEqual([theme.tabIndex, mine.tabIndex], [-1, 0], "roving focus: only the checked swatch is in the Tab order");
  const picker = group.querySelector("input[type=color]");
  assert.equal(picker.value, "#112233");
  assert.deepEqual([picker.tabIndex, picker.getAttribute("aria-hidden")], [-1, "true"], "the hidden picker is never a Tab stop");
  const dark = swatches(s, "dark");
  assert.deepEqual([dark.theme.getAttribute("aria-checked"), dark.mine.getAttribute("aria-checked")], ["true", "false"], "the theme's color checks its own swatch");
  assert.equal(dark.mine.getAttribute("aria-label"), "Custom color");
  s.click(theme);
  assert.equal(s.$("#app-accent-light").value, "#8a2d6f", "the theme swatch puts its color back");
  assert.deepEqual([theme.getAttribute("aria-checked"), mine.getAttribute("aria-checked")], ["true", "false"]);
  assert.equal(s.save().disabled, false);
  picker.value = "#00aa00";
  picker.dispatchEvent(new win.Event("input", { bubbles: true }));
  assert.equal(s.$("#app-accent-light").value, "#00aa00", "the picker writes the code");
  assert.equal(mine.getAttribute("aria-checked"), "true");
  s.type("#app-accent-dark", "#abc");
  assert.equal(dark.mine.style.getPropertyValue("--pot-color"), "#aabbcc", "a short code paints the custom swatch");
  await s.submit();
  assert.deepEqual(s.writes().map((c) => c.body.value), [{ light: "#00aa00", dark: "#abc" }]);
});

test("Appearance: arrow keys move between the swatches and select, like any radio group", async () => {
  const s = await mount("appearance", { stored: { accent: { light: "#112233", dark: "#e2a3d2" } } });
  document.body.append(s.box);
  const { theme, mine } = swatches(s, "light");
  mine.focus();
  key(mine, "ArrowLeft");
  assert.equal(document.activeElement, theme);
  assert.deepEqual([theme.getAttribute("aria-checked"), s.$("#app-accent-light").value, theme.tabIndex, mine.tabIndex], ["true", "#8a2d6f", 0, -1]);
  key(theme, "ArrowDown");
  assert.equal(document.activeElement, mine);
  assert.deepEqual([mine.getAttribute("aria-checked"), s.$("#app-accent-light").value], ["true", "#112233"], "back to the last custom color");
  key(mine, "ArrowUp");
  key(theme, "Tab");
  assert.equal(theme.getAttribute("aria-checked"), "true", "Tab is left to the browser");
  // With no custom color yet, an arrow only moves focus: Enter or Space then opens the picker.
  const dark = swatches(s, "dark");
  dark.theme.focus();
  key(dark.theme, "ArrowRight");
  assert.equal(document.activeElement, dark.mine);
  assert.deepEqual([dark.theme.getAttribute("aria-checked"), s.$("#app-accent-dark").value], ["true", "#e2a3d2"]);
});

test("Appearance: an empty color code means the theme's color, not a custom one", async () => {
  const s = await mount("appearance");
  const { theme, mine } = swatches(s, "light");
  s.type("#app-accent-light", "");
  assert.deepEqual([theme.getAttribute("aria-checked"), mine.getAttribute("aria-checked")], ["true", "false"]);
  assert.equal(s.save().disabled, true, "empty is the default: nothing to save");
  s.type("#app-accent-light", "#123456");
  s.type("#app-accent-light", "");
  assert.equal(s.save().disabled, true);
  assert.equal(s.$("#app-accent-light").closest(".pot-row").querySelector("svg").style.getPropertyValue("color"), "", "the + is plain again");
});

test("Appearance: the + on a custom color is black or white, at least 4.5:1 against it", async () => {
  const s = await mount("appearance");
  const plus = () => s.$("#app-accent-light").closest(".pot-row").querySelector(".pot.custom svg");
  // Not the theme's own #8a2d6f: that one checks the theme swatch, and the "+" stays plain.
  for (const c of ["#ffffff", "#ffff00", "#e2a3d2", "#777777", "#767676", "#3b5bdb", "#8a2d70", "#000000", "#00ff00", "#ff0000"]) {
    s.type("#app-accent-light", c);
    const ink = rgbHex(plus().style.getPropertyValue("color"));
    assert.ok(contrast(ink, c) >= 4.5, `${ink} on ${c}: ${contrast(ink, c).toFixed(2)}:1`);
  }
});

test("Appearance: the color control on a failed save, offline and without permission", async () => {
  const forbidden = { "PUT /api/v1/themes/spring/options/accent": { code: "auth.forbidden", status: 403 } };
  let s = await mount("appearance", { fail: forbidden });
  s.click(swatches(s, "light").mine);
  s.type("#app-accent-light", "#123456");
  await s.submit();
  // A server error names no code, so both inputs carry it; the group stays described by it.
  for (const m of ["light", "dark"]) {
    assert.equal(s.$(`#app-accent-${m}`).getAttribute("aria-invalid"), "true", m);
    assert.equal(s.$(`#app-accent-${m}`).getAttribute("aria-describedby"), "app-accent-err", m);
  }
  assert.match(s.$("#app-accent").getAttribute("aria-describedby"), /app-accent-err/);
  assert.match(s.$("#app-accent-err").textContent, /Only the owner/);
  assert.equal(s.$("#app-accent-light").value, "#123456", "the choice stays on the page to try again");
  assert.equal(swatches(s, "light").mine.getAttribute("aria-checked"), "true");

  s = await mount("appearance", { fail: { "PUT /api/v1/themes/spring/options/accent": { code: "network", status: 0 } } });
  s.type("#app-accent-light", "#123456");
  await s.submit();
  assert.equal(s.$("#app-accent-err").hidden, false);
  assert.match(s.$("form .save-bar [role=status]").textContent, /not saved/);

  s = await mount("appearance", { offline: true, stored: { accent: { light: "#112233", dark: "#e2a3d2" } } });
  s.click(swatches(s, "light").theme);
  assert.equal(s.$("#app-accent-light").value, "#8a2d6f", "offline, the swatches still work on the page");
  assert.equal(s.save().disabled, true);
  assert.match(s.$("form .reset-row [role=status]").textContent, /offline/i);
});

test("Appearance: one offered choice is shown as text, with nothing to pick or reset", async () => {
  const decls = DECLS("spring", [opt("style", "choice", { default: "a", choices: choices("a") }), opt("size", "number", { default: 55 })]);
  const s = await mount("appearance", { decls });
  const one = s.$("#app-style");
  assert.equal(one.tagName, "P");
  assert.equal(one.textContent, "C a");
  assert.equal(one.getAttribute("aria-labelledby"), "app-style-label");
  assert.equal(one.querySelector("button"), null);
  assert.equal(one.closest(".field").querySelector("button.linkbtn"), null);
  s.type("#app-size", "60");
  await s.submit();
  assert.deepEqual(s.writes().map((c) => c.path.split("/").pop()), ["size"], "the fixed choice is never sent");
});

test("Appearance: the default line shows only once the value differs from the default", async () => {
  const s = await mount("appearance", { stored: { size: 20 } });
  const back = (id) => s.$(`#app-${id}-def`).parentElement;
  assert.equal(back("title").hidden, true, "at its default: no line");
  assert.equal(back("size").hidden, false, "a stored value of its own: Default and Reset show");
  assert.equal(back("size").querySelector("button").disabled, false);
  s.type("#app-title", "Other");
  assert.equal(back("title").hidden, false, "an unsaved change shows it too");
  s.type("#app-title", "Hello");
  assert.equal(back("title").hidden, true);
});

test("Plugins: each plugin has a switch; only an exceptional state gets a line, and a stored reason is never shown", async () => {
  const s = await mount("plugins", { plugins: PLUGINS, pluginDecls: PDECLS });
  const rows = [...s.box.querySelectorAll("section.sec .pk")];
  assert.equal(rows.length, 3);
  assert.deepEqual(rows.map((r) => r.querySelector("input").checked), [true, false, false]);
  assert.match(rows[0].textContent, /news1\.0\.0.*News bar\./);
  assert.match(rows[1].textContent, /bar1\.0\.0/);
  assert.equal(rows[1].querySelector(".pk-meta").textContent, "by plumblog", "no title: the id is already the name, so not repeated");
  assert.match(rows[1].textContent, /Switched off automatically after errors/);
  assert.doesNotMatch(rows[1].textContent, /it failed/, "the free-text reason from storage is not shown");
  for (const i of [0, 2]) assert.doesNotMatch(rows[i].textContent, /\b(On|Off)\b/, "no per-row on/off line");
  assert.equal(rows[0].querySelector("input").hasAttribute("aria-describedby"), false, "no line, nothing to describe");
  assert.equal(rows[1].querySelector("input").getAttribute("aria-describedby"), "pks-bar");
  assert.equal(rows[0].querySelector("input").getAttribute("role"), "switch");
});

test("Plugins: a code field (format) is a monospace area; a group's help is a line above its fields", async () => {
  const snip = { name: "snip", version: "1.0.0", description: null, author: null, enabled: true, disabled_reason: null, updated_at: 5, available: true, missing: [] };
  const warn = "Code here runs for every visitor.";
  const decls = DECLS(
    "snip",
    [opt("head", "long_text", { default: "", max_len: 65536, format: "html", group: "code" }), opt("note", "long_text", { default: "", max_len: 300, group: "code" })],
    [{ key: "code", label: "Code", help: warn, label_key: "g.code", help_key: "g.code_help", icon: null }],
  );
  const s = await mount("plugins", { plugins: [snip], pluginDecls: { snip: decls }, pluginStored: { snip: { head: "<script>x()</script>" } } });
  const code = s.$("#plg-snip-head");
  assert.equal(code.tagName, "TEXTAREA");
  assert.deepEqual([code.className, code.getAttribute("spellcheck"), code.getAttribute("maxlength")], ["textarea code-in", "false", "65536"]);
  assert.equal(code.value, "<script>x()</script>", "shown as text in its field");
  assert.equal(s.box.querySelector("script"), null, "never as markup in the admin");
  // The colored copy: hidden from screen readers, the same text, tokens in spans.
  const out = code.parentElement.querySelector("pre.code-out");
  assert.equal(out.getAttribute("aria-hidden"), "true");
  await new Promise((r) => win.requestAnimationFrame(r));
  assert.equal(out.textContent.trimEnd(), "<script>x()</script>");
  assert.ok(out.querySelector(".tok-tag") && out.querySelector(".tok-function"), out.innerHTML);
  assert.match(s.$("#plg-snip-head-keys").textContent, /Esc/);
  assert.match(code.getAttribute("aria-describedby"), /plg-snip-head-keys/);
  // Tab inserts two spaces; after Esc it leaves the field (the browser's own move, not cancelled).
  const tab = () => {
    const e = new win.KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true });
    code.dispatchEvent(e);
    return e.defaultPrevented;
  };
  assert.equal(tab(), true, "Tab is taken by the field");
  code.dispatchEvent(new win.KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  assert.equal(tab(), false, "Esc, then Tab leaves");
  assert.equal(tab(), true, "and the next Tab indents again");
  assert.deepEqual([s.$("#plg-snip-note").className, s.$("#plg-snip-note").getAttribute("rows")], ["textarea", "3"], "plain long text unchanged");
  const help = s.$(".grp-help");
  assert.equal(help.textContent, warn);
  assert.equal(help.previousElementSibling.textContent, "Code", "right under the group heading");
  assert.ok(help.compareDocumentPosition(code) & win.Node.DOCUMENT_POSITION_FOLLOWING, "above the fields");
});

test("Plugins: a plugin whose required Worker binding is missing says to redeploy, in the row's state line", async () => {
  const counter = { name: "counter", title: "Counter", version: "1.0.0", description: null, author: null, enabled: true, disabled_reason: null, updated_at: 4, available: true, missing: ["STATS"] };
  const s = await mount("plugins", { plugins: [...PLUGINS, counter], pluginDecls: PDECLS });
  const rows = [...s.box.querySelectorAll("section.sec .pk")];
  assert.equal(rows.length, 4);
  assert.equal(rows[3].querySelector("input").checked, true, "still switched on");
  assert.equal(rows[3].querySelector("#pks-counter").textContent, "Not working yet: redeploy the site with the command blog deploy.");
  assert.equal(rows[3].querySelector("input").getAttribute("aria-describedby"), "pks-counter");
  assert.deepEqual(rows.map((r) => /Not working yet/.test(r.textContent)), [false, false, false, true]);
  assert.equal(rows[0].querySelector("input").getAttribute("role"), "switch");
});

test("Plugins: rows show the human title (id and author on the meta line); a plugin without one shows its id", async () => {
  const titled = PLUGINS.map((p, i) => (i === 0 ? { ...p, title: "News bar", author: "plumblog" } : p));
  const s = await mount("plugins", { plugins: titled, pluginDecls: PDECLS });
  const rows = [...s.box.querySelectorAll("section.sec .pk")];
  assert.equal(rows[0].querySelector(".pk-name").textContent, "News bar1.0.0");
  assert.equal(rows[0].querySelector(".pk-meta").textContent, "newsby plumblog");
  assert.equal(rows[2].querySelector(".pk-name").textContent, "quiet1.0.0");
  const th = await mount("appearance", { themes: [{ ...ACTIVE, title: "Spring", author: "plumblog" }] });
  const row = th.$("section[aria-label=Themes] .pk");
  assert.equal(row.querySelector(".pk-name").textContent, "Spring0.2.0");
  assert.equal(row.querySelector(".pk-meta").textContent, "springby plumblog");
});

test("Plugins and Appearance: every element id in the document is unique, even for plugins foo and state-foo", async () => {
  const mk = (name) => ({ name, version: "1", description: null, author: null, enabled: false, disabled_reason: "x", updated_at: 1, available: true, missing: [] });
  const dg = (n) => DECLS(n, [opt("heading", "short_text", { default: "a", max_len: 9, group: "g" })], [{ key: "g", label: "G", label_key: "g.g", icon: null }]);
  const s = await mount("plugins", { plugins: [mk("foo"), mk("state-foo")], pluginDecls: { foo: dg("foo"), "state-foo": dg("state-foo") } });
  const ids = (box) => [...box.querySelectorAll("[id]")].map((e) => e.id);
  assert.ok(ids(s.box).includes("pks-foo") && ids(s.box).includes("pkn-state-foo") && ids(s.box).includes("plg-foo-g-g"));
  assert.equal(new Set(ids(s.box)).size, ids(s.box).length, ids(s.box).join(" "));
  const a = await mount("appearance", { themes: [ACTIVE, { ...ACTIVE, name: "app", active: false }] });
  assert.equal(new Set(ids(a.box)).size, ids(a.box).length, ids(a.box).join(" "));
});

test("Plugins: with a Vietnamese UI and an English stored reason, no English reason text shows", async () => {
  // The real Vietnamese text, so the check covers vi.toml itself.
  const vi = localeTable("vi");
  m.initI18n({ nonce: "", site: "S", lang: "vi", langs: ["vi"] }, { messages: vi, fallback: en }, allLoaded);
  const box = document.createElement("div");
  document.body.append(box);
  const api = { call: async (_m, path) => (path.startsWith("/api/v1/plugins?") ? { ok: true, value: { plugins: PLUGINS } } : { ok: false, error: { code: "store.not_found", status: 404 } }) };
  m.mountSettings(box, api, { role: "owner", offline: () => false, section: "plugins" });
  await settle();
  assert.ok(box.textContent.includes(vi["admin.options.plugin_auto_off"]));
  assert.doesNotMatch(box.textContent, /it failed/);
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en }, allLoaded);
});

test("Plugins: a principal without plugin.manage reads the list, every switch is off, one plain line, no options forms", async () => {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en }, allLoaded);
  const box = document.createElement("div");
  document.body.append(box);
  const calls = [];
  const api = { call: async (method, path) => (calls.push(`${method} ${path}`), path.startsWith("/api/v1/plugins?") ? { ok: true, value: { plugins: PLUGINS } } : { ok: false, error: { code: "auth.forbidden", status: 403 } }) };
  m.mountSettings(box, api, { role: "writer", offline: () => false, section: "plugins" });
  await settle();
  assert.equal(box.querySelectorAll("section.sec .pk").length, 3, "the list is readable");
  assert.deepEqual([...box.querySelectorAll("input.sw")].map((i) => i.disabled), [true, true, true]);
  assert.ok([...box.querySelectorAll("p.hint")].some((p) => p.textContent === "Only the owner can change plugins"));
  assert.equal(box.querySelector("form"), null);
  assert.equal(box.querySelector(".seg"), null);
  assert.deepEqual(calls.filter((c) => !c.startsWith("GET /api/v1/plugins?")), [], "nothing else is asked for");
});

test("Appearance: the themes list and the options block have different headings", async () => {
  const a = await mount("appearance");
  const heads = [...a.box.querySelectorAll("h2, h3")].map((x) => x.textContent);
  // Uploaded themes (packages/index.ts) sit under the list, before the active theme's options.
  assert.deepEqual(heads.slice(0, 4), ["Appearance", "Themes", "Uploaded themes", "Customize the active theme"]);
  // The theme's own groups sit one level below that block, in the caption style; no group is an h3.
  const groups = [...a.box.querySelectorAll(".grp[id^='app-g-']")];
  assert.ok(groups.length > 0);
  assert.ok(groups.every((g) => g.tagName === "H4" && g.classList.contains("cap")), groups.map((g) => g.outerHTML).join(" "));
});

test("Appearance: a theme group heading sits closer to its fields than to the block above, and is not weaker than a field label", async () => {
  // happy-dom has no layout, so the two gaps are read from the shipped CSS: the grid gap of the
  // container plus the heading's own margin (the h4 has no reset, so its margin must be explicit).
  const style = win.document.createElement("style");
  style.textContent = ["tokens.css", "components.css"].map((f) => readFileSync(new URL(`../../web/admin/css/${f}`, import.meta.url), "utf8")).join("\n");
  win.document.head.append(style);
  try {
    const a = await mount("appearance");
    const h4 = a.box.querySelector("h4.grp.cap");
    const px = (v) => Number.parseFloat(v) || 0;
    const cs = (el) => win.getComputedStyle(el);
    const above = px(cs(a.box.querySelector("form.opts").parentElement).gap) + px(cs(h4).marginTop);
    const below = px(cs(h4.closest("section")).gap) + px(cs(h4).marginBottom);
    assert.ok(below > 0 && below < above, `gap below ${below}px must be smaller than gap above ${above}px`);
    // Not weaker than the field labels under it: same size or larger, heavier, full text colour.
    const label = a.box.querySelector(".field > label, .field > .label");
    assert.ok(label);
    assert.ok(px(cs(h4).fontSize) >= px(cs(label).fontSize), "not smaller than a label");
    assert.ok(Number(cs(h4).fontWeight) > Number(cs(label).fontWeight), "heavier than a label");
    assert.equal(cs(h4).color, cs(a.box.querySelector(".sec h3.grp")).color, "same colour as the h3 above, not faint");
  } finally {
    style.remove();
  }
});

test("Plugins: switching sends PUT, clears the reason, and a refused switch goes back with a message", async () => {
  const s = await mount("plugins", { plugins: PLUGINS, pluginDecls: PDECLS, fail: { "PUT /api/v1/plugins/quiet": { code: "internal", status: 500 } } });
  const sw = (i) => s.box.querySelectorAll("section.sec .pk input.sw")[i];
  sw(1).checked = true;
  sw(1).dispatchEvent(new win.Event("change", { bubbles: true }));
  await settle();
  assert.deepEqual(s.writes().map((c) => [c.method, c.path, c.body]), [["PUT", "/api/v1/plugins/bar", { enabled: true }]]);
  const row = s.box.querySelectorAll("section.sec .pk")[1];
  assert.doesNotMatch(row.textContent, /failed/);
  assert.doesNotMatch(row.textContent, /Switched off|failed/);
  sw(2).checked = true;
  sw(2).dispatchEvent(new win.Event("change", { bubbles: true }));
  await settle();
  assert.equal(sw(2).checked, false, "reverted");
  assert.match(s.box.querySelectorAll("section.sec .err")[2].textContent, /quiet was not changed/);
  s.go(true);
  assert.equal(sw(0).disabled, true, "no switching offline");
});

test("Plugins: a switch whose R2 marker was not written says so in plain words", async () => {
  const s = await mount("plugins", { plugins: PLUGINS, pluginDecls: PDECLS, fail: { "PUT /api/v1/plugins/news": { code: "plugin.marker_failed", status: 503 } } });
  const sw = s.box.querySelectorAll("section.sec .pk input.sw")[0];
  sw.checked = false;
  sw.dispatchEvent(new win.Event("change", { bubbles: true }));
  await settle();
  assert.equal(sw.checked, true, "reverted");
  const err = s.box.querySelectorAll("section.sec .err")[0].textContent;
  assert.match(err, /news was not changed\. The plugin could not be switched everywhere\. Try again in a moment\./);
  assert.doesNotMatch(err, /plugin\.marker_failed/);
});

test("Plugins: after a failed switch the row shows what the server reports: a disable left off, cleanup pending", async () => {
  const plugins = structuredClone(PLUGINS);
  const s = await mount("plugins", { plugins, pluginDecls: PDECLS, fail: { "PUT /api/v1/plugins/news": { code: "plugin.cleanup_pending", status: 503 } } });
  const sw = s.box.querySelectorAll("section.sec .pk input.sw")[0];
  assert.equal(sw.checked, true);
  // What the server stored: off in settings, its marker still to remove.
  plugins.find((p) => p.name === "news").enabled = false;
  sw.checked = false;
  sw.dispatchEvent(new win.Event("change", { bubbles: true }));
  await settle();
  assert.equal(sw.checked, false, "off, as the server's row says");
  const put = s.calls.findIndex((c) => c.method === "PUT");
  assert.ok(s.calls.slice(put + 1).some((c) => c.method === "GET" && c.path === "/api/v1/plugins?lang=en"), "the row is read again");
  const err = s.box.querySelectorAll("section.sec .err")[0].textContent;
  assert.match(err, /^The plugin is off in settings, but it may keep working for a while/);
  assert.doesNotMatch(err, /was not changed/);
});

test("Plugins: one hint under the list names the folder and the deploy command; the empty state has it too", async () => {
  const s = await mount("plugins", { plugins: PLUGINS, pluginDecls: PDECLS });
  const hint = s.$("section.sec p.hint");
  assert.equal(hint.textContent, "Plugins come with the build: add a folder to plugins/ and run blog deploy.");
  assert.deepEqual([...hint.querySelectorAll("code")].map((c) => c.textContent), ["plugins/", "blog deploy"]);
  const e = await mount("plugins", { plugins: [] });
  // The uploaded plugins block follows it, with its own hint.
  assert.ok([...e.box.querySelectorAll("p.hint")].some((p) => /blog deploy/.test(p.textContent)));
});

test("Plugins: a plugin removed from the build says so; it can be switched off if stored on, never on", async () => {
  const gone = { name: "old", version: null, description: null, author: null, enabled: true, disabled_reason: null, updated_at: 5, available: false, missing: [] };
  const gone2 = { ...gone, name: "older", enabled: false };
  const s = await mount("plugins", { plugins: [PLUGINS[0], gone, gone2], pluginDecls: PDECLS });
  const rows = [...s.box.querySelectorAll("section.sec .pk")];
  assert.match(rows[1].textContent, /old.*Removed from this build/);
  assert.equal(rows[1].querySelector("input").getAttribute("aria-describedby"), "pks-old");
  const sw = (i) => rows[i].querySelector("input.sw");
  assert.equal(sw(1).disabled, false, "still on: can be turned off");
  assert.equal(sw(2).disabled, true, "off: cannot come back");
  assert.equal(s.$(".seg.wrap"), null, "removed plugins are not in the options picker");
  sw(1).checked = false;
  sw(1).dispatchEvent(new win.Event("change", { bubbles: true }));
  await settle();
  assert.deepEqual(s.writes().map((c) => [c.method, c.path, c.body]), [["PUT", "/api/v1/plugins/old", { enabled: false }]]);
  assert.equal(sw(1).disabled, true, "now off, so locked");
});

test("Plugins: a refused switch (403) says why in plain words; a writer sees a no-permission message, not a broken screen", async () => {
  const s = await mount("plugins", { plugins: PLUGINS, pluginDecls: PDECLS, fail: { "PUT /api/v1/plugins/quiet": { code: "auth.forbidden", status: 403 } } });
  const sw = s.box.querySelectorAll("section.sec .pk input.sw")[2];
  sw.checked = true;
  sw.dispatchEvent(new win.Event("change", { bubbles: true }));
  await settle();
  assert.match(s.box.querySelectorAll("section.sec .err")[2].textContent, /Only the owner can change settings/);
  const w = await mount("plugins", { fail: { "GET /api/v1/plugins": { code: "auth.forbidden", status: 403 } } });
  assert.match(w.box.textContent, /Only the owner can open Settings/);
  assert.equal(w.$("input.sw"), null);
});

test("Plugins: offline disables every switch while the list stays readable", async () => {
  const s = await mount("plugins", { plugins: PLUGINS, pluginDecls: PDECLS, offline: true });
  assert.deepEqual([...s.box.querySelectorAll("section.sec .pk input.sw")].map((i) => i.disabled), [true, true, true]);
  s.go(false);
  assert.deepEqual([...s.box.querySelectorAll("section.sec .pk input.sw")].map((i) => i.disabled), [false, false, false]);
});

test("Plugins: one tab per plugin, each with its own form and paths", async () => {
  const s = await mount("plugins", { plugins: PLUGINS, pluginDecls: PDECLS, pluginStored: { news: { heading: "Hello" } } });
  const tabs = [...s.$(".seg.wrap").querySelectorAll("button")];
  assert.deepEqual(tabs.map((b) => b.textContent), ["news", "bar", "quiet"]);
  assert.equal(s.$("#plg-news-heading").value, "Hello");
  assert.equal(s.$("[role=group][aria-label='Options of news']") !== null, true);
  s.type("#plg-news-heading", "Changed");
  s.click(tabs[1]);
  await settle();
  assert.equal(s.$("#plg-bar-thin").type, "checkbox");
  assert.equal(s.$("#plg-news-heading"), null);
  s.click(tabs[0]);
  assert.equal(s.$("#plg-news-heading").value, "Changed", "edits survive a tab change");
  await s.submit();
  assert.deepEqual(s.writes().map((c) => [c.path, c.body]), [["/api/v1/plugins/news/options/heading", { value: "Changed" }]]);
  s.click(tabs[2]);
  await settle();
  assert.match(s.box.textContent, /This plugin has no options/);
});

test("Plugins: reset all of a plugin deletes under the plugin's path; a missing plugin says so", async () => {
  const s = await mount("plugins", { plugins: PLUGINS, pluginDecls: { news: PDECLS.news }, pluginStored: { news: { heading: "Hello" } } });
  s.click([...s.box.querySelectorAll("form button")].find((b) => b.textContent === "Reset all to defaults"));
  s.click(s.$("[role=group][aria-label='Reset all to defaults']").querySelector("button.danger"));
  await settle();
  assert.deepEqual(s.writes().map((c) => [c.method, c.path]), [["DELETE", "/api/v1/plugins/news/options"]]);
  s.click([...s.$(".seg.wrap").querySelectorAll("button")][1]);
  await settle();
  assert.match(s.box.textContent, /not installed on the site/);
});

test("Plugins: no plugins is an empty state, a failed list can be retried", async () => {
  const s = await mount("plugins", { plugins: [] });
  assert.match(s.box.textContent, /No plugins installed/);
  assert.equal(s.$(".seg"), null);
  // The uploaded plugins still mount under the empty state: uploading is how the first one gets here.
  assert.deepEqual([...s.box.querySelectorAll("h3")].map((x) => x.textContent), ["Uploaded plugins"]);
  const f = await mount("plugins", { fail: { "GET /api/v1/plugins": { code: "internal", status: 500 } } });
  assert.ok(f.$("[role=alert]"));
});

test("Appearance: the active theme is asked for by the alias, beside the list, all three out at once", async () => {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en }, allLoaded);
  const calls = [];
  const api = {
    call: async (method, path) => {
      calls.push(path);
      if (path === "/api/v1/themes?lang=en") return { ok: true, value: { themes: [ACTIVE] } };
      if (path.includes("declarations")) return { ok: true, value: THEME };
      return { ok: true, value: { options: {} } };
    },
  };
  m.startThemes(api);
  // Before any answer has been read: all three are out, none waits for another.
  assert.deepEqual(calls, [
    "/api/v1/themes/_active/declarations?lang=en",
    "/api/v1/themes/_active/options",
    "/api/v1/themes?lang=en",
  ]);
  const box = document.createElement("div");
  document.body.append(box);
  m.mountSettings(box, api, { role: "owner", offline: () => false, section: "appearance" });
  await settle();
  assert.ok(box.querySelector("form"), "the form is drawn from the early answers");
  // The Main menu section (options/menu.ts) reads the settings and the published pages it can add
  // (#449): its own reads, not a repeat of the theme's.
  // The uploaded-themes panel reads its own list too.
  const menuReads = ["/api/v1/settings", "/api/v1/posts?kind=page&status=published&limit=100", "/api/v1/packages"];
  assert.equal(calls.filter((p) => !menuReads.includes(p)).length, 3, "nothing was fetched again");
  assert.ok(box.querySelector("section[aria-label=Themes]"), "the list is drawn from its early answer");
});

test("Appearance (split build): extra.ts is fetched only for a theme that declares an image or a list", async () => {
  const loads = () => globalThis.__extraLoads ?? 0;
  const plain = DECLS("plain", [opt("title", "short_text", { default: "Hello" }), opt("dense", "toggle", { default: false })]);
  const a = await mount("appearance", { mod: ms, decls: plain });
  assert.ok(a.$("#app-title") && a.$("#app-dense"), "the common controls render");
  assert.equal(loads(), 0, "no image or list: extra is not fetched");

  const rich = DECLS("rich", [opt("logo", "image", { default: "" }), opt("links", "list", { default: ["x"], max_len: 10, max_items: 3 })]);
  const b = await mount("appearance", { mod: ms, decls: rich, stored: { logo: 7, links: ["a"] } });
  assert.equal(loads(), 1, "a theme with image and list fetches extra once");
  assert.equal(b.$("#app-logo").value, "7", "the image control is drawn with its stored value");
  assert.equal(b.box.querySelectorAll("#app-links input").length, 1);
  b.click(b.$("#app-links").querySelector(".btn"));
  b.type("#app-logo", "9");
  b.box.querySelectorAll("#app-links input")[1].value = "b";
  b.box.querySelectorAll("#app-links input")[1].dispatchEvent(new win.Event("input", { bubbles: true }));
  await b.submit();
  const sent = Object.fromEntries(b.writes().map((c) => [c.path.split("/").pop(), c.body.value]));
  assert.deepEqual(sent, { logo: 9, links: ["a", "b"] }, "both lazy controls save typed values");

  const c = await mount("appearance", { mod: ms, decls: plain });
  assert.ok(c.$("#app-title"));
  assert.equal(loads(), 1, "a later theme without them still does not fetch it again");
});

/** A fresh split build (nothing imported yet), so a chunk can be made to vanish like after a deploy. */
async function freshSplit() {
  const d = mkdtempSync(join(tmpdir(), "options-gone-"));
  await build({
    stdin: {
      contents: `export { mountSettings } from ${JSON.stringify(src("settings.ts"))};
        export { initI18n } from ${JSON.stringify(src("i18n.ts"))};`,
      resolveDir: new URL("tools/", root).pathname,
      loader: "ts",
    },
    bundle: true,
    splitting: true,
    outdir: d,
    chunkNames: "[name]-[hash]",
    format: "esm",
    logLevel: "silent",
    nodePaths: [new URL("tools/node_modules", root).pathname],
  });
  const fs = readdirSync(d);
  const find = (re, what) => {
    const f = fs.find((x) => re.test(readFileSync(join(d, x), "utf8")) && x !== "stdin.js");
    assert.ok(f, what);
    return f;
  };
  const hide = (f) => renameSync(join(d, f), join(d, `${f}.hidden`));
  const show = (f) => renameSync(join(d, `${f}.hidden`), join(d, f));
  return {
    mod: await import(join(d, "stdin.js")),
    extra: find(/var MORE\b|const MORE\b/, "extra chunk"),
    core: find(/async function loadOptions/, "options chunk"),
    form: find(/async function optionsForm/, "form chunk"),
    text: (f) => readFileSync(join(d, f), "utf8"),
    hide,
    show,
  };
}

// The Appearance chunk must stay under one TCP window (scripts/admin-build only warns): the form
// code is its own chunk, asked for once the theme list can be drawn.
test("the split keeps the form code out of the Appearance (options) chunk", async () => {
  const sp = await freshSplit();
  assert.notEqual(sp.core, sp.form);
  assert.doesNotMatch(sp.text(sp.core), /function optionsForm\b/, "options/index.ts must import form.ts lazily");
  // Nor as a static dependency of it (esbuild keeps a shared module in its own chunk, imported up front).
  assert.ok(!sp.text(sp.core).includes(`from "./${sp.form}"`), "the options chunk must not import the form chunk statically");
  assert.ok(sp.text(sp.core).includes(`import("./${sp.form}")`), "the options chunk asks for the form chunk lazily");
});

test("Appearance (split build): the form chunk gone says so, logs, and Try again draws the form; online it reloads", async () => {
  const sp = await freshSplit();
  sp.hide(sp.form);
  await quiet(async (log) => {
    const a = await mount("appearance", { mod: sp.mod, offline: true });
    assert.match(a.$("[role=alert]").textContent, /Can't reach the blog/);
    assert.equal(a.$(".skel"), null, "no skeleton left behind");
    assert.ok(log.some((l) => /settings form failed to load/.test(l)), "logged for the next agent");
    sp.show(sp.form);
    a.click([...a.box.querySelectorAll("button")].find((b) => b.textContent === "Try again"));
    await settle();
    assert.ok(a.$("form #app-title"), "retry draws the form");
  });
  const sp2 = await freshSplit();
  sp2.hide(sp2.form);
  let reloads = 0;
  Object.defineProperty(globalThis, "location", { value: { reload: () => reloads++ }, configurable: true, writable: true });
  await quiet(async () => {
    const b = await mount("appearance", { mod: sp2.mod });
    b.click([...b.box.querySelectorAll("button")].find((x) => x.textContent === "Try again"));
  });
  assert.equal(reloads, 1);
});

test("Plugins (split build): the form chunk gone says so, logs, and Try again draws the form", async () => {
  const sp = await freshSplit();
  sp.hide(sp.form);
  await quiet(async (log) => {
    const s = await mount("plugins", { mod: sp.mod, plugins: PLUGINS, pluginDecls: PDECLS, offline: true });
    const panel = [...s.box.querySelectorAll("div[role=group]")].at(-1);
    assert.match(panel.textContent, /Can't reach the blog/);
    assert.ok(log.some((l) => /plugin options failed to load/.test(l)));
    sp.show(sp.form);
    s.click([...panel.querySelectorAll("button")].find((b) => b.textContent === "Try again"));
    await settle();
    assert.ok(panel.querySelector("form"), "retry draws the form");
  });
});

const quiet = async (fn) => {
  const orig = console.error;
  const seen = [];
  console.error = (...a) => seen.push(a.join(" "));
  try {
    await fn(seen);
  } finally {
    console.error = orig;
  }
};

test("Appearance (split build): a lazy chunk that is gone says so, logs, and Try again loads it", async () => {
  const sp = await freshSplit();
  sp.hide(sp.extra);
  const rich = DECLS("rich", [opt("logo", "image", { default: "" })]);
  await quiet(async (log) => {
    const a = await mount("appearance", { mod: sp.mod, decls: rich, offline: true });
    assert.match(a.$("[role=alert]").textContent, /Can't reach the blog/);
    assert.equal(a.$(".skel"), null, "no skeleton left behind");
    assert.ok(log.some((l) => /settings form failed to load/.test(l)), "logged for the next agent");
    sp.show(sp.extra);
    a.click([...a.box.querySelectorAll("button")].find((b) => b.textContent === "Try again"));
    await settle();
    assert.ok(a.$("form #app-logo"), "retry draws the form");
  });
  // Online, the chunk is gone for good: Try again reloads the page.
  const sp2 = await freshSplit();
  sp2.hide(sp2.extra);
  let reloads = 0;
  Object.defineProperty(globalThis, "location", { value: { reload: () => reloads++ }, configurable: true, writable: true });
  await quiet(async () => {
    const b = await mount("appearance", { mod: sp2.mod, decls: rich });
    b.click([...b.box.querySelectorAll("button")].find((x) => x.textContent === "Try again"));
  });
  assert.equal(reloads, 1);
});

test("Plugins (split build): the options chunk gone says so and retries; a refused switch still shows its text", async () => {
  const sp = await freshSplit();
  sp.hide(sp.core);
  await quiet(async (log) => {
    const s = await mount("plugins", { mod: sp.mod, plugins: PLUGINS, pluginDecls: PDECLS, offline: true, fail: { "PUT /api/v1/plugins/quiet": { code: "internal", status: 500 } } });
    const panel = [...s.box.querySelectorAll("div[role=group]")].at(-1);
    assert.match(panel.textContent, /Can't reach the blog/);
    assert.ok(log.some((l) => /plugin options failed to load/.test(l)));
    // A refused switch while the form code is gone: the line is the plain one, the switch is usable again.
    s.go(false);
    const sw = s.box.querySelectorAll("section.sec .pk input.sw")[2];
    sw.checked = true;
    sw.dispatchEvent(new win.Event("change", { bubbles: true }));
    await settle();
    assert.equal(sw.checked, false, "reverted");
    assert.equal(sw.disabled, false, "usable again");
    assert.match(s.box.querySelectorAll("section.sec .err")[2].textContent, /quiet was not changed/);
    sp.show(sp.core);
    s.go(true);
    s.click([...panel.querySelectorAll("button")].find((b) => b.textContent === "Try again"));
    await settle();
    assert.ok(panel.querySelector("form"), "retry draws the form");
  });
});

test("Plugins: the heading drawn early stays through the load", async () => {
  const box = document.createElement("div");
  document.body.append(box);
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en }, allLoaded);
  const api = { call: async (_m, path) => (path === "/api/v1/plugins?lang=en" ? { ok: true, value: { plugins: PLUGINS } } : { ok: false, error: { code: "store.not_found", status: 404 } }) };
  m.mountSettings(box, api, { role: "owner", offline: () => false, section: "plugins" });
  const head = box.querySelector("header.sec");
  assert.ok(head, "settings draws the heading at once");
  await settle();
  assert.equal(box.querySelector("header.sec"), head, "the very same node");
  assert.ok(box.querySelector("section.sec"));
});

test("Appearance: a bound theme that did not load, with no name known, is said without one", async () => {
  const gone = { code: "theme.unavailable", status: 409 };
  const b = await mount("appearance", { fail: { "GET /api/v1/themes/_active/declarations": gone, "GET /api/v1/themes": { code: "network", status: 0 } } });
  // The list's own error sits in the Installed tab; the theme's is in Options.
  const text = b.$("#th-p-options [role=alert]").textContent;
  assert.match(text, /The theme did not load/);
  assert.doesNotMatch(text, /The theme\s{2}/, "no empty name left in the sentence");
});

test("Appearance: options OK, list 500 or offline: the form shows and the list slot has a Retry that refetches only the list", async () => {
  for (const error of [{ code: "internal", status: 500 }, { code: "network", status: 0 }]) {
    const a = await mount("appearance", { fail: { "GET /api/v1/themes": error } });
    assert.ok(a.$("form"), `form shows when the list is ${error.code}`);
    const alert = a.$("[role=alert]");
    assert.ok(alert, "an inline error stands where the list was");
    assert.equal(a.$("section[aria-label=Themes]"), null);
    const before = a.calls.length;
    // The list works again; Retry asks for the list alone.
    const retry = alert.querySelector("button");
    assert.ok(retry);
    a.calls.length = 0;
    a.setFail("GET /api/v1/themes", null);
    a.click(retry);
    await settle();
    assert.deepEqual(a.calls.map((c) => c.path), ["/api/v1/themes?lang=en"], "only the list is fetched again");
    assert.ok(a.$("section[aria-label=Themes] .pk"), "the list is back");
    assert.ok(a.$("form"), "the form stayed");
    assert.ok(before > 0);
  }
});

/** A real URL for the tab tests (an earlier test swaps `location` for a reload counter). */
const at = (path) => {
  Object.defineProperty(globalThis, "location", { value: win.location, configurable: true, writable: true });
  win.history.replaceState(null, "", path);
};
const press = (el, k) => el.dispatchEvent(new win.KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
const tabState = (box) => [...box.querySelectorAll("[role=tab]")].map((b) => `${b.textContent}:${b.getAttribute("aria-selected")}:${b.tabIndex}`);
const panelShown = (box) => [...box.querySelectorAll("[role=tabpanel]")].map((p) => !p.hidden);

test("Plugins: Installed and Options are a tablist; arrows, Home and End move and open; the URL keeps the tab", async () => {
  at("/admin/settings/plugins");
  const s = await mount("plugins", { plugins: PLUGINS, pluginDecls: PDECLS });
  const list = s.$("[role=tablist]");
  assert.equal(list.getAttribute("aria-label"), "Plugins");
  assert.equal(list.parentElement.matches("header.sec"), true, "the tabs sit under the section heading");
  assert.deepEqual(tabState(s.box), ["Installed:true:0", "Options:false:-1"]);
  assert.deepEqual(panelShown(s.box), [true, false]);
  const [installed, options] = s.box.querySelectorAll("[role=tabpanel]");
  for (const t of s.box.querySelectorAll("[role=tab]")) {
    const panel = s.box.querySelector(`#${t.getAttribute("aria-controls")}`);
    assert.equal(panel.getAttribute("aria-labelledby"), t.id, "each panel is named by its tab");
    assert.equal(panel.getAttribute("tabindex"), "0", "each panel takes focus");
  }
  assert.ok(installed.querySelector(".pk-list input.sw"), "switches are under Installed");
  // Named by the plugin alone: the name line also carries the version ("news1.0.0" before).
  assert.deepEqual([...installed.querySelectorAll("input.sw")].map((sw) => [sw.getAttribute("aria-label"), sw.getAttribute("aria-labelledby")]), PLUGINS.map((p) => [p.name, null]));
  assert.equal(installed.querySelector("form"), null);
  assert.ok(options.querySelector(".seg.wrap") && options.querySelector("form"), "the picker and the form are under Options");
  const [first, second] = s.box.querySelectorAll("[role=tab]");
  first.focus();
  press(first, "ArrowRight");
  assert.deepEqual(tabState(s.box), ["Installed:false:-1", "Options:true:0"]);
  assert.deepEqual(panelShown(s.box), [false, true]);
  assert.equal(document.activeElement, second);
  assert.equal(win.location.search, "?tab=options");
  press(second, "ArrowRight");
  assert.equal(document.activeElement, first, "wraps around");
  assert.equal(win.location.search, "", "the first tab is the bare URL");
  press(first, "End");
  assert.equal(document.activeElement, second);
  press(second, "Home");
  assert.equal(document.activeElement, first);
  press(first, "ArrowLeft");
  assert.equal(document.activeElement, second);
  // A refresh (or Back, which redraws the screen) opens the tab the URL names.
  const again = await mount("plugins", { plugins: PLUGINS, pluginDecls: PDECLS });
  assert.deepEqual(tabState(again.box), ["Installed:false:-1", "Options:true:0"]);
  s.click(first);
  assert.equal(win.location.search, "");
  at("/admin/settings/plugins?tab=nonsense");
  const odd = await mount("plugins", { plugins: PLUGINS, pluginDecls: PDECLS });
  assert.deepEqual(tabState(odd.box), ["Installed:true:0", "Options:false:-1"], "an unknown tab opens the first");
  at("/admin/settings/plugins");
});

test("Plugins: other query flags survive a tab switch", async () => {
  at("/admin/settings/plugins?mock=error");
  const s = await mount("plugins", { plugins: PLUGINS, pluginDecls: PDECLS });
  s.click(s.box.querySelectorAll("[role=tab]")[1]);
  assert.equal(win.location.search, "?mock=error&tab=options");
  at("/admin/settings/plugins");
});

test("Plugins: Options with no plugin to set is a plain empty state; without plugin.manage there are no tabs", async () => {
  at("/admin/settings/plugins?tab=options");
  const gone = { name: "old", version: null, description: null, author: null, enabled: true, disabled_reason: null, updated_at: 5, available: false, missing: [] };
  const s = await mount("plugins", { plugins: [gone] });
  const panel = s.$("#pk-p-options");
  assert.equal(panel.hidden, false);
  assert.match(panel.textContent, /Nothing to set.*None of the installed plugins has options to change/);
  assert.equal(panel.querySelector("form, .seg"), null);
  const w = await mount("plugins", { plugins: PLUGINS, pluginDecls: PDECLS, role: "writer" });
  assert.equal(w.$("[role=tablist]"), null);
  assert.ok(w.$(".pk-list"));
  assert.match(w.box.textContent, /Only the owner can change plugins/);
  at("/admin/settings/plugins");
});

test("Appearance: Installed lists the themes, Options holds the form or a plain empty state", async () => {
  at("/admin/settings/appearance");
  const a = await mount("appearance");
  assert.deepEqual(tabState(a.box), ["Installed:true:0", "Options:false:-1"]);
  assert.equal(a.$("[role=tablist]").getAttribute("aria-label"), "Appearance");
  assert.ok(a.$("#th-p-installed section[aria-label=Themes] .pk"));
  assert.ok(a.$("#th-p-options form"));
  assert.equal(a.$("#th-p-installed form"), null);
  at("/admin/settings/appearance?tab=options");
  const none = await mount("appearance", { decls: DECLS("spring", []) });
  assert.equal(none.$("#th-p-options").hidden, false);
  assert.match(none.$("#th-p-options").textContent, /This theme has no options/);
  at("/admin/settings/appearance");
});

test("Plugins: a tab switch replaces the history entry, so Back never redraws over an unsaved edit", async () => {
  at("/admin/settings/plugins");
  const s = await mount("plugins", { plugins: PLUGINS, pluginDecls: PDECLS });
  const before = win.history.length;
  const [installed, options] = s.box.querySelectorAll("[role=tab]");
  s.click(options);
  s.type("#plg-news-heading", "Unsaved");
  s.click(installed);
  s.click(options);
  assert.equal(win.history.length, before, "no history entry per switch: Back leaves the screen as a whole");
  assert.equal(win.location.search, "?tab=options", "a refresh still opens the tab");
  assert.equal(s.$("#plg-news-heading").value, "Unsaved");
  at("/admin/settings/plugins");
});

test("Plugins: the options picker shows each plugin's name, and its id only when it has none", async () => {
  at("/admin/settings/plugins?tab=options");
  const named = PLUGINS.map((p, i) => (i < 2 ? { ...p, title: p.name === "news" ? "News bar" : "Thin bar" } : p));
  const s = await mount("plugins", { plugins: named, pluginDecls: PDECLS });
  assert.deepEqual([...s.$(".seg.wrap").querySelectorAll("button")].map((b) => b.textContent), ["News bar", "Thin bar", "quiet"]);
  assert.ok(s.$("[role=group][aria-label='Options of News bar'] #plg-news-heading"), "the form is named by the plugin's name too");
  at("/admin/settings/plugins");
});

test("help: a declared option's help sits behind a \"?\" instead of showing all the time", async () => {
  const s = await mount("appearance");
  const b = s.$("#app-style-help-btn");
  assert.ok(b, "the style option has a help button");
  assert.equal(s.$("#app-style-help").hidden, true);
  assert.equal(s.$("#app-style-hint"), null, "no always-visible copy of the help");
  b.click();
  assert.equal(s.$("#app-style-help").hidden, false);
});

// The hidden Options tab fills after the theme list's paint (#229): a tap before that must not meet an empty panel.
test("Appearance: Options tapped before the first paint shows loading rows, then the form", async () => {
  const real = globalThis.PerformanceObserver;
  // Every observer hears the paint, as in a browser: the uploaded-themes block waits for it too.
  const observers = [];
  const painted = () => observers.forEach((run) => run());
  globalThis.PerformanceObserver = class {
    static supportedEntryTypes = ["largest-contentful-paint"];
    constructor(run) {
      observers.push(run);
    }
    observe() {}
    disconnect() {}
  };
  try {
    win.history.replaceState(null, "", "/admin/settings/appearance");
    const s = await mount("appearance");
    s.click(s.box.querySelectorAll("[role=tab]")[1]);
    const panel = s.$("#th-p-options");
    assert.equal(panel.hidden, false);
    assert.ok(panel.querySelector("[aria-busy=true]"), "loading rows, not an empty panel");
    assert.equal(panel.querySelector("form"), null);
    painted();
    await new Promise((r) => setTimeout(r, 250)); // afterPaint's pause
    await settle();
    assert.ok(panel.querySelector("form"), "the form is there");
    assert.equal(panel.querySelector(":scope > [aria-busy=true]"), null, "and the placeholder is gone");
  } finally {
    globalThis.PerformanceObserver = real;
  }
});

// Plugins' Options tab is hidden on load: its chunks and reads wait for the list's paint (#229).
test("Plugins: the hidden Options tab reads nothing before the first paint; a pick made before then wins", async () => {
  const real = globalThis.PerformanceObserver;
  const observers = [];
  globalThis.PerformanceObserver = class {
    static supportedEntryTypes = ["largest-contentful-paint"];
    constructor(run) {
      observers.push(run);
    }
    observe() {}
    disconnect() {}
  };
  try {
    const s = await mount("plugins", { plugins: PLUGINS, pluginDecls: PDECLS });
    const reads = () => s.calls.filter((c) => c.path.startsWith("/api/v1/plugins/")).length;
    assert.equal(reads(), 0, "no plugin options read before the paint");
    s.click([...s.$(".seg.wrap").querySelectorAll("button")][1]);
    await settle();
    observers.forEach((run) => run());
    await new Promise((r) => setTimeout(r, 250)); // afterPaint's pause
    await settle();
    assert.ok(s.$("[role=group][aria-label='Options of bar']"), "the pick stays");
    assert.equal(s.$("[role=group][aria-label='Options of news']"), null);
    assert.equal(s.$("#plg-bar-thin").type, "checkbox");
  } finally {
    globalThis.PerformanceObserver = real;
  }
});

test("Appearance: unsaved theme options hold a settings link and ask before leaving", async (t) => {
  // settings-leave.ts asks the forms with a page Event: happy-dom's, as in a browser (Node's own is not dispatched to its listeners).
  const own = globalThis.Event;
  globalThis.Event = win.Event;
  t.after(() => (globalThis.Event = own));
  Object.defineProperty(globalThis, "location", { value: win.location, configurable: true, writable: true });
  win.history.replaceState(null, "", "/admin/settings/appearance");
  document.body.replaceChildren(); // earlier tests' forms, some left unsaved, stop holding links once off the page
  const s = await mount("appearance");
  const held = () => {
    const e = new win.MouseEvent("click", { bubbles: true, cancelable: true, button: 0 });
    s.$('.subnav a[href="/admin/settings/users"]').dispatchEvent(e);
    return e.defaultPrevented;
  };
  s.type("#app-size", "35");
  assert.equal(held(), true, "an unsaved option holds the link");
  assert.equal(document.querySelector(".confirm strong").textContent, en["admin.settings.leave_title"]);
  assert.equal(s.$("#app-size").value, "35", "the edit is still there");
  assert.equal(win.location.pathname, "/admin/settings/appearance");
});

// The Save bar of General (settings-savebar.ts), on the option forms: only with edits, Reset all stays.
test("Appearance: the Save bar shows only while there are edits; Discard puts the saved values back", async () => {
  const s = await mount("appearance", { stored: { size: 20 } });
  const bar = () => s.$("form .save-bar");
  const resetAll = () => [...s.box.querySelectorAll("form button")].find((b) => b.textContent === "Reset all to defaults");
  assert.equal(bar().hidden, true, "clean: hidden");
  assert.ok(resetAll() && !resetAll().closest(".save-bar"), "Reset all is not in the bar");
  assert.equal(resetAll().disabled, false, "and works without an edit");
  const values = () => ({ size: s.$("#app-size").value, title: s.$("#app-title").value, dense: s.$("#app-dense").checked, style: s.$("#app-style [aria-pressed=true]")?.textContent });
  const before = values();
  s.type("#app-size", "35");
  assert.equal(bar().hidden, false, "dirty: shown");
  assert.notEqual(win.document.activeElement, s.save(), "appearing does not take focus");
  s.type("#app-size", "20");
  assert.equal(bar().hidden, true, "the edit undone: hidden again");
  // A number, a text, a toggle and a choice: Discard puts every kind back.
  s.type("#app-size", "41");
  s.type("#app-title", "Changed");
  s.flip("#app-dense");
  s.click(s.$("#app-style").querySelectorAll("button")[1]);
  assert.notDeepEqual(values(), before);
  s.type("#app-size", "x"); // a bad value: its error goes with Discard too
  await s.submit();
  assert.equal(s.$("#app-size-err").hidden, false);
  const discard = [...bar().querySelectorAll("button")].find((b) => b.textContent === "Discard");
  discard.focus();
  discard.click();
  await tick();
  assert.deepEqual(values(), before);
  assert.equal(s.$("#app-size-err").hidden, true);
  assert.equal(s.$("#app-size").getAttribute("aria-invalid"), null);
  assert.equal(bar().hidden, true, "clean again: hidden");
  assert.equal(win.document.activeElement, s.$("form h4.grp"), "focus moves to the form's first heading, not to <body>");
  assert.equal(s.writes().length, 0, "Discard sends nothing");
  // A clean form lets a link go; an edited one holds it.
  assert.equal(s.$("form").dispatchEvent(new win.Event("pb-leaving", { cancelable: true })), true);
  s.type("#app-size", "36");
  assert.equal(s.$("form").dispatchEvent(new win.Event("pb-leaving", { cancelable: true })), false);
});

test("Appearance: a save that fails keeps the bar with its message; offline shows by Reset all", async () => {
  const s = await mount("appearance", { fail: { "PUT /api/v1/themes/spring/options/size": { code: "network", status: 0 } } });
  s.type("#app-size", "35");
  s.save().focus();
  await s.submit();
  assert.equal(s.$("form .save-bar").hidden, false, "still unsaved: the bar stays");
  assert.match(s.$("form .save-bar [role=status]").textContent, /not saved/);
  s.go(true);
  const note = [...s.box.querySelectorAll("form [role=status]")].find((x) => !x.closest(".save-bar"));
  assert.match(note.textContent, /offline/i, "offline is said by Reset all, where it shows without edits too");
  assert.equal(s.save().disabled, true);
  s.go(false);
  assert.equal(note.textContent, "");
});

test("Appearance: a clean form's Reset all says its result by the button; the bar stays hidden", async () => {
  const s = await mount("appearance", { stored: { size: 20 } });
  s.click([...s.box.querySelectorAll("form button")].find((b) => b.textContent === "Reset all to defaults"));
  s.click(s.$("[role=group][aria-label='Reset all to defaults']").querySelector("button.danger"));
  await settle();
  const note = [...s.box.querySelectorAll("form [role=status]")].find((x) => !x.closest(".save-bar"));
  assert.match(note.textContent, /back to its default/);
  assert.equal(s.$("form .save-bar").hidden, true, "nothing unsaved after a reset");
});

test("Appearance: a reset of a clean form never shows the Save bar, not even while it is sent", async () => {
  const s = await mount("appearance", { stored: { size: 20 }, hold: true });
  const bar = s.$("form .save-bar");
  s.click([...s.box.querySelectorAll("form button")].find((b) => b.textContent === "Reset all to defaults"));
  s.click(s.$("[role=group][aria-label='Reset all to defaults']").querySelector("button.danger"));
  await tick();
  assert.deepEqual(s.writes().map((c) => c.method), ["DELETE"], "the DELETE is on its way");
  assert.equal(bar.hidden, true, "Reset all: no empty bar while the DELETE runs");
  s.release();
  await settle();
  assert.equal(bar.hidden, true);
  // A per-field reset (the field's own Reset) is a write too: still no bar.
  const t = await mount("appearance", { stored: { size: 20 }, hold: true });
  t.click(t.$("#app-size").closest(".field").querySelector(".btn-row button"));
  await tick();
  assert.deepEqual(t.writes().map((c) => [c.method, c.path.split("/").pop()]), [["PUT", "size"]]);
  assert.equal(t.$("form .save-bar").hidden, true, "a field's Reset: no bar while it is sent");
  t.release();
  await settle();
  assert.equal(t.$("form .save-bar").hidden, true);
});

test("Appearance: the connection dropping while the bar shows says so in the bar, beside Save", async () => {
  const s = await mount("appearance");
  s.type("#app-size", "35");
  const line = s.$("form .save-bar [role=status]");
  assert.equal(line.textContent, "");
  s.go(true);
  assert.match(line.textContent, /offline/i, "the reason is in the bar, not only by Reset all");
  assert.equal(s.save().disabled, true);
  s.go(false);
  assert.equal(line.textContent, "");
  assert.equal(s.save().disabled, false);
});

test("Appearance: an invalid color code is stopped before Save sends, with the message on its field", async () => {
  const s = await mount("appearance");
  s.type("#app-accent-light", "Edited");
  assert.equal(s.$("form .save-bar").hidden, false, "an edit, even a bad one, shows the bar");
  await s.submit();
  assert.equal(s.writes().length, 0, "nothing reaches the server");
  assert.equal(s.$("#app-accent-err").hidden, false);
  assert.equal(s.$("#app-accent-err").textContent, "Light: use a color code such as #8a2d6f.");
  // The Light code failed: its input carries the error and takes focus; Dark is left alone.
  assert.equal(s.$("#app-accent-light").getAttribute("aria-invalid"), "true");
  assert.equal(s.$("#app-accent-light").getAttribute("aria-describedby"), "app-accent-err");
  assert.equal(s.$("#app-accent-dark").getAttribute("aria-invalid"), null);
  assert.equal(s.$("#app-accent").getAttribute("aria-invalid"), null, "the group names no bad input");
  assert.match(s.$("#app-accent").getAttribute("aria-describedby"), /app-accent-err/);
  assert.equal(win.document.activeElement, s.$("#app-accent-light"), "focus lands on the bad code");
  assert.equal(s.$("form .save-bar").hidden, false, "still unsaved: the bar stays");
});

test("Appearance: a bad Dark code marks the Dark input and names the Dark row", async () => {
  const s = await mount("appearance");
  s.type("#app-accent-dark", "#12");
  await s.submit();
  assert.equal(s.writes().length, 0);
  assert.equal(s.$("#app-accent-err").textContent, "Dark: use a color code such as #8a2d6f.");
  assert.equal(s.$("#app-accent-dark").getAttribute("aria-invalid"), "true");
  assert.equal(s.$("#app-accent-light").getAttribute("aria-invalid"), null);
  assert.equal(win.document.activeElement, s.$("#app-accent-dark"));
  // Both bad: the plain message, both inputs marked, focus on Light.
  s.type("#app-accent-light", "nope");
  await s.submit();
  assert.equal(s.$("#app-accent-err").textContent, "Use a color code such as #8a2d6f.");
  for (const m of ["light", "dark"]) assert.equal(s.$(`#app-accent-${m}`).getAttribute("aria-invalid"), "true", m);
  assert.equal(win.document.activeElement, s.$("#app-accent-light"));
  // Fixed: nothing stays marked and the save goes out.
  s.type("#app-accent-light", "#112233");
  s.type("#app-accent-dark", "#445566");
  await s.submit();
  assert.equal(s.$("#app-accent-err").hidden, true);
  for (const m of ["light", "dark"]) {
    assert.equal(s.$(`#app-accent-${m}`).getAttribute("aria-invalid"), null, m);
    assert.equal(s.$(`#app-accent-${m}`).getAttribute("aria-describedby"), null, m);
  }
  assert.equal(s.writes().length, 1);
});
