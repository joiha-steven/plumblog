// Sections: the Tags screen's ordered block (Up/Down, count, cap, empty, refused writes, announcements),
// the Section switch on each row, and the post's ordered tag chips (primary label, move keys, Alt + arrows,
// a reorder counts as a change). happy-dom against a stateful fake Api, with the real English text.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/tags" });
for (const k of ["document", "Node", "HTMLElement", "addEventListener", "removeEventListener", "innerHeight", "ResizeObserver", "MutationObserver", "getComputedStyle"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
Object.defineProperty(globalThis, "location", { value: win.location, configurable: true, writable: true });
let online = true;
Object.defineProperty(globalThis, "navigator", { get: () => ({ onLine: online }), configurable: true });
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
const T = (k, vars = {}) => {
  assert.ok(en[k], `locale key ${k}`);
  return en[k].replace(/\{(\w+)\}/g, (_, n) => vars[n]);
};

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { mountTaxonomy } from ${JSON.stringify(src("taxonomy/index.ts"))};
      export { fieldSections, newFieldsUi } from ${JSON.stringify(src("editor/fields.ts"))};
      export { sameFields } from ${JSON.stringify(src("editor/meta.ts"))};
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
console.error = () => {};
console.warn = () => {};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const settle = async () => {
  for (let i = 0; i < 8; i++) await sleep(0);
};
const ok = (value) => ({ ok: true, value });
const err = (code, status) => ({ ok: false, error: { code, status } });
const names = ["Alpha", "Bravo", "Charlie", "Delta"];
const NAME = (id) => (id <= 4 ? names[id - 1] : `Tag ${id}`);

/** A server's tags behind a fake Api: sections in order, the 12 cap, a refusal switch for the writes. */
function server({ sections = [], count = 4, refuse } = {}) {
  const s = { sections: [...sections], calls: [], refuse };
  const tag = (id) => ({ id, slug: `t${id}`, name: NAME(id), section: s.sections.includes(id), section_order: s.sections.includes(id) ? s.sections.indexOf(id) + 1 : null, posts: 1 });
  s.call = async (method, path, body) => {
    s.calls.push({ method, path, body });
    if (method !== "GET" && s.refuse) return s.refuse;
    if (path === "/api/v1/tags/sections") {
      if (method === "PUT") {
        if (body.ids.length > 12) return err("section.limit_reached", 409);
        s.sections = [...body.ids];
      }
      return ok({ sections: s.sections.map(tag) });
    }
    const one = /^\/api\/v1\/tags\/(\d+)$/.exec(path);
    if (method === "PATCH" && one) {
      const id = Number(one[1]);
      if (body.section && !s.sections.includes(id)) {
        if (s.sections.length >= 12) return err("section.limit_reached", 409);
        s.sections.push(id);
      }
      if (body.section === false) s.sections = s.sections.filter((x) => x !== id);
      return ok(tag(id));
    }
    if (one) return ok(tag(Number(one[1])));
    if (path.startsWith("/api/v1/tags?")) return ok({ tags: Array.from({ length: count }, (_, i) => tag(i + 1)), next_cursor: null });
    throw new Error(`unexpected ${method} ${path}`);
  };
  return s;
}
function mount(api, owner = true) {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en });
  m.closePop(false);
  document.body.replaceChildren();
  document.getElementById("live")?.replaceChildren();
  const box = document.createElement("div");
  document.body.append(box);
  m.mountTaxonomy(box, "tags", api, owner);
  return box;
}
const live = () => document.getElementById("live")?.textContent;
const secNames = (box) => [...box.querySelectorAll(".secs-row .row-title")].map((x) => x.textContent);
const key = (box, i, d) => box.querySelectorAll(".secs-row")[i].querySelector(`button[data-d="${d}"]`);
const helpLine = (box) => box.querySelector(".secs > p.hint:not(#secs-note)").textContent;
const switches = (box) => [...box.querySelectorAll(".row-act input.sw")];

test("no sections yet: one line says what a section is, count 0 of 12, no list", async () => {
  const box = mount(server());
  await settle();
  assert.equal(box.querySelector("#secs-count").textContent, T("admin.taxa.sections_count", { n: "0", max: "12" }));
  assert.equal(box.querySelector("#secs-note").textContent, T("admin.taxa.sections_empty"));
  assert.equal(helpLine(box), T("admin.taxa.sections_help"), "the help line shows with no sections too");
  assert.notEqual(T("admin.taxa.sections_empty"), T("admin.taxa.sections_help"), "the two lines do not repeat each other");
  assert.equal(box.querySelector(".secs-list").hidden, true);
  assert.equal(switches(box).length, 4, "every tag has its switch");
  assert.ok(switches(box).every((b) => !b.checked && !b.disabled));
});

test("sections show in order; an end key that cannot move is disabled; the switches match", async () => {
  const box = mount(server({ sections: [3, 1, 2] }));
  await settle();
  assert.deepEqual(secNames(box), ["Charlie", "Alpha", "Bravo"]);
  assert.equal(helpLine(box), T("admin.taxa.sections_help"));
  assert.equal(box.querySelector("#secs-note").hidden, true, "under 12: only the help line");
  assert.equal(box.querySelector("#secs-count").textContent, T("admin.taxa.sections_count", { n: "3", max: "12" }));
  assert.equal(key(box, 0, -1).disabled, true);
  assert.equal(key(box, 2, 1).disabled, true);
  assert.equal(key(box, 0, 1).getAttribute("aria-label"), T("admin.taxa.section_down", { name: "Charlie" }));
  assert.deepEqual(switches(box).map((b) => b.checked), [true, true, true, false]);
  assert.equal(switches(box)[0].getAttribute("aria-label"), T("admin.taxa.section_toggle_for", { name: "#Alpha" }));
});

test("Down sends the whole new order, keeps focus on the moved item and announces its place", async () => {
  const api = server({ sections: [1, 2, 3] });
  const box = mount(api);
  await settle();
  key(box, 0, 1).click();
  await settle();
  const put = api.calls.find((c) => c.method === "PUT");
  assert.deepEqual(put.body, { ids: [2, 1, 3] });
  assert.deepEqual(secNames(box), ["Bravo", "Alpha", "Charlie"]);
  const on = document.activeElement;
  assert.equal(on.dataset.d, "1", "focus follows the item, on the same key");
  assert.equal(on.closest(".secs-row").querySelector(".row-title").textContent, "Alpha");
  await sleep(80);
  assert.equal(live(), T("admin.taxa.section_moved", { name: "Alpha", n: "2", m: "3" }));
});

test("a move at the end of the list moves focus to the key that still works", async () => {
  const box = mount(server({ sections: [1, 2] }));
  await settle();
  key(box, 0, 1).click();
  await settle();
  // Alpha is now last: its Down is disabled, so focus lands on its Up.
  assert.equal(document.activeElement.dataset.d, "-1");
});

test("a refused move keeps the order and says why: no permission, the limit, offline", async () => {
  const api = server({ sections: [1, 2] });
  const box = mount(api);
  await settle();
  api.refuse = err("auth.forbidden", 403);
  key(box, 0, 1).click();
  await settle();
  assert.deepEqual(secNames(box), ["Alpha", "Bravo"]);
  assert.equal(box.querySelector(".secs [role=alert]").textContent, T("admin.taxa.section_denied"));
  api.refuse = err("section.limit_reached", 409);
  key(box, 0, 1).click();
  await settle();
  assert.equal(box.querySelector(".secs [role=alert]").textContent, T("admin.taxa.section_limit", { max: "12" }));
  online = false;
  const before = api.calls.length;
  key(box, 0, 1).click();
  await settle();
  online = true;
  assert.equal(api.calls.length, before, "nothing sent offline");
  assert.equal(box.querySelector(".secs [role=alert]").textContent, T("admin.state.network_title"));
});

test("the Section switch turns a tag into the last section and announces the count", async () => {
  const api = server({ sections: [1, 2] });
  const box = mount(api);
  await settle();
  const sw = switches(box)[2];
  sw.checked = true;
  sw.dispatchEvent(new win.Event("change"));
  await settle();
  assert.deepEqual(api.calls.find((c) => c.method === "PATCH").body, { section: true });
  assert.deepEqual(secNames(box), ["Alpha", "Bravo", "Charlie"]);
  await sleep(80);
  assert.equal(live(), T("admin.taxa.section_on", { name: "#Charlie", count: T("admin.taxa.sections_count", { n: "3", max: "12" }) }));
  sw.checked = false;
  sw.dispatchEvent(new win.Event("change"));
  await settle();
  assert.deepEqual(secNames(box), ["Alpha", "Bravo"]);
});

test("at 12 sections the other switches are disabled with the reason; a stale 409 reverts the switch and says why", async () => {
  const twelve = Array.from({ length: 12 }, (_, i) => i + 1);
  const full = mount(server({ sections: twelve, count: 13 }));
  await settle();
  const off = switches(full).filter((b) => !b.checked);
  assert.equal(off.length, 1);
  assert.equal(off[0].disabled, true);
  const note = full.querySelector("#secs-note");
  assert.equal(note.textContent, T("admin.taxa.sections_full", { max: "12" }));
  assert.equal(off[0].getAttribute("aria-describedby"), "secs-note");
  assert.equal(note.hidden, false);
  assert.equal(helpLine(full), T("admin.taxa.sections_help"), "at 12 the help line stays beside the full message");

  // Another tab filled the last place after this screen read the list.
  const api = server({ sections: twelve.slice(0, 11), count: 13 });
  const box = mount(api);
  await settle();
  api.sections.push(12);
  const sw = switches(box)[12];
  sw.checked = true;
  sw.dispatchEvent(new win.Event("change"));
  await settle();
  assert.equal(sw.checked, false);
  assert.equal(box.querySelector(".secs [role=alert]").textContent, T("admin.taxa.section_limit", { max: "12" }));
  assert.equal(sw.disabled, true, "the list is read again: now full");
});

test("a failed list read shows the screen's message, not a half block", async () => {
  const api = server();
  const call = api.call;
  api.call = async (method, path, body) => (path === "/api/v1/tags/sections" ? err("internal", 500) : call(method, path, body));
  const box = mount(api);
  await settle();
  assert.equal(box.querySelector(".secs [role=alert]").textContent, T("admin.state.error_hint"));
});

test("every Up and Down key names its tag, and each is a real key (44 px is set in css, measured in a browser)", async () => {
  const box = mount(server({ sections: [2, 4] }));
  await settle();
  const names = [...box.querySelectorAll(".secs-row button")].map((b) => b.getAttribute("aria-label"));
  assert.deepEqual(names, ["Bravo", "Delta"].flatMap((n) => [T("admin.taxa.section_up", { name: n }), T("admin.taxa.section_down", { name: n })]));
  assert.ok([...box.querySelectorAll(".secs-row button")].every((b) => b.tagName === "BUTTON" && b.type === "button"));
});

test("a writer reads the list: no switches, no Up or Down, one line saying who can change it", async () => {
  const api = server({ sections: [3, 1] });
  const box = mount(api, false);
  await settle();
  assert.deepEqual(secNames(box), ["Charlie", "Alpha"]);
  assert.equal(box.querySelectorAll(".secs-row button").length, 0);
  assert.equal(box.querySelectorAll("input.sw").length, 0, "hidden, not just disabled");
  assert.equal(box.querySelector("#secs-note").textContent, T("admin.taxa.sections_owner"));
  assert.equal(helpLine(box), T("admin.taxa.sections_help"));
  assert.equal(box.querySelectorAll(".row-act:not(.secs-row)").length, 4, "the tag rows are still there");
  assert.equal(api.calls.some((c) => c.method !== "GET"), false);
});

test("a writer with no sections still gets the owner line, not the how-to-add line", async () => {
  const box = mount(server(), false);
  await settle();
  assert.equal(box.querySelector("#secs-note").textContent, T("admin.taxa.sections_owner"));
  assert.equal(box.querySelector(".secs-list").hidden, true);
});

// ---- the post's tag chips ----

async function chipsPanel({ tags, sections = [] }) {
  const api = {
    async call(method, path) {
      if (path === "/api/v1/tags/sections") return ok({ sections: sections.map((id) => ({ id, name: NAME(id) })) });
      if (path.startsWith("/api/v1/series")) return ok({ series: [], next_cursor: null });
      const one = /^\/api\/v1\/tags\/(\d+)$/.exec(path);
      if (one) return ok({ id: Number(one[1]), slug: "x", name: NAME(Number(one[1])) });
      return err("network", 0);
    },
  };
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en });
  const base = { series_id: null, cover_media_id: null, excerpt: "", word_goal: null };
  let fields = { ...base, tags };
  const host = { api, fieldsUi: m.newFieldsUi(), fields: () => fields, setFields: (f) => (fields = { ...fields, ...f }), autoExcerpt: () => "", canUpload: false, offline: () => false };
  const box = document.createElement("div");
  document.body.replaceChildren(box);
  document.getElementById("live")?.replaceChildren();
  box.append(...m.fieldSections(host));
  await sleep(30);
  const chips = () => [...box.querySelectorAll(".tags .tag")];
  return { box, chips, fields: () => fields, base };
}

test("only the first chip is Primary, in words; a section says so in its name", async () => {
  const p = await chipsPanel({ tags: [3, 1, 2], sections: [3, 2] });
  const [a, b, c] = p.chips();
  assert.equal(a.querySelector(".tag-flag").textContent, T("admin.editor.fields.tag_flag"));
  assert.ok(a.classList.contains("primary"));
  assert.equal(p.box.querySelectorAll(".tag-flag").length, 1);
  assert.equal(b.classList.contains("primary"), false);
  assert.equal(a.getAttribute("aria-label"), T("admin.editor.fields.tag_primary_section", { name: "Charlie" }));
  assert.equal(b.getAttribute("aria-label"), "Alpha");
  assert.equal(c.getAttribute("aria-label"), T("admin.editor.fields.tag_section", { name: "Bravo" }));
  assert.equal(p.box.querySelector("#pf-tags-order").hidden, false);
});

test("one tag: no move keys and no order hint", async () => {
  const p = await chipsPanel({ tags: [1] });
  assert.equal(p.chips()[0].querySelectorAll("button").length, 1, "only remove");
  assert.equal(p.box.querySelector("#pf-tags-order").hidden, true);
});

test("move later: the order changes, the next chip becomes primary, the move is announced, a reorder is a change", async () => {
  const p = await chipsPanel({ tags: [3, 1, 2] });
  const before = p.fields();
  p.chips()[0].querySelector('button[data-d="1"]').click();
  await settle(); // the mover is a lazy chunk
  assert.deepEqual(p.fields().tags, [1, 3, 2]);
  assert.equal(m.sameFields(p.fields(), before), false, "a reorder alone is an unsaved change");
  assert.equal(p.chips()[0].getAttribute("aria-label"), T("admin.editor.fields.tag_primary", { name: "Alpha" }));
  assert.equal(p.chips()[0].querySelector('button[data-d="-1"]').disabled, true);
  assert.equal(document.activeElement.closest(".tag").dataset.id, "3", "focus stays on the moved chip");
  await sleep(80);
  assert.equal(live(), T("admin.editor.fields.tag_moved", { name: "Charlie", n: "2", m: "3" }));
  assert.equal(m.sameFields({ ...p.fields(), tags: [3, 1, 2] }, before), true);
});

test("Alt + Arrow on a chip key moves the chip; a plain arrow, or the end of the row, does nothing", async () => {
  const p = await chipsPanel({ tags: [1, 2, 3] });
  const press = async (chip, k, alt) => {
    const e = new win.KeyboardEvent("keydown", { key: k, altKey: alt, bubbles: true, cancelable: true });
    chip.querySelector("button").dispatchEvent(e);
    await settle(); // the mover is a lazy chunk
    return e;
  };
  await press(p.chips()[1], "ArrowLeft", false);
  assert.deepEqual(p.fields().tags, [1, 2, 3]);
  const first = await press(p.chips()[1], "ArrowLeft", true);
  assert.equal(first.defaultPrevented, true, "the browser's own Alt + Arrow (history) is stopped at once, before the mover loads");
  assert.deepEqual(p.fields().tags, [2, 1, 3]);
  await press(p.chips()[0], "ArrowLeft", true);
  assert.deepEqual(p.fields().tags, [2, 1, 3], "already first");
  await press(p.chips()[2], "ArrowRight", true);
  assert.deepEqual(p.fields().tags, [2, 1, 3], "already last");
  await press(p.chips()[0], "ArrowRight", true);
  assert.deepEqual(p.fields().tags, [1, 2, 3]);
});

test("the move keys have names for screen readers", async () => {
  const p = await chipsPanel({ tags: [1, 2] });
  const [a] = p.chips();
  assert.equal(a.querySelector('button[data-d="-1"]').getAttribute("aria-label"), T("admin.editor.fields.tag_earlier", { name: "Alpha" }));
  assert.equal(a.querySelector('button[data-d="1"]').getAttribute("aria-label"), T("admin.editor.fields.tag_later", { name: "Alpha" }));
  assert.equal(a.getAttribute("aria-describedby"), "pf-tags-order");
});
