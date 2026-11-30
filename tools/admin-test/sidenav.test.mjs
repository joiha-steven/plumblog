// The sidebar's counts and tags (web/admin/src/sidenav.ts) with a fake Api in a stand-in DOM:
// when it asks the server again (once per burst of writes, never for autosave or a failed
// write, again when a write lands mid-request), tags Try again, the All tags popover's
// paging and error, and a tag filter whose tag does not exist.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/" });
for (const k of ["document", "location", "history", "Node", "HTMLElement", "requestAnimationFrame"]) {
  Object.defineProperty(globalThis, k, { value: win[k], configurable: true, writable: true });
}
// Wide: the sidebar shows its sub-items and tags.
globalThis.matchMedia = () => ({ matches: true, addEventListener() {} });
globalThis.addEventListener ??= () => {};
// The popover places itself against the window.
globalThis.window = win;
globalThis.innerHeight = 900;

const root = new URL("../../", import.meta.url);
const out = await build({ entryPoints: [new URL("web/admin/src/sidenav.ts", root).pathname], bundle: true, write: false, format: "esm", logLevel: "silent" });
let fresh = 0;
/** A new copy of the module: its state (counts, tags, timers) is per page load. */
const load = () => import(`data:text/javascript;base64,${Buffer.from(`${out.outputFiles[0].text}\n// ${fresh++}`).toString("base64")}`);

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const DEBOUNCE = 450;
const counts = (draft) => ({ draft, scheduled: 0, published: 1, trashed: 0, cap: 1000 });
const top = (tags, more = false) => ({ tags: tags.map(([id, name, posts]) => ({ id, slug: `t${id}`, name, posts, capped: false })), more });

/** An Api recording calls; `answers` maps a call to its result (function or value). */
function fakeApi(answers = {}) {
  const calls = [];
  const answer = async (key, ...args) => {
    calls.push(key);
    const a = answers[key];
    return typeof a === "function" ? a(...args) : (a ?? { ok: true, value: undefined });
  };
  return {
    calls,
    count: (key) => calls.filter((c) => c === key).length,
    posts: (q) => answer("posts", q),
    createPost: (input) => answer("createPost", input),
    updatePost: (id, input) => answer("updatePost", id, input),
    call: (method, path, body) => answer(`${method} ${path.replace(/\?.*/, "")}`, path, body),
  };
}
const okCounts = (draft) => async () => ({ ok: true, value: { posts: [], next_cursor: null, counts: counts(draft) } });
const okTop = (tags, more) => async () => ({ ok: true, value: top(tags, more) });

function mountSide(m) {
  document.body.replaceChildren();
  const { subs, tags } = m.sideNav(false);
  const nav = document.createElement("div");
  nav.className = "nav";
  nav.append(document.createElement("a"), subs);
  document.body.append(nav, tags);
  return { subs, tags };
}
const subText = (subs) => [...subs.querySelectorAll("a.sub")].map((a) => a.textContent);

test("a burst of writes refetches once; autosave and failed writes do not", async () => {
  const m = await load();
  let draft = 3;
  const fake = fakeApi({
    posts: async () => okCounts(draft)(),
    "GET /api/v1/tags/top": okTop([[1, "A", 2]]),
    updatePost: async (_id, input) => (input.title === "fail" ? { ok: false, error: { code: "network", status: 0 } } : { ok: true, value: {} }),
  });
  const api = m.watch(fake);
  const { subs } = mountSide(m);
  await sleep(10);
  assert.equal(fake.count("posts"), 1, "one counts request per page load");
  assert.equal(fake.count("GET /api/v1/tags/top"), 1);
  assert.ok(subText(subs)[0].endsWith("3"));

  // Autosave: text only.
  await api.updatePost(1, { expected_version: 1, title: "t", markdown: "m" });
  // A failed publish.
  await api.updatePost(1, { expected_version: 1, title: "fail", status: "published" });
  await sleep(DEBOUNCE);
  assert.equal(fake.count("posts"), 1, "no refetch after autosave or a failed write");

  // Publish, trash and restore in quick succession: one refetch.
  draft = 5;
  await api.updatePost(1, { expected_version: 1, status: "published" });
  await api.call("POST", "/api/v1/posts/1/trash");
  await api.call("POST", "/api/v1/posts/1/restore");
  await sleep(DEBOUNCE);
  assert.equal(fake.count("posts"), 2, "one refetch for the burst");
  assert.equal(fake.count("GET /api/v1/tags/top"), 2);
  assert.ok(subText(subs)[0].endsWith("5"));
});

test("a write that lands while counts are being fetched asks again, and the last answer wins", async () => {
  const m = await load();
  let n = 0;
  let release;
  const fake = fakeApi({
    posts: async () => {
      n++;
      // The first answer is held until after the write; it reflects the state before it.
      if (n === 1) await new Promise((r) => (release = r));
      return okCounts(n === 1 ? 1 : 9)();
    },
    "GET /api/v1/tags/top": okTop([]),
  });
  const api = m.watch(fake);
  const { subs } = mountSide(m);
  await sleep(10);
  await api.createPost({ title: "x" });
  await sleep(DEBOUNCE);
  assert.equal(fake.count("posts"), 1, "still out: no second request on top of it");
  release();
  await sleep(10);
  assert.equal(fake.count("posts"), 2, "asked again once the first answer came");
  assert.ok(subText(subs)[0].endsWith("9"), subText(subs)[0]);
});

test("tags that fail say so with Try again, which loads them", async () => {
  const m = await load();
  let fail = true;
  const fake = fakeApi({
    posts: okCounts(1),
    "GET /api/v1/tags/top": async () => (fail ? { ok: false, error: { code: "internal", status: 500 } } : okTop([[1, "Tea", 4]])()),
  });
  m.watch(fake);
  const { subs, tags } = mountSide(m);
  await sleep(10);
  assert.ok(subText(subs)[0].endsWith("1"), "counts still show");
  assert.ok(tags.textContent.includes("admin.nav.tags_failed"));
  fail = false;
  tags.querySelector("button").click();
  await sleep(DEBOUNCE);
  assert.equal(tags.querySelector(".side-tags a .count").textContent, "4");
  assert.ok(!tags.textContent.includes("admin.nav.tags_failed"));
});

test("All tags pages by cursor, and a failed page offers Try again that appends", async () => {
  const m = await load();
  let page2fails = true;
  const fake = fakeApi({
    posts: okCounts(1),
    "GET /api/v1/tags/top": okTop([[1, "A", 2]], true),
    "GET /api/v1/tags": async (path) => {
      const cursor = new URL(path, "http://x").searchParams.get("cursor");
      if (!cursor) return { ok: true, value: { tags: [{ id: 1, slug: "a", name: "A" }, { id: 2, slug: "b", name: "B" }], next_cursor: "Yg" } };
      if (page2fails) return { ok: false, error: { code: "network", status: 0 } };
      return { ok: true, value: { tags: [{ id: 3, slug: "c", name: "C" }], next_cursor: null } };
    },
  });
  m.watch(fake);
  const { tags } = mountSide(m);
  await sleep(10);
  tags.querySelector(".side-tags button").click();
  await sleep(10);
  const pop = document.querySelector(".pop-tags");
  assert.ok(pop, "the popover opens once the first page is in");
  assert.equal(pop.querySelectorAll(".menu-item").length, 2);
  pop.querySelector(".menu-pad button").click();
  await sleep(10);
  assert.equal(pop.querySelector("[role=alert]").textContent, "admin.state.network_title");
  assert.equal(pop.querySelectorAll(".menu-item").length, 2, "the loaded tags stay");
  page2fails = false;
  pop.querySelector(".menu-pad button").click();
  await sleep(10);
  assert.equal(pop.querySelectorAll(".menu-item").length, 3);
  assert.equal(pop.querySelector(".menu-pad button"), null, "last page: no Load more");
  assert.ok(pop.querySelectorAll(".menu-item")[2].getAttribute("href").endsWith("?tag=3"));
});

test("All tags: a stale cursor's 400 reloads from the first page, with no error left", async () => {
  const m = await load();
  const asked = [];
  let deployed = false;
  const fake = fakeApi({
    posts: okCounts(1),
    "GET /api/v1/tags/top": okTop([[1, "A", 2]], true),
    "GET /api/v1/tags": async (path) => {
      const cursor = new URL(path, "http://x").searchParams.get("cursor");
      asked.push(cursor);
      // After the deploy, the old cursor is refused and the first page is in a new order.
      if (cursor === "old") return { ok: false, error: { code: "input.invalid", status: 400, field: "cursor" } };
      if (!cursor && deployed) return { ok: true, value: { tags: [{ id: 2, slug: "b", name: "B" }, { id: 1, slug: "a", name: "A" }, { id: 3, slug: "c", name: "C" }], next_cursor: null } };
      return { ok: true, value: { tags: [{ id: 1, slug: "a", name: "A" }, { id: 2, slug: "b", name: "B" }], next_cursor: "old" } };
    },
  });
  m.watch(fake);
  const { tags } = mountSide(m);
  await sleep(10);
  tags.querySelector(".side-tags button").click();
  await sleep(10);
  const pop = document.querySelector(".pop-tags");
  assert.equal(pop.querySelectorAll(".menu-item").length, 2);
  deployed = true;
  pop.querySelector(".menu-pad button").click();
  await sleep(10);
  assert.deepEqual(asked, [null, "old", null], "the refused cursor is followed by the first page, once");
  assert.equal(pop.querySelector("[role=alert]"), null, "no error left showing");
  assert.deepEqual(
    [...pop.querySelectorAll(".menu-item")].map((a) => a.getAttribute("href").split("?tag=")[1]),
    ["2", "1", "3"],
    "the list is the new first page, not the old rows plus it",
  );
  assert.equal(pop.querySelector(".menu-pad button"), null, "last page: no Load more");
});

test("a tag filter whose tag is gone shows no chip", async () => {
  const m = await load();
  const fake = fakeApi({ "GET /api/v1/tags/7": { ok: false, error: { code: "store.not_found", status: 404 } }, "GET /api/v1/tags/8": { ok: true, value: { id: 8, slug: "t", name: "Tea" } } });
  m.watch(fake);
  const row = document.createElement("div");
  document.body.replaceChildren(row);
  row.append(m.tagChip(7, () => {}), m.tagChip(8, () => {}));
  assert.equal(row.querySelectorAll(".tag.is-pending").length, 2, "hidden until named");
  await sleep(10);
  assert.equal(row.querySelectorAll(".tag").length, 1, "the unknown tag's chip is gone");
  assert.equal(row.querySelector(".tag").className, "tag");
  assert.equal(row.querySelector(".tag span").textContent, "admin.nav.tag_name");
});

test("each sub-item and tag reads as one phrase with its count", async () => {
  const m = await load();
  const fake = fakeApi({ posts: okCounts(13), "GET /api/v1/tags/top": okTop([[1, "Tea", 4]]) });
  m.watch(fake);
  const { subs, tags } = mountSide(m);
  await sleep(10);
  // The label and count are separate boxes; a hidden separator keeps them two words.
  assert.match(subs.querySelector("a.sub").textContent, /^admin\.status\.draft\s+13$/);
  assert.match(tags.querySelector(".side-tags a").textContent, /^admin\.nav\.tag_name\s+4$/);
});
