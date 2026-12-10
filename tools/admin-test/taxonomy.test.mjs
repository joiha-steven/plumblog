// Posts > Tags / Series (web/admin/src/taxonomy) and Settings > Redirects (web/admin/src/redirects) in
// happy-dom against a fake Api: empty list, offline, paging with a stale cursor, rename to a taken
// address, delete and merge confirms with the server's count, the merge picker's accent-insensitive
// filter, and each redirect refusal under its field.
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
      export { mountRedirects } from ${JSON.stringify(src("redirects/index.ts"))};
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
await m.loadExtra(); // the part that places an inline question, as after the first paint
// Expected failures are logged on purpose; keep the test output readable.
console.error = () => {};
console.warn = () => {};

const settle = async () => {
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
};
const TAGS = [
  { id: 1, slug: "travel", name: "Du l\u1ecbch" },
  { id: 2, slug: "notes", name: "Ghi ch\u00e9p" },
  { id: 3, slug: "hanoi", name: "H\u00e0 N\u1ed9i" },
];

/** `answers["METHOD /path"]` (query dropped) is a value or a function of (path, body). */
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
const ok = (value) => ({ ok: true, value });
const err = (code, status, field) => ({ ok: false, error: { code, status, ...(field ? { field } : {}) } });

function mount(kind, api) {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en"] }, { messages: en, fallback: en });
  m.closePop(false);
  document.body.replaceChildren();
  const box = document.createElement("div");
  document.body.append(box);
  if (kind === "redirects") m.mountRedirects(box, api, { offline: () => !online, head: document.body.appendChild(document.createElement("div")) });
  else m.mountTaxonomy(box, kind, api);
  return box;
}
const menuItem = async (box, row, n) => {
  box.querySelectorAll(".row-act .ib")[row].click();
  document.querySelectorAll(".pop .menu-item")[n].click();
  await settle();
};
const pop = () => document.querySelector(".pop, .confirm.inline");

test("an empty site says so, with a hint", async () => {
  const box = mount("tags", fakeApi({ "GET /api/v1/tags": ok({ tags: [], next_cursor: null }) }));
  await settle();
  assert.equal(box.querySelector(".empty strong").textContent, en["admin.taxa_tags.empty"]);
});

test("offline: the list says so with Try again, which loads it", async () => {
  let down = true;
  const box = mount("series", fakeApi({ "GET /api/v1/series": () => (down ? err("network", 0) : ok({ series: [{ id: 1, slug: "s", title: "S", description: "" }], next_cursor: null })) }));
  await settle();
  assert.ok(box.textContent.includes(en["admin.state.network_title"]));
  down = false;
  box.querySelector("button").click();
  await settle();
  assert.equal(box.querySelector(".row-title").textContent, "S");
  assert.equal(box.querySelector(".row-ex").textContent, "/series/s");
});

test("Load more appends; a refused stale cursor reloads from the first page", async () => {
  let refuse = false;
  const api = fakeApi({
    "GET /api/v1/tags": (path) => {
      const cursor = new URL(path, "http://x").searchParams.get("cursor");
      if (cursor && refuse) return err("input.invalid", 400, "cursor");
      return cursor ? ok({ tags: [TAGS[2]], next_cursor: null }) : ok({ tags: TAGS.slice(0, 2), next_cursor: "c1" });
    },
  });
  const box = mount("tags", api);
  await settle();
  assert.equal(box.querySelectorAll(".row-act").length, 2);
  box.querySelector(".more button").click();
  await settle();
  assert.equal(box.querySelectorAll(".row-act").length, 3);
  assert.equal(box.querySelector(".more button"), null, "last page: no Load more");
  // Again, with the cursor now refused (a deploy changed the order).
  const box2 = mount("tags", api);
  await settle();
  refuse = true;
  box2.querySelector(".more button").click();
  await settle();
  assert.equal(box2.querySelectorAll(".row-act").length, 2, "the first page again, not old rows plus it");
  assert.equal(box2.querySelector("[role=alert]"), null);
});

test("a tag row opens the posts list filtered by it; a series row does the same by series", async () => {
  const box = mount("tags", fakeApi({ "GET /api/v1/tags": ok({ tags: [TAGS[0]], next_cursor: null }) }));
  await settle();
  assert.equal(box.querySelector("a.row").getAttribute("href"), "/admin/?tag=1");
  const sbox = mount("series", fakeApi({ "GET /api/v1/series": ok({ series: [{ id: 4, slug: "s", title: "S", description: "" }], next_cursor: null }) }));
  await settle();
  assert.equal(sbox.querySelector("a.row").getAttribute("href"), "/admin/?series=4");
});

test("rename to an address another tag has: the message sits under the address, nothing changes", async () => {
  const api = fakeApi({ "GET /api/v1/tags": ok({ tags: TAGS, next_cursor: null }), "PATCH /api/v1/tags/1": err("store.conflict", 409, "slug") });
  const box = mount("tags", api);
  await settle();
  await menuItem(box, 0, 0);
  const slug = document.querySelector("#tx-slug");
  slug.value = "notes";
  document.querySelector("form.confirm").requestSubmit();
  await settle();
  assert.deepEqual(api.calls.at(-1), { method: "PATCH", path: "/api/v1/tags/1", body: { slug: "notes" } });
  assert.equal(pop().querySelector("[role=alert]").textContent, en["admin.taxa_tags.slug_taken"]);
  assert.equal(slug.getAttribute("aria-invalid"), "true");
  assert.equal(box.querySelector(".row-ex").textContent, "/tag/travel", "the row keeps its address");
});

test("rename of the name only never sends the slug, so an old address like a--b can still be renamed", async () => {
  const old = [{ id: 1, slug: "a--b", name: "Old" }];
  const api = fakeApi({ "GET /api/v1/tags": ok({ tags: old, next_cursor: null }), "PATCH /api/v1/tags/1": (_p, body) => ok({ id: 1, slug: "a--b", name: body.name }) });
  const box = mount("tags", api);
  await settle();
  await menuItem(box, 0, 0);
  document.querySelector("#tx-name").value = "New";
  document.querySelector("form.confirm").requestSubmit();
  await settle();
  assert.deepEqual(api.calls.at(-1), { method: "PATCH", path: "/api/v1/tags/1", body: { name: "New" } });
  assert.equal(box.querySelector(".row-ex").textContent, "/tag/a--b");
  assert.equal(document.querySelector(".toast").textContent, T("admin.taxa.renamed"));
});

test("rename that moves the address says the old one redirects, and the row shows the new one", async () => {
  const api = fakeApi({ "GET /api/v1/tags": ok({ tags: TAGS, next_cursor: null }), "PATCH /api/v1/tags/1": (_p, body) => ok({ id: 1, slug: body.slug, name: "Du l\u1ecbch" }) });
  const box = mount("tags", api);
  await settle();
  await menuItem(box, 0, 0);
  document.querySelector("#tx-slug").value = "du-lich";
  document.querySelector("form.confirm").requestSubmit();
  await settle();
  assert.equal(box.querySelector(".row-ex").textContent, "/tag/du-lich");
  assert.equal(document.querySelector(".toast").textContent, T("admin.taxa.renamed_moved", { from: "/tag/travel", to: "/tag/du-lich" }));
});

test("delete: the confirm says how many posts, from the server's count; a vanished tag reloads the list", async () => {
  let gone = false;
  const api = fakeApi({
    "GET /api/v1/tags": () => ok({ tags: gone ? TAGS.slice(1) : TAGS, next_cursor: null }),
    "GET /api/v1/tags/1/usage": ok({ posts: 9 }),
    "DELETE /api/v1/tags/1": () => ((gone = true), err("store.not_found", 404)),
  });
  const box = mount("tags", api);
  await settle();
  await menuItem(box, 0, 2);
  assert.equal(pop().querySelector(".confirm-q .hint").textContent, T("admin.taxa_tags.delete_hint", { posts: T("admin.taxa.posts", { n: "9" }), path: "/tag/travel" }));
  pop().querySelector(".btn.danger").click();
  await settle();
  assert.equal(box.querySelectorAll(".row-act").length, 2, "reloaded without the vanished tag");
  assert.equal(document.querySelector(".toast").textContent, en["admin.taxa_tags.gone"]);
});

test("delete offline: refused in words, nothing sent", async () => {
  const api = fakeApi({ "GET /api/v1/tags": ok({ tags: TAGS, next_cursor: null }), "GET /api/v1/tags/1/usage": ok({ posts: 2 }) });
  const box = mount("tags", api);
  await settle();
  await menuItem(box, 0, 2);
  online = false;
  pop().querySelector(".btn.danger").click();
  await settle();
  online = true;
  assert.equal(pop().querySelector("[role=alert]").textContent, en["admin.state.network_title"]);
  assert.ok(!api.calls.some((c) => c.method === "DELETE"));
});

test("merge: type without accents to find the target, the source is left out, confirm names the count", async () => {
  const api = fakeApi({
    "GET /api/v1/tags": (path) => (new URL(path, "http://x").searchParams.get("limit") === "100" ? ok({ tags: TAGS, next_cursor: null }) : ok({ tags: TAGS, next_cursor: null })),
    "GET /api/v1/tags/1/usage": ok({ posts: 9 }),
    "POST /api/v1/tags/1/merge": ok(TAGS[2]),
  });
  const box = mount("tags", api);
  await settle();
  await menuItem(box, 0, 1);
  const go = pop().querySelector(".btn.primary");
  assert.equal(go.disabled, true, "nothing to merge into until one is chosen");
  const input = document.querySelector("#tx-into");
  const options = () => [...document.querySelectorAll("#tx-into-list [role=option]")].map((o) => o.textContent);
  assert.ok(!options().includes("#Du l\u1ecbch"), "the source is not offered");
  input.value = "ha noi";
  input.dispatchEvent(new win.Event("input"));
  await settle();
  // The editor's tag picker (tags/pick.ts) names tags without the "#".
  assert.deepEqual(options(), ["H\u00e0 N\u1ed9i"]);
  input.dispatchEvent(new win.KeyboardEvent("keydown", { key: "Enter" }));
  await settle();
  assert.equal(input.value, "H\u00e0 N\u1ed9i", "the field shows the pick");
  assert.equal(document.querySelector(".combo-pop").hidden, true, "the suggestions close, so the confirm and its button show");
  assert.equal(go.disabled, false);
  assert.ok(pop().querySelector(".confirm-q > .hint").textContent.startsWith(T("admin.taxa.posts", { n: "9" })));
  go.click();
  await settle();
  assert.deepEqual(api.calls.at(-1), { method: "POST", path: "/api/v1/tags/1/merge", body: { into: 3 } });
  assert.equal(box.querySelectorAll(".row-act").length, 2, "the merged tag leaves the list");
});

test("fold matches Vietnamese without marks, d-stroke as d", () => {
  assert.equal(m.fold("\u0110\u00e0 L\u1ea1t \u1ede H\u1ed9i An"), "da lat o hoi an");
});

const REDIRECTS = [{ from: "/old", to: "/new", created_at: Date.UTC(2026, 0, 1) }];
const redirectsApi = (put, del = ok(undefined)) => fakeApi({ "GET /api/v1/redirects": ok({ redirects: REDIRECTS, next_cursor: null }), "PUT /api/v1/redirects": put, "DELETE /api/v1/redirects": del });
const addRedirect = async (box, from, to) => {
  document.querySelector("[data-act=add]").click();
  document.querySelector("#rd-from").value = from;
  document.querySelector("#rd-to").value = to;
  box.querySelector(".rd-add form").requestSubmit();
  await settle();
};

test("redirects: empty list says so", async () => {
  const box = mount("redirects", fakeApi({ "GET /api/v1/redirects": ok({ redirects: [], next_cursor: null }) }));
  await settle();
  assert.equal(box.querySelector(".empty strong").textContent, en["admin.redirects.empty"]);
});

test("redirects: a loop is refused under the new address, a live post under the old one", async () => {
  let answer = err("redirect.loop", 400, "to");
  const box = mount("redirects", redirectsApi(() => answer));
  await settle();
  await addRedirect(box, "/new", "/old");
  assert.equal(document.querySelector("#rd-to-err").textContent, en["admin.redirects.err_loop"]);
  assert.equal(document.querySelector("#rd-to").getAttribute("aria-invalid"), "true");
  answer = err("redirect.from_live", 400, "from");
  box.querySelector(".rd-add form").requestSubmit();
  await settle();
  assert.equal(document.querySelector("#rd-from-err").textContent, en["admin.redirects.err_live"]);
});

test("redirects: from and to the same path is refused before asking the server", async () => {
  const api = redirectsApi(ok(undefined));
  const box = mount("redirects", api);
  await settle();
  await addRedirect(box, "/a", "/a");
  assert.equal(document.querySelector("#rd-to-err").textContent, en["admin.redirects.err_loop"]);
  assert.ok(!api.calls.some((c) => c.method === "PUT"));
});

/** Opens the edit form of the first row, sets its old address to `from` and saves; the writes sent. */
const editFrom = async (api, from) => {
  const box = mount("redirects", api);
  await settle();
  await menuItem(box, 0, 0);
  document.querySelector("#rd-from").value = from;
  box.querySelector(".rd-add form").requestSubmit();
  await settle();
  return api.calls.filter((c) => c.method !== "GET");
};

test("redirects: an edit is one write that names the row it replaces, never a delete", async () => {
  const api = redirectsApi(ok(undefined));
  const box = mount("redirects", api);
  await settle();
  await menuItem(box, 0, 0);
  assert.equal(document.querySelector("#rd-from").value, "/old", "the full path is in the form");
  document.querySelector("#rd-from").value = "/older";
  box.querySelector(".rd-add form").requestSubmit();
  await settle();
  const writes = api.calls.filter((c) => c.method !== "GET");
  assert.deepEqual(writes, [{ method: "PUT", path: "/api/v1/redirects", body: { from: "/older", to: "/new", replaces: "/old" } }]);
  assert.equal(document.querySelector(".toast").textContent, en["admin.redirects.saved"]);
});

test("redirects: an edit to the same row in another spelling sends no delete", async () => {
  // A trailing slash is the same row to the server: a delete after the write would remove it.
  assert.deepEqual(await editFrom(redirectsApi(ok(undefined)), "/old/"), [
    { method: "PUT", path: "/api/v1/redirects", body: { from: "/old/", to: "/new", replaces: "/old" } },
  ]);
  // So is the other encoding of the same address.
  const cafe = [{ from: "/caf%C3%A9", to: "/new", created_at: Date.UTC(2026, 0, 1) }];
  const api = fakeApi({ "GET /api/v1/redirects": ok({ redirects: cafe, next_cursor: null }), "PUT /api/v1/redirects": ok(undefined), "DELETE /api/v1/redirects": ok(undefined) });
  assert.deepEqual(await editFrom(api, "/caf\u00e9"), [
    { method: "PUT", path: "/api/v1/redirects", body: { from: "/caf\u00e9", to: "/new", replaces: "/caf%C3%A9" } },
  ]);
  assert.equal(document.querySelector(".toast").textContent, en["admin.redirects.saved"]);
});

test("redirects: a failed edit says so and keeps the form open", async () => {
  const api = redirectsApi(err("redirect.loop", 400, "to"));
  assert.equal((await editFrom(api, "/older")).length, 1);
  assert.equal(document.querySelector("#rd-to-err").textContent, en["admin.redirects.err_loop"]);
});

test("redirects offline: nothing is sent, the form says so", async () => {
  const api = redirectsApi(ok(undefined));
  const box = mount("redirects", api);
  await settle();
  online = false;
  await addRedirect(box, "/x", "/y");
  online = true;
  assert.equal(box.querySelector(".rd-add [role=alert]").textContent, en["admin.state.network_title"]);
  assert.ok(!api.calls.some((c) => c.method === "PUT"));
});

test("redirects: folder rules from the first page are listed first, and one can be deleted", async () => {
  const folders = [{ from: "/category/*", to: "/tag/*", created_at: Date.UTC(2026, 0, 2) }];
  const api = fakeApi({ "GET /api/v1/redirects": ok({ redirects: REDIRECTS, next_cursor: null, folders }), "DELETE /api/v1/redirects": ok(undefined) });
  const box = mount("redirects", api);
  await settle();
  const froms = () => [...box.querySelectorAll(".row-title")].map((e) => e.textContent);
  assert.deepEqual(froms(), ["/category/*", "/old"]);
  await menuItem(box, 0, 1);
  document.querySelector(".confirm .btn.danger").click();
  await settle();
  assert.deepEqual(api.calls.at(-1), { method: "DELETE", path: "/api/v1/redirects?from=%2Fcategory%2F*", body: undefined });
  assert.deepEqual(froms(), ["/old"]);
});

test("redirects: a 51st folder rule says the site has the most it can have", async () => {
  const box = mount("redirects", redirectsApi(err("redirect.limit_reached", 409)));
  await settle();
  await addRedirect(box, "/over/*", "/");
  assert.equal(box.querySelector(".rd-add [role=alert]").textContent, en["admin.redirects.err_limit"]);
});

test("redirects: Add over a changed row edit keeps the edit and says so; an unchanged one gives way", async () => {
  const box = mount("redirects", redirectsApi(ok(undefined)));
  await settle();
  await menuItem(box, 0, 0);
  const add = document.querySelector("[data-act=add]");
  assert.equal(add.getAttribute("aria-expanded"), "false", "a row edit is not Add's form");
  document.querySelector("#rd-to").value = "/kept";
  add.click();
  assert.equal(document.querySelector("#rd-to")?.value, "/kept", "the edit survives");
  const msg = box.querySelector(".rd-add [role=alert]");
  assert.equal(msg.textContent, en["admin.redirects.finish_first"]);
  assert.equal(document.activeElement, msg);
  assert.equal(add.getAttribute("aria-expanded"), "false");
  document.querySelector("#rd-to").value = "/new";
  add.click();
  assert.equal(document.querySelector("#rd-from").value, "", "nothing changed: Add opens its own form");
  assert.equal(add.getAttribute("aria-expanded"), "true");
});
