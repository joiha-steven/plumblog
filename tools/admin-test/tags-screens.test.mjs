// The Tags and Series screens (post counts, Name/Posts sort, rows that open the filtered posts
// list) and the posts list's tag filter (type-to-search field, removable tag and series chips),
// in happy-dom against a fake Api, with the real English text.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/tags" });
for (const k of ["document", "Node", "HTMLElement", "history", "addEventListener", "removeEventListener", "innerHeight"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
Object.defineProperty(globalThis, "location", { value: win.location, configurable: true, writable: true });
Object.defineProperty(globalThis, "navigator", { get: () => ({ onLine: true }), configurable: true });
document.documentElement.lang = "en";

// Flat `key = "text"` lines, and plural tables `key = { one = "..", other = ".." }` as `key.one`, `key.other`.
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
    contents: `export { mountTaxonomy } from ${JSON.stringify(src("taxonomy/index.ts"))};
      export { postsList } from ${JSON.stringify(src("lists.ts"))};
      export { watch } from ${JSON.stringify(src("sidenav.ts"))};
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

const boot = { nonce: "", site: "S", lang: "en", langs: ["en"] };
const initText = () => m.initI18n(boot, { messages: en, fallback: en }, async () => ({ messages: {}, fallback: {} }));
const settle = async () => {
  for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 0));
};
const ok = (value) => ({ ok: true, value });
const err = (code, status) => ({ ok: false, error: { code, status } });

/** `answers["METHOD /path"]` (query dropped) is a value or a function of (path, body); records calls. */
function fakeApi(answers, extra = {}) {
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
    ...extra,
  };
}
const sortOf = (path) => new URL(path, "http://x").searchParams.get("sort");

// --- the Tags and Series screens ---

function mountScreen(kind, api) {
  initText();
  m.closePop(false);
  history.replaceState(null, "", `/admin/${kind}`);
  document.body.replaceChildren();
  const box = document.createElement("div");
  document.body.append(box);
  m.mountTaxonomy(box, kind, api);
  return box;
}
const rowTitles = (box) => [...box.querySelectorAll(".row-title")].map((x) => x.textContent);
const sortButton = (box, name) => [...box.querySelectorAll(".seg button")].find((b) => b.textContent === name);

const KINDS = {
  tags: {
    key: "tags",
    param: "tag",
    item: (id, name, posts) => ({ id, slug: `t${id}`, name, posts }),
    title: (name) => `#${name}`,
  },
  series: {
    key: "series",
    param: "series",
    item: (id, name, posts) => ({ id, slug: `s${id}`, title: name, description: "", posts }),
    title: (name) => name,
  },
};

for (const [kind, k] of Object.entries(KINDS)) {
  const url = `GET /api/v1/${kind}`;
  const page = (items) => ok({ [kind]: items, next_cursor: null });

  test(`${kind}: each row shows its post count, singular or plural, and opens the posts list filtered by it`, async () => {
    const box = mountScreen(kind, fakeApi({ [url]: page([k.item(1, "Alpha", 1), k.item(2, "Beta", 12), k.item(3, "Gamma", 0)]) }));
    await settle();
    const rows = [...box.querySelectorAll("a.row")];
    assert.deepEqual(rows.map((a) => a.getAttribute("href")), [1, 2, 3].map((id) => `/admin/?${k.param}=${id}`));
    assert.deepEqual(rows.map((a) => a.querySelector(".row-meta").textContent), ["1 published", "12 published", "0 published"]);
    assert.deepEqual(rowTitles(box), [k.title("Alpha"), k.title("Beta"), k.title("Gamma")]);
    assert.equal(box.querySelector(".seg").getAttribute("aria-label"), en["admin.taxa.sort"], "the sort keys are named");
  });

  test(`${kind}: Posts sort asks the server for sort=posts and redraws in the order it returns; Name goes back`, async () => {
    const api = fakeApi({
      [url]: (path) => (sortOf(path) === "posts" ? page([k.item(2, "Beta", 12), k.item(1, "Alpha", 1)]) : page([k.item(1, "Alpha", 1), k.item(2, "Beta", 12)])),
    });
    const box = mountScreen(kind, api);
    await settle();
    assert.equal(sortButton(box, en["admin.taxa.sort_name"]).getAttribute("aria-pressed"), "true");
    assert.deepEqual(rowTitles(box), [k.title("Alpha"), k.title("Beta")]);
    sortButton(box, en["admin.taxa.sort_posts"]).click();
    await settle();
    assert.ok(api.calls.some((c) => sortOf(c.path) === "posts"), "GET with sort=posts");
    assert.equal(sortButton(box, en["admin.taxa.sort_posts"]).getAttribute("aria-pressed"), "true");
    assert.deepEqual(rowTitles(box), [k.title("Beta"), k.title("Alpha")], "the server's order, not re-sorted here");
    sortButton(box, en["admin.taxa.sort_name"]).click();
    await settle();
    assert.deepEqual(rowTitles(box), [k.title("Alpha"), k.title("Beta")]);
    assert.equal(api.calls.at(-1).path.includes("sort=posts"), false, "Name asks without sort");
  });

  test(`${kind}: an answer that is no longer the latest request is dropped (sort switched, Load more in flight)`, async () => {
    // The first name page has a next page; its Load more answer is held back while the sort changes.
    let release;
    const held = new Promise((r) => (release = r));
    const api = fakeApi({
      [url]: async (path) => {
        if (sortOf(path) === "posts") return page([k.item(9, "Zed", 5)]);
        if (path.includes("cursor=")) {
          await held;
          return page([k.item(3, "Late", 1)]);
        }
        return ok({ [kind]: [k.item(1, "Alpha", 1)], next_cursor: "c1" });
      },
    });
    const box = mountScreen(kind, api);
    await settle();
    box.querySelector(".more button").click(); // Load more (name order) goes out and waits
    await settle();
    sortButton(box, en["admin.taxa.sort_posts"]).click();
    await settle();
    assert.deepEqual(rowTitles(box), [k.title("Zed")]);
    release();
    await settle();
    assert.deepEqual(rowTitles(box), [k.title("Zed")], "the late name page did not land on the posts order");
  });

  test(`${kind}: no ${kind} says so and shows no sort keys`, async () => {
    const box = mountScreen(kind, fakeApi({ [url]: page([]) }));
    await settle();
    assert.equal(box.querySelector(".empty strong").textContent, en[`admin.taxa_${kind}.empty`]);
    assert.equal(box.querySelector("a.row"), null);
    assert.equal(box.querySelector(".taxa-top").hidden, true);
  });

  test(`${kind}: a failed load shows the message with Try again, which loads the list`, async () => {
    let down = true;
    const box = mountScreen(kind, fakeApi({ [url]: () => (down ? err("internal", 500) : page([k.item(1, "Alpha", 3)])) }));
    await settle();
    const alert = box.querySelector("[role=alert]");
    assert.ok(alert, "the failure is announced");
    assert.ok(alert.textContent.includes(en["admin.state.error_title"]));
    assert.equal(box.querySelector("a.row"), null);
    down = false;
    alert.querySelector("button").click();
    await settle();
    assert.equal(box.querySelector("[role=alert]"), null);
    assert.equal(box.querySelector("a.row .row-meta").textContent, "3 published");
  });

  test(`${kind}: a failed sort by posts keeps its message and Try again repeats the sorted read`, async () => {
    let down = true;
    const api = fakeApi({ [url]: (path) => (sortOf(path) === "posts" && down ? err("network", 0) : page([k.item(1, "Alpha", 3)])) });
    const box = mountScreen(kind, api);
    await settle();
    sortButton(box, en["admin.taxa.sort_posts"]).click();
    await settle();
    assert.ok(box.querySelector("[role=alert]").textContent.includes(en["admin.state.network_title"]));
    down = false;
    box.querySelector("[role=alert] button").click();
    await settle();
    assert.equal(box.querySelectorAll("a.row").length, 1);
    assert.equal(sortOf(api.calls.at(-1).path), "posts", "Try again keeps the chosen sort");
  });
}

// The screens have no role check of their own: a writer sees the same list (the server decides
// what a write may do), so there is no separate writer case to pin here.

// --- the posts list's tag and series filter ---

const post = (id) => ({
  id, kind: "post", translation_group: id, lang: "en", slug: `p${id}`, status: "draft", trashed_from: null, published_at: 1, author_id: 1,
  title: `Post ${id}`, excerpt: "", word_count: 1, reading_minutes: 1, pinned: false, comments_enabled: true, cover_media_id: null,
  series_id: null, series_position: null, created_at: 1, updated_at: 1, version: 1, tags: [],
});
const TAGS = [
  { id: 7, slug: "tea", name: "Tea" },
  { id: 8, slug: "coffee", name: "Coffee" },
];
/** An Api for the list: posts, the zone read, the tag pages, and the chip reads. */
function listApi(more = {}) {
  const queries = [];
  const api = fakeApi(
    {
      "GET /api/v1/settings": ok({ settings: {} }),
      "GET /api/v1/tags": ok({ tags: TAGS, next_cursor: null }),
      "GET /api/v1/tags/7": ok(TAGS[0]),
      "GET /api/v1/tags/8": ok(TAGS[1]),
      "GET /api/v1/series/5": ok({ id: 5, slug: "brew", title: "Brewing" }),
      ...more,
    },
    {
      queries,
      posts: async (q) => {
        // The sidebar's own counts read (limit 1) is not a list read.
        if (q.limit !== 1) queries.push(q);
        return ok({ posts: [post(1)], next_cursor: null });
      },
    },
  );
  const call = api.call;
  // Reads nobody pinned (the zone, which settings it asks for) answer as an empty site.
  api.call = async (method, path, body) => {
    try {
      return await call(method, path, body);
    } catch {
      return ok({ settings: {} });
    }
  };
  return api;
}
function mountList(api, url) {
  initText();
  history.replaceState(null, "", url);
  document.body.replaceChildren();
  const find = document.createElement("div");
  // The chip reads its tag or series through the watched Api, as the app wires it.
  const el = m.postsList(m.watch(api), { user: 1, newPost: () => document.createElement("a"), drafts: async () => [], find });
  document.body.append(find, el);
  return el;
}
const chips = (el) => [...el.querySelectorAll(".tagrow .tag")];
const field = (el) => el.querySelector(".tagfind input");
function type(input, text) {
  input.focus();
  input.value = text;
  input.dispatchEvent(new win.Event("input", { bubbles: true }));
}

test("the tag filter is a labelled field in its own row, and it is keyboard operable", async () => {
  const el = mountList(listApi(), "/admin/");
  await settle();
  const input = field(el);
  assert.ok(input, "the field is mounted");
  assert.equal(input.getAttribute("aria-label"), en["admin.tags.find"]);
  assert.equal(input.getAttribute("role"), "combobox");
  assert.equal(el.querySelector(".tagrow .tagfind input"), input);
  // Keys alone: focus opens the list, ArrowDown marks an option, Enter picks it.
  input.focus();
  await settle();
  assert.equal(input.getAttribute("aria-expanded"), "true");
  input.dispatchEvent(new win.KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true, cancelable: true }));
  assert.equal(document.querySelector("[role=option][aria-selected=true]").textContent, "#Tea");
  input.dispatchEvent(new win.KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
  await settle();
  assert.equal(location.search, "?tag=7");
});

test("typing in the tag field searches the tags; picking one sets ?tag= and shows a removable chip", async () => {
  const api = listApi();
  const el = mountList(api, "/admin/?status=draft");
  await settle();
  assert.equal(chips(el).length, 0);
  type(field(el), "cof");
  await settle();
  assert.ok(api.calls.some((c) => c.method === "GET" && c.path.startsWith("/api/v1/tags?")), "the tags are read for the search");
  const options = [...document.querySelectorAll("[role=option]")];
  assert.deepEqual(options.map((o) => o.textContent), ["#Coffee"], "only the match is offered");
  options[0].click();
  await settle();
  assert.equal(location.search, "?status=draft&tag=8");
  assert.deepEqual(api.queries.at(-1), { kind: "post", limit: 20, status: "draft", tag: 8 });
  assert.equal(chips(el).length, 1);
  assert.equal(chips(el)[0].querySelector("span").textContent, "#Coffee");
  assert.equal(field(el).value, "", "the field is emptied after a pick");
});

test("removing the tag chip clears only the tag and keeps the status", async () => {
  const api = listApi();
  const el = mountList(api, "/admin/?status=draft&tag=7");
  await settle();
  assert.equal(chips(el).length, 1);
  const x = chips(el)[0].querySelector("button");
  assert.equal(x.getAttribute("aria-label"), en["admin.list.tag_clear"], "the remove key is named");
  x.click();
  await settle();
  assert.equal(location.search, "?status=draft");
  assert.equal(chips(el).length, 0);
  assert.deepEqual(api.queries.at(-1), { kind: "post", limit: 20, status: "draft" });
});

test("a series filter shows its title as a chip; removing it clears only the series", async () => {
  const api = listApi();
  const el = mountList(api, "/admin/?status=draft&series=5");
  await settle();
  assert.deepEqual(api.queries[0], { kind: "post", limit: 20, status: "draft", series: 5 });
  assert.equal(chips(el).length, 1);
  assert.equal(chips(el)[0].querySelector("span").textContent, "Brewing");
  const x = chips(el)[0].querySelector("button");
  assert.equal(x.getAttribute("aria-label"), en["admin.list.series_clear"]);
  x.click();
  await settle();
  assert.equal(location.search, "?status=draft");
  assert.equal(chips(el).length, 0);
  assert.deepEqual(api.queries.at(-1), { kind: "post", limit: 20, status: "draft" });
});

test("a tag and a series together show two chips; removing one keeps the other", async () => {
  const api = listApi();
  const el = mountList(api, "/admin/?tag=7&series=5");
  await settle();
  assert.deepEqual(chips(el).map((c) => c.querySelector("span").textContent), ["#Tea", "Brewing"]);
  chips(el)[0].querySelector("button").click();
  await settle();
  assert.equal(location.search, "?series=5");
  assert.deepEqual(chips(el).map((c) => c.querySelector("span").textContent), ["Brewing"]);
});

test("picking a tag keeps the series filter: the API narrows by both", async () => {
  const api = listApi();
  const el = mountList(api, "/admin/?series=5");
  await settle();
  type(field(el), "tea");
  await settle();
  document.querySelector("[role=option]").click();
  await settle();
  assert.equal(location.search, "?series=5&tag=7");
  assert.deepEqual(chips(el).map((c) => c.querySelector("span").textContent), ["#Tea", "Brewing"]);
  assert.equal(api.queries.at(-1).tag, 7);
  assert.equal(api.queries.at(-1).series, 5);
});

test("a chip whose read fails shows no chip, and the list still loads and can be filtered", async () => {
  const api = listApi({ "GET /api/v1/tags/7": err("store.not_found", 404), "GET /api/v1/series/5": () => err("network", 0) });
  const el = mountList(api, "/admin/?tag=7&series=5");
  await settle();
  assert.equal(chips(el).length, 0, "neither chip is left hidden and pending");
  assert.equal(el.querySelectorAll(".tag.is-pending").length, 0);
  assert.deepEqual(api.queries[0], { kind: "post", limit: 20, tag: 7, series: 5 });
  assert.equal(el.querySelectorAll(".rows .row").length, 1, "the list drew");
  assert.ok(field(el), "the field is still there");
});

test("a failed tag read in the search shows a plain message in the field's list, not a broken list", async () => {
  const api = listApi({ "GET /api/v1/tags": err("internal", 500) });
  const el = mountList(api, "/admin/");
  await settle();
  field(el).focus();
  await settle();
  const note = document.querySelector(".combo-pop [role=status]");
  assert.equal(note.textContent, en["admin.tags.pick.failed"].replace("{code}", "internal"));
  assert.equal(document.querySelectorAll("[role=option]").length, 0);
  assert.equal(el.querySelectorAll(".rows .row").length, 1, "the posts list is unaffected");
});
