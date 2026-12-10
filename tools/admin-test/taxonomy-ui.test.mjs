// The tag/series screens' edges and the shared row menu, in happy-dom against a fake Api: merging into
// something just deleted, the merge picker's concurrent searches and error texts, and the three-dots
// menu's keyboard behaviour.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/tags" });
for (const k of ["document", "Node", "HTMLElement", "addEventListener", "removeEventListener", "innerHeight"]) {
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
const T = (k, vars = {}) => en[k].replace(/\{(\w+)\}/g, (_, n) => vars[n]);

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { mountTaxonomy } from ${JSON.stringify(src("taxonomy/index.ts"))};
      export { fold } from ${JSON.stringify(src("taxonomy/pick.ts"))};
      export { initI18n } from ${JSON.stringify(src("i18n.ts"))};
      export { loadExtra, closePop, rowMenu } from ${JSON.stringify(src("ui.ts"))};`,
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
await m.loadExtra(); // the part that places an inline question, as after the first paint
// Expected failures are logged on purpose; keep the test output readable.
console.error = () => {};
console.warn = () => {};
const settle = async () => {
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const ok = (value) => ({ ok: true, value });
const err = (code, status, field) => ({ ok: false, error: { code, status, ...(field ? { field } : {}) } });
const TAGS = [
  { id: 1, slug: "travel", name: "Travel" },
  { id: 2, slug: "notes", name: "Notes" },
  { id: 3, slug: "hanoi", name: "Hanoi" },
];
function fakeApi(answers) {
  const calls = [];
  return {
    calls,
    call: async (method, path, body) => {
      calls.push({ method, path, body });
      // The Tags screen also reads the sections; these tests are not about them.
      if (path === "/api/v1/tags/sections" && method === "GET" && answers[`${method} ${path}`] === undefined) return { ok: true, value: { sections: [] } };
      const a = answers[`${method} ${path.replace(/\?.*/, "")}`];
      if (a === undefined) throw new Error(`unexpected ${method} ${path}`);
      return typeof a === "function" ? a(path, body) : a;
    },
  };
}
function mount(kind, api) {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en });
  m.closePop(false);
  document.body.replaceChildren();
  const box = document.createElement("div");
  document.body.append(box);
  m.mountTaxonomy(box, kind, api);
  return box;
}
const pop = () => document.querySelector(".pop, .confirm.inline");
async function openMerge(box) {
  box.querySelectorAll(".row-act .ib")[0].click();
  document.querySelectorAll(".pop .menu-item")[1].click();
  await settle();
}
const options = () => [...document.querySelectorAll("#tx-into-list [role=option]")].map((o) => o.textContent);
const type = (v) => {
  const input = document.querySelector("#tx-into");
  input.value = v;
  input.dispatchEvent(new win.Event("input"));
};
const listAnswers = (extra = {}) => ({
  "GET /api/v1/tags": ok({ tags: TAGS, next_cursor: null }),
  "GET /api/v1/tags/1/usage": ok({ posts: 2 }),
  ...extra,
});

for (const [kind, key] of [["tags", "tags"], ["series", "series"]]) {
  test(`merging ${kind} into one just deleted says it is gone and reloads the list`, async () => {
    const rows = kind === "tags" ? TAGS : TAGS.map((x) => ({ id: x.id, slug: x.slug, title: x.name, description: "" }));
    const api = fakeApi({
      [`GET /api/v1/${key}`]: ok({ [key]: rows, next_cursor: null }),
      [`GET /api/v1/${key}/1/usage`]: ok({ posts: 2 }),
      [`POST /api/v1/${key}/1/merge`]: err("input.invalid", 400, "into"),
    });
    const box = mount(kind, api);
    await settle();
    await openMerge(box);
    type("hanoi");
    await settle();
    document.querySelector("#tx-into").dispatchEvent(new win.KeyboardEvent("keydown", { key: "Enter" }));
    await settle();
    const lists = () => api.calls.filter((c) => c.method === "GET" && c.path.startsWith(`/api/v1/${key}?`) && !c.path.includes("limit=100")).length;
    const before = lists();
    pop().querySelector(".btn.primary").click();
    await settle();
    assert.equal(document.querySelector(".toast")?.textContent, en[`admin.taxa_${kind}.gone`]);
    assert.ok(lists() > before, "the list is loaded again");
  });
}

test("tag merge: a refused write on D1's daily quota says when it resets, never a raw key", async () => {
  const resets = Date.UTC(2026, 11, 2);
  const api = fakeApi(listAnswers({ "POST /api/v1/tags/1/merge": { ok: false, error: { code: "store.daily_limit", status: 503, resets_at: resets } } }));
  const box = mount("tags", api);
  await settle();
  await openMerge(box);
  type("hanoi");
  await settle();
  document.querySelector("#tx-into").dispatchEvent(new win.KeyboardEvent("keydown", { key: "Enter" }));
  await settle();
  pop().querySelector(".btn.primary").click();
  await settle();
  const time = new Date(resets).toLocaleTimeString("en", { hour: "numeric", minute: "2-digit" });
  const shown = pop().querySelector(".auth-alert").textContent;
  assert.equal(shown, T("admin.state.daily_limit", { time }));
  assert.match(shown, /^The blog has used today's free database quota\. Nothing was changed\. Try again after \d{1,2}:\d{2}/);
  assert.ok(!shown.includes("store.daily_limit") && !shown.includes("{"));
});

// Series keep their own merge picker (taxonomy/pick.ts); tags use the editor's (tags/pick.ts).
const SERIES = TAGS.map((x) => ({ id: x.id, slug: x.slug, title: x.name, description: "" }));
const seriesAnswers = (extra = {}) => ({
  "GET /api/v1/series": ok({ series: SERIES, next_cursor: null }),
  "GET /api/v1/series/1/usage": ok({ posts: 2 }),
  ...extra,
});

test("two quick searches fetch a page once: no duplicate suggestions", async () => {
  let gets = 0;
  const api = fakeApi(
    seriesAnswers({
      "GET /api/v1/series": async () => {
        gets++;
        await sleep(30);
        return ok({ series: SERIES, next_cursor: null });
      },
    }),
  );
  // The list screen needs its own (instant) first page; the picker reads limit=100.
  const slow = api.call;
  api.call = (method, path, body) => (path.includes("limit=100") ? slow(method, path, body) : Promise.resolve(ok({ series: SERIES, next_cursor: null })));
  const box = mount("series", api);
  await settle();
  await openMerge(box);
  type("o");
  type("ote");
  await sleep(120);
  await settle();
  assert.equal(gets, 1, "one page request");
  assert.deepEqual(options(), ["Notes"]);
});

for (const [name, answer, text] of [
  ["403 says you may not merge", err("auth.forbidden", 403), "admin.taxa.merge_denied"],
  ["a dropped connection says it cannot reach the blog", err("network", 0), "admin.state.network_title"],
  ["any other failure says something went wrong", err("internal", 500), "admin.state.error_title"],
]) {
  test(`series merge picker: ${name}`, async () => {
    const api = fakeApi(seriesAnswers());
    const slow = api.call;
    api.call = (method, path, body) => (path.includes("limit=100") ? Promise.resolve(answer) : slow(method, path, body));
    const box = mount("series", api);
    await settle();
    await openMerge(box);
    assert.equal(pop().querySelector(".field .hint[role=status]").textContent, en[text]);
  });
}

test("series merge picker: D1's daily limit says when it resets, not that something went wrong", async () => {
  const resets = Date.UTC(2026, 11, 2);
  const api = fakeApi(seriesAnswers());
  const slow = api.call;
  api.call = (method, path, body) => (path.includes("limit=100") ? Promise.resolve({ ok: false, error: { code: "store.daily_limit", status: 503, resets_at: resets } }) : slow(method, path, body));
  const box = mount("series", api);
  await settle();
  await openMerge(box);
  const time = new Date(resets).toLocaleTimeString("en", { hour: "numeric", minute: "2-digit" });
  assert.equal(pop().querySelector(".field .hint[role=status]").textContent, T("admin.state.daily_limit", { time }));
});

test("tag merge picker: a failed tag list says so in words, never a raw key", async () => {
  const api = fakeApi(listAnswers());
  const slow = api.call;
  api.call = (method, path, body) => (path.includes("limit=100") ? Promise.resolve(err("auth.forbidden", 403)) : slow(method, path, body));
  const box = mount("tags", api);
  await settle();
  await openMerge(box);
  type("n");
  await settle();
  const note = pop().querySelector(".combo-pop .hint[role=status]").textContent;
  assert.equal(note, en["admin.tags.pick.failed"].replace("{code}", "auth.forbidden"));
});

// happy-dom has no default key actions, so only what our own handlers do is checked here: the
// real Enter / Space / Tab / Escape walk is tools/worker-test/row-menu-keys.test.mjs, in Chrome.
test("row menu: opens into the first item, items are tab stops, Escape handler closes and refocuses, an item runs and closes", async () => {
  document.body.replaceChildren();
  const hits = [];
  const btn = m.rowMenu("More", [["One", () => hits.push(1)], ["Two", () => hits.push(2)]]);
  document.body.append(btn);
  btn.focus();
  btn.click();
  const items = [...document.querySelectorAll(".pop .menu-item")];
  assert.equal(btn.getAttribute("aria-expanded"), "true");
  assert.equal(pop().getAttribute("role"), "dialog");
  assert.equal(document.activeElement, items[0], "focus moves to the first item");
  assert.ok(items.every((i) => i.tabIndex >= 0 && i.type === "button"), "every item is a tab stop");
  document.dispatchEvent(new win.KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  assert.equal(pop(), null, "Escape closes it");
  assert.equal(btn.getAttribute("aria-expanded"), "false");
  assert.equal(document.activeElement, btn, "focus is back on the button");
  btn.click();
  document.querySelectorAll(".pop .menu-item")[1].click();
  assert.deepEqual(hits, [2]);
  assert.equal(pop(), null);
});

test("series merge picker: an Enter that belongs to an input method picks nothing", async () => {
  const rows = TAGS.map((x) => ({ id: x.id, slug: x.slug, title: x.name, description: "" }));
  const api = fakeApi({ "GET /api/v1/series": ok({ series: rows, next_cursor: null }), "GET /api/v1/series/1/usage": ok({ posts: 2 }) });
  const box = mount("series", api);
  await settle();
  await openMerge(box);
  type("hanoi");
  await settle();
  const input = document.querySelector("#tx-into");
  for (const ime of [{ isComposing: true }, { keyCode: 229 }]) {
    const e = new win.KeyboardEvent("keydown", { key: "Enter", cancelable: true, ...ime });
    input.dispatchEvent(e);
    assert.equal(e.defaultPrevented, false, JSON.stringify(ime));
  }
  const plain = new win.KeyboardEvent("keydown", { key: "Enter", cancelable: true });
  input.dispatchEvent(plain);
  assert.equal(plain.defaultPrevented, true, "a plain Enter still picks");
});
