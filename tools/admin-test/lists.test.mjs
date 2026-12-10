// The posts and pages lists (web/admin/src/lists.ts) driven through the real functions with a
// fake Api, in a stand-in DOM: filters, paging, the short pages "All" has to fill, failures,
// the URL, and the strip of drafts kept on this device.
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/" });
for (const k of ["document", "location", "history", "Node", "HTMLElement"]) {
  Object.defineProperty(globalThis, k, { value: win[k], configurable: true, writable: true });
}

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: { contents: `export * from ${JSON.stringify(src("lists.ts"))}; export { initI18n } from ${JSON.stringify(src("i18n.ts"))}; export * as drafts from ${JSON.stringify(src("editor/drafts.ts"))};`, resolveDir: root.pathname },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
});
const lists = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
// The search code's text area loads through a stand-in reader: keys show as themselves.
lists.initI18n({ lang: "en", langs: ["en"], site: "", nonce: "" }, { messages: {}, fallback: {} }, async () => ({ messages: {}, fallback: {} }));
// The same module instance the list reads its strip from (editor/drafts.ts holds the strip now).
const drafts = lists.drafts;

const wait = async () => {
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
};
const post = (id, status = "published", kind = "post") => ({
  id, kind, translation_group: id, lang: "en", slug: `p${id}`, status, trashed_from: null, published_at: 1, author_id: 1,
  title: `Post ${id}`, excerpt: "", word_count: 1, reading_minutes: 1, pinned: false, comments_enabled: true, cover_media_id: null,
  series_id: null, series_position: null, created_at: 1, updated_at: 1, version: 1, tags: [],
});
/** An Api whose `posts` answers from `pages` in order (a function gets the query); records queries. */
const fakeApi = (pages) => {
  const queries = [];
  return {
    queries,
    // The site's zone is read once (zone.ts): none stored here, so dates use the browser's.
    call: async () => ({ ok: true, value: { settings: {} } }),
    posts: async (q) => {
      queries.push(q);
      const n = queries.length - 1;
      const a = typeof pages === "function" ? pages(q, n) : pages[n];
      return a.ok === false ? a : { ok: true, value: a };
    },
  };
};
const page = (posts, next = null) => ({ posts, next_cursor: next });
const down = { ok: false, error: { code: "network", status: 0 } };
const newPost = () => document.createElement("a");

function mount(api, o = {}) {
  history.replaceState(null, "", o.url ?? "/admin/");
  document.body.replaceChildren();
  const find = document.createElement("div");
  const el = lists.postsList(api, { user: 1, newPost, drafts: async () => [], find, ...o });
  document.body.append(find, el);
  return el;
}
const titles = (el) => [...el.querySelectorAll(".rows .row .row-title")].map((x) => x.textContent);
// A filter key reads "<label> <count>": its label is the first text node.
const button = (el, text) => [...el.querySelectorAll("button")].find((b) => b.textContent === text || b.firstChild?.textContent === text);

test("All hides trashed rows and keeps asking until 20 are visible", async () => {
  // Each page of 20 holds 8 trashed rows: two pages give 24 visible, a third is not asked for.
  const mk = (from) => page(Array.from({ length: 20 }, (_, i) => post(from + i, i < 8 ? "trashed" : "draft")), `c${from}`);
  const api = fakeApi([mk(100), mk(200), mk(300)]);
  const el = mount(api);
  await wait();
  assert.equal(api.queries.length, 2);
  assert.equal(api.queries[0].status, undefined, "All asks without a status");
  assert.equal(api.queries[1].cursor, "c100");
  assert.equal(titles(el).length, 24);
  assert.ok(!el.textContent.includes("Post 100"), "trashed rows are not shown");
  assert.ok(button(el, "admin.list.more"), "more pages remain, so Load more shows");
});

test("All stops after 5 extra requests when every page is mostly trash", async () => {
  const api = fakeApi((_, n) => page([post(n * 10, "draft"), ...Array.from({ length: 19 }, (__, i) => post(n * 10 + i + 1, "trashed"))], `c${n}`));
  const el = mount(api);
  await wait();
  assert.equal(api.queries.length, 6);
  assert.equal(titles(el).length, 6);
  assert.ok(button(el, "admin.list.more"));
});

test("a filter asks for its status once and is kept in the URL", async () => {
  const api = fakeApi((q) => page([post(q.status === "draft" ? 7 : 1, q.status ?? "published")]));
  const el = mount(api);
  await wait();
  button(el, "admin.status.draft").click();
  await wait();
  assert.equal(api.queries.at(-1).status, "draft");
  assert.equal(api.queries.length, 2);
  assert.equal(location.search, "?status=draft");
  assert.equal(button(el, "admin.status.draft").getAttribute("aria-pressed"), "true");
  assert.equal(button(el, "admin.list.all").getAttribute("aria-pressed"), "false");
  assert.deepEqual(titles(el), ["Post 7"]);
  button(el, "admin.list.all").click();
  await wait();
  assert.equal(location.search, "");
  assert.equal(api.queries.at(-1).status, undefined);
});

test("?status= in the URL picks the filter on load; anything else is All", async () => {
  const api = fakeApi(() => page([post(1, "scheduled")]));
  const el = mount(api, { url: "/admin/?status=scheduled" });
  await wait();
  assert.equal(api.queries[0].status, "scheduled");
  assert.equal(button(el, "admin.status.scheduled").getAttribute("aria-pressed"), "true");
  assert.equal(lists.filterOf("?status=nope"), "all");
  assert.equal(lists.filterOf("?status=trashed&x=1"), "trashed");
  assert.equal(lists.filterOf(""), "all");
});

test("Load more is busy while it loads, appends, focuses the first new row and hides on the last page", async () => {
  let release;
  const held = new Promise((r) => (release = r));
  const api = fakeApi(async () => undefined);
  api.posts = async (q) => {
    api.queries.push(q);
    if (api.queries.length === 1) return { ok: true, value: page(Array.from({ length: 20 }, (_, i) => post(i + 1)), "next") };
    await held;
    return { ok: true, value: page([post(21), post(22)]) };
  };
  const el = mount(api);
  await wait();
  assert.equal(titles(el).length, 20);
  const more = button(el, "admin.list.more");
  more.click();
  await wait();
  assert.ok(more.disabled && more.getAttribute("aria-busy") === "true" && more.textContent === "admin.list.loading_more");
  release();
  await wait();
  assert.equal(api.queries[1].cursor, "next");
  assert.deepEqual(titles(el).slice(-3), ["Post 20", "Post 21", "Post 22"]);
  assert.equal(button(el, "admin.list.more"), undefined, "no next cursor: no button");
  assert.equal(document.activeElement?.querySelector(".row-title")?.textContent, "Post 21");
});

test("a failed Load more keeps the rows and offers a retry that appends", async () => {
  const api = fakeApi([page(Array.from({ length: 20 }, (_, i) => post(i + 1)), "next"), down, page([post(21)])]);
  const el = mount(api);
  await wait();
  button(el, "admin.list.more").click();
  await wait();
  assert.equal(titles(el).length, 20, "loaded rows stay");
  assert.ok(el.querySelector("[role=alert]"), "the plain error shows");
  button(el, "admin.state.retry").click();
  await wait();
  assert.equal(api.queries[2].cursor, "next");
  assert.equal(titles(el).length, 21);
  assert.equal(el.querySelector("[role=alert]"), null);
});

test("a failed first load shows the error with a retry, and empty shows the empty state", async () => {
  const api = fakeApi([down, page([])]);
  const el = mount(api);
  await wait();
  assert.ok(el.querySelector("[role=alert]"));
  button(el, "admin.state.retry").click();
  await wait();
  assert.ok(el.textContent.includes("admin.posts.empty"));
  const filtered = mount(fakeApi([page([])]), { url: "/admin/?status=scheduled" });
  await wait();
  assert.ok(filtered.textContent.includes("admin.list.empty_scheduled_hint"));
});

test("the strip shows at most 3 kept drafts, only with All, and links to the editor", async () => {
  const entries = [
    { key: "1:new-aaaaaaaaaaaaaaaa", title: "", savedAt: Date.now() - 60000, newId: "aaaaaaaaaaaaaaaa" },
    { key: "1:post-7", title: "Seven", savedAt: Date.now() - 3600000, post: 7 },
    { key: "1:post-8", title: "Eight", savedAt: Date.now() - 7200000, post: 8 },
    { key: "1:post-9", title: "Nine", savedAt: Date.now() - 9000000, post: 9 },
  ];
  const el = mount(fakeApi(() => page([post(1)])), { drafts: async () => entries });
  await wait();
  const strip = el.querySelector(".device");
  const rows = [...strip.querySelectorAll(".row")];
  assert.equal(rows.length, 3);
  assert.deepEqual(rows.map((r) => r.querySelector(".row-title").textContent), ["admin.posts.untitled", "Seven", "Eight"]);
  assert.deepEqual(rows.map((r) => r.getAttribute("href")), ["/admin/posts/new?draft=aaaaaaaaaaaaaaaa", "/admin/posts/7", "/admin/posts/8"]);
  assert.equal(strip.hidden, false);
  button(el, "admin.status.draft").click();
  await wait();
  assert.equal(strip.hidden, true, "only with the All filter");
  const none = mount(fakeApi(() => page([post(1)])));
  await wait();
  assert.equal(none.querySelector(".device").childElementCount, 0, "nothing drawn without drafts");
});

test("kept drafts: only this user's, only with something written, only keys the editor makes", () => {
  const d = (title, body = "") => ({ title, body, base: null, rev: 1, savedAt: 5 });
  assert.deepEqual(drafts.toEntry(1, "1:post-7", d("T")), { key: "1:post-7", title: "T", savedAt: 5, post: 7 });
  assert.deepEqual(drafts.toEntry(1, "1:new-abcdefghijkl", d("", "words")), { key: "1:new-abcdefghijkl", title: "", savedAt: 5, newId: "abcdefghijkl" });
  assert.equal(drafts.toEntry(1, "2:post-7", d("T")), undefined, "another user's");
  assert.equal(drafts.toEntry(1, "12:post-7", d("T")), undefined, "user 12 is not user 1");
  assert.equal(drafts.toEntry(1, "1:post-7", d(" ", "\n")), undefined, "nothing written");
  assert.equal(drafts.toEntry(1, "1:new-shot-a", d("T")), undefined, "not an id the editor makes");
  assert.equal(drafts.toEntry(1, "1:post-7", { title: 1 }), undefined, "not a draft");
  assert.deepEqual(drafts.toEntry(1, "1:post-7~abcdefgh12345678", d("T")), { key: "1:post-7~abcdefgh12345678", title: "T", savedAt: 5, post: 7 }, "a tab's side copy names its post");
  assert.equal(drafts.toEntry(1, "1:post-7~", d("T")), undefined, "not a side key the editor makes");
});

test("kept drafts: a post's draft and its side copies from other tabs are one row, the newest", () => {
  const e = (key, savedAt, more) => ({ key, title: key, savedAt, ...more });
  const out = drafts.onePerPost([
    e("1:post-7", 5, { post: 7 }),
    e("1:post-7~aaaaaaaaaaaaaaaa", 9, { post: 7 }),
    e("1:new-abcdefghijkl~bbbbbbbbbbbbbbbb", 3, { newId: "abcdefghijkl" }),
    e("1:post-8", 7, { post: 8 }),
  ]);
  assert.deepEqual(out.map((x) => x.key), ["1:post-7~aaaaaaaaaaaaaaaa", "1:post-8", "1:new-abcdefghijkl~bbbbbbbbbbbbbbbb"]);
});

test("pages: kind=page, no filters, no New page button", async () => {
  const api = fakeApi(() => page([post(4, "published", "page"), post(5, "trashed", "page")]));
  history.replaceState(null, "", "/admin/pages");
  document.body.replaceChildren(lists.pagesList(api, document.createElement("div")));
  await wait();
  assert.equal(api.queries[0].kind, "page");
  assert.equal(document.querySelector(".filters"), null);
  assert.deepEqual(titles(document.body), ["Post 4"]);
  const none = fakeApi(() => page([]));
  document.body.replaceChildren(lists.pagesList(none, document.createElement("div")));
  await wait();
  assert.ok(document.body.textContent.includes("admin.pages.empty"));
  assert.equal(document.querySelector("a.btn"), null);
});

test("ago: minutes, hours, days, then the date", () => {
  const now = Date.UTC(2026, 10, 28, 12);
  assert.equal(lists.ago(now - 5 * 60000, now), "5 minutes ago");
  assert.equal(lists.ago(now - 3 * 3600000, now), "3 hours ago");
  assert.equal(lists.ago(now - 2 * 86400000, now), "2 days ago");
  assert.match(lists.ago(now - 90 * 86400000, now), /2026/);
});

test("a boot prefetch serves the list's first request once, and only when it asked the same", async () => {
  const api = fakeApi((q) => page([post(q.status === "draft" ? 7 : 1, q.status ?? "published")]));
  lists.prefetch(api, "post", "?status=draft");
  assert.equal(api.queries.length, 1, "the prefetch asks at once");
  const el = mount(api, { url: "/admin/?status=draft" });
  await wait();
  assert.equal(api.queries.length, 1, "the list used the prefetched page");
  assert.deepEqual(titles(el), ["Post 7"]);
  // Used once: the next load asks again.
  button(el, "admin.status.draft").click();
  await wait();
  assert.equal(api.queries.length, 2);
  // A prefetch for another filter is not used for this one.
  lists.prefetch(api, "post", "");
  mount(api, { url: "/admin/?status=draft" });
  await wait();
  assert.equal(api.queries.length, 4);
  assert.equal(api.queries[3].status, "draft");
});

/** A fake Api for the Trashed filter: `restore` answers each POST (and can be held), requests are recorded. */
const trashApi = (rows, restore) => {
  const api = fakeApi(() => page(rows));
  api.calls = [];
  api.call = async (method, path) => {
    api.calls.push(`${method} ${path}`);
    return restore(path);
  };
  return api;
};
const restoreButtons = (el) => [...el.querySelectorAll(".rows button")].filter((b) => b.textContent === "admin.list.restore");

test("Trashed rows have Restore; one click sends one request, removes the row and confirms", async () => {
  let release;
  const held = new Promise((r) => (release = r));
  const api = trashApi([post(1, "trashed"), post(2, "trashed")], async () => (await held, { ok: true, value: post(1, "draft") }));
  const el = mount(api, { url: "/admin/?status=trashed" });
  await wait();
  assert.equal(restoreButtons(el).length, 2);
  assert.ok(!el.querySelector(".row button"), "the button is beside the row link, not inside it");
  const [first] = restoreButtons(el);
  first.click();
  first.click();
  await wait();
  assert.equal(first.disabled, true, "off while the request runs");
  release();
  await wait();
  assert.deepEqual(api.calls, ["POST /api/v1/posts/1/restore"]);
  assert.deepEqual(titles(el), ["Post 2"]);
  assert.ok(document.querySelector(".toast")?.textContent.includes("admin.editor.pub.restored"));
  restoreButtons(el)[0].click();
  await wait();
  assert.ok(el.textContent.includes("admin.list.empty_status"), "the last restore leaves the empty state");
});

test("only an owner is offered the first-run checklist: a writer's Posts list reads no settings for it", async () => {
  const calls = [];
  const api = fakeApi([page([post(1)])]);
  api.call = async (method, path) => (calls.push(`${method} ${path}`), { ok: true, value: { settings: {} } });
  const el = mount(api, { owner: false });
  await wait();
  assert.equal(el.querySelector(".onb"), null);
  assert.ok(!calls.includes("GET /api/v1/settings"), "no settings read for a writer");
  const seen = [];
  const oapi = fakeApi([{ ...page([post(1)]), counts: { draft: 1, scheduled: 0, published: 0, trashed: 0, cap: 1000 } }]);
  oapi.call = async (method, path) => (seen.push(`${method} ${path}`), { ok: true, value: { settings: {} } });
  const owner = mount(oapi, { owner: true });
  await wait();
  assert.ok(seen.includes("GET /api/v1/settings"), "the owner's card reads settings");
  assert.ok(owner.querySelector(".onb"), "an owner gets the card");
  const rowsBox = owner.querySelector(".rows").parentElement;
  assert.ok(rowsBox.contains(owner.querySelector(".onb")), "placed in the rows' own box, with them");
});

test("a Restore whose call throws gives the button back instead of leaving it busy", async () => {
  const quiet = console.error;
  console.error = () => {};
  try {
    document.querySelectorAll(".toast").forEach((x) => x.remove());
    const api = trashApi([post(1, "trashed")], async () => {
      throw new Error("boom");
    });
    const el = mount(api, { url: "/admin/?status=trashed" });
    await wait();
    const [first] = restoreButtons(el);
    first.click();
    await wait();
    assert.equal(first.disabled, false, "usable again");
    assert.equal(first.getAttribute("aria-busy"), null);
    assert.ok(document.querySelector(".toast")?.textContent.includes("admin.editor.pub.failed"), "and it says it failed");
  } finally {
    console.error = quiet;
  }
});

test("a Restore refused over the address says why, with a link to the post that has it; a reserved address says so", async () => {
  const quiet = console.error;
  console.error = () => {};
  try {
    for (const [error, text, linked] of [
      [{ code: "store.conflict", status: 409, field: "slug", post_id: 9 }, "admin.langs.restore_taken", "/admin/posts/9"],
      [{ code: "store.conflict", status: 409, field: "slug" }, "admin.langs.restore_taken", undefined],
      [{ code: "input.invalid", status: 400, field: "slug" }, "admin.langs.restore_reserved", undefined],
    ]) {
      document.querySelector(".toast")?.remove();
      const api = trashApi([post(1, "trashed")], async () => ({ ok: false, error }));
      const el = mount(api, { url: "/admin/?status=trashed" });
      await wait();
      restoreButtons(el)[0].click();
      await wait();
      await wait();
      const toast = document.querySelector(".toast");
      assert.equal(toast?.textContent.includes(text), true, `says ${text}`);
      assert.equal(toast?.textContent.includes("admin.editor.pub.failed"), false, "not the generic retry line");
      assert.equal(toast?.querySelector("a")?.getAttribute("href"), linked, "the link opens the post that has the address");
      if (linked) assert.equal(toast.querySelector("a").textContent, "admin.langs.restore_open", "the link says where it goes");
      assert.deepEqual(titles(el), ["Post 1"], "the row stays");
      assert.equal(restoreButtons(el)[0].disabled, false);
    }
  } finally {
    console.error = quiet;
  }
});

test("a Restore refused over the address still says something when the language chunk's text cannot load", async () => {
  const quiet = console.error;
  console.error = () => {};
  const keep = (l) => lists.initI18n({ lang: "en", langs: ["en"], site: "", nonce: "" }, { messages: {}, fallback: {} }, l);
  try {
    keep(async () => {
      throw new Error("offline");
    });
    document.querySelector(".toast")?.remove();
    const api = trashApi([post(1, "trashed")], async () => ({ ok: false, error: { code: "store.conflict", status: 409, field: "slug", post_id: 9 } }));
    const el = mount(api, { url: "/admin/?status=trashed" });
    await wait();
    restoreButtons(el)[0].click();
    await wait();
    await wait();
    assert.equal(document.querySelector(".toast")?.textContent.includes("admin.editor.pub.failed"), true, "the generic line");
    assert.equal(restoreButtons(el)[0].disabled, false);
  } finally {
    keep(async () => ({ messages: {}, fallback: {} }));
    console.error = quiet;
  }
});

test("a failed Restore keeps the row, enables the button again and says so", async () => {
  document.querySelector(".toast")?.remove();
  const errors = [];
  const orig = console.error;
  console.error = (...a) => errors.push(a.join(" "));
  try {
    const api = trashApi([post(1, "trashed")], async () => ({ ok: false, error: { code: "post.not_found", status: 404 } }));
    const el = mount(api, { url: "/admin/?status=trashed" });
    await wait();
    const b = restoreButtons(el)[0];
    b.click();
    await wait();
    assert.deepEqual(titles(el), ["Post 1"]);
    assert.equal(b.disabled, false);
    assert.ok(document.querySelector(".toast")?.textContent.includes("admin.editor.pub.failed"));
    assert.ok(errors.some((e) => e.includes("post.not_found") && e.includes("404")), "status and code are logged");
    document.querySelector(".toast")?.remove();
    api.call = async () => ({ ok: false, error: { code: "network", status: 0 } });
    b.click();
    await wait();
    assert.ok(document.querySelector(".toast")?.textContent.includes("admin.state.network_title"), "offline reads as elsewhere in the list");
    assert.deepEqual(titles(el), ["Post 1"]);
  } finally {
    console.error = orig;
  }
});

test("other filters have no Restore", async () => {
  const el = mount(fakeApi(() => page([post(1, "draft")])), { url: "/admin/?status=draft" });
  await wait();
  assert.equal(restoreButtons(el).length, 0);
});

test("filter keys show the first page's counts, capped ones as at least", async () => {
  const counts = { draft: 2, scheduled: 0, published: 1000, trashed: 1, cap: 1000 };
  const api = fakeApi(() => ({ ...page([post(1)]), counts }));
  const el = mount(api);
  await wait();
  const n = (key) => button(el, key).querySelector(".n").textContent;
  assert.equal(n("admin.status.draft"), "2");
  assert.equal(n("admin.status.scheduled"), "0");
  assert.equal(n("admin.status.published"), "admin.nav.at_least");
  assert.equal(n("admin.list.all"), "admin.nav.at_least", "All excludes trash and is capped when a part is");
});

test("?tag= narrows the list, shows a chip at the end of the row, and its remove key clears only the tag", async () => {
  const api = fakeApi(() => page([post(1)]));
  const el = mount(api, { url: "/admin/?status=draft&tag=7" });
  await wait();
  assert.deepEqual(api.queries[0], { kind: "post", limit: 20, status: "draft", tag: 7 });
  const row = el.querySelector(".tagrow");
  assert.ok(row.lastElementChild.classList.contains("tag"), "the chip comes last: its late name moves nothing");
  assert.ok(row.querySelector(".tagfind"), "the tag field is in the same row");
  row.querySelector(".tag button").click();
  await wait();
  assert.equal(location.search, "?status=draft");
  assert.deepEqual(api.queries.at(-1), { kind: "post", limit: 20, status: "draft" });
  assert.equal(el.querySelector(".tagrow .tag"), null);
  assert.ok(el.querySelector(".tagrow .tagfind"), "the field stays");
});


// --- one row per translation group, with language chips ---

const grouped = (id, langs, o = {}) => ({ ...post(id), lang: langs[0][0], langs: langs.map(([lang, status], i) => ({ id: id + i, lang, status })), ...o });

test("a row is a group: its chips link to each version, name the status, and sit beside the row link", async () => {
  const el = mount(fakeApi([page([grouped(10, [["vi", "published"], ["en", "draft"], ["fr", "scheduled"]])])]));
  await wait();
  const grp = el.querySelector(".row-grp");
  assert.ok(grp, "the row is a group wrapper");
  assert.ok(!grp.querySelector(".row a"), "no link inside the row link");
  const chips = [...grp.querySelectorAll(".row-lc .lc")];
  assert.deepEqual(chips.map((c) => c.getAttribute("lang")), ["vi", "en", "fr"]);
  assert.deepEqual(chips.map((c) => c.getAttribute("href")), ["/admin/posts/10", "/admin/posts/11", "/admin/posts/12"]);
  assert.ok(chips[0].classList.contains("own") && !chips[1].classList.contains("own"), "the shown version is highlighted");
  assert.deepEqual(chips.map((c) => c.querySelector(".vdot")?.className.replace("vdot ", "") ?? "none"), ["none", "draft", "scheduled"], "a dot only for what is not live");
  assert.ok(chips[1].querySelector(".sr").textContent.includes("admin.langs.chip"), "the status is also text");
  assert.equal(grp.querySelector(".row-lc").getAttribute("role"), "group");
});

test("past four languages the rest sit behind +N, a list of links", async () => {
  const langs = ["vi", "en", "fr", "de", "ja", "pt-br", "zh-hant"].map((l) => [l, "draft"]);
  const el = mount(fakeApi([page([grouped(20, langs)])]));
  await wait();
  const lc = el.querySelector(".row-lc");
  assert.deepEqual([...lc.querySelectorAll("a.lc")].map((c) => c.getAttribute("lang")), ["vi", "en", "fr", "de"]);
  const more = lc.querySelector("button.lc.more");
  assert.equal(more.textContent, "admin.langs.n", "the count is a locale key with {n}");
  // WCAG 2.5.3 (axe label-content-name-mismatch): the spoken name starts with the visible "+N",
  // in every locale (the name's text begins with the count key's text).
  assert.equal(more.getAttribute("aria-label"), "admin.langs.more_names");
  for (const f of readdirSync(new URL("../../locales/", import.meta.url)).filter((x) => x.endsWith(".toml"))) {
    const toml = readFileSync(new URL(`../../locales/${f}`, import.meta.url), "utf8");
    const langs = toml.slice(toml.indexOf("[admin.langs]"));
    const val = (k) => new RegExp(`^${k} = "(.*)"$`, "m").exec(langs)?.[1];
    assert.ok(val("more_names").startsWith(`${val("n")} `), `${f}: more_names starts with n`);
  }
  more.click();
  const items = [...document.querySelectorAll(".pop a.lc-item")];
  assert.deepEqual(items.map((a) => a.getAttribute("href")), ["/admin/posts/24", "/admin/posts/25", "/admin/posts/26"]);
});

test("a row without langs still shows its own language as a chip", async () => {
  const el = mount(fakeApi([page([post(30)])]));
  await wait();
  const chips = [...el.querySelectorAll(".row-lc .lc")];
  assert.equal(chips.length, 1);
  assert.equal(chips[0].textContent.startsWith("en"), true);
});

// Search: the header field, kept in ?q=, sent as `q` with the other filters.
const field = () => document.getElementById("list-q");
const clearKey = () => document.querySelector(".q-box .ib");
// Typing wakes the field first (its code loads on first focus), then sets the text.
const type = async (text, o = {}) => {
  field().dispatchEvent(new win.FocusEvent("focusin", { bubbles: true }));
  await wait();
  field().value = text;
  field().dispatchEvent(new win.InputEvent("input", { isComposing: o.composing ?? false }));
};
const debounce = () => new Promise((r) => setTimeout(r, 350));

test("?q= on load fills the field, asks with q and the status filter, and hides the kept drafts", async () => {
  const api = fakeApi(() => page([post(3, "draft")]));
  const kept = [{ key: "k", user: 1, title: "Kept", savedAt: 1, post: 9 }];
  const el = mount(api, { url: "/admin/?status=draft&q=%20plum%20jam%20", drafts: async () => kept });
  await wait();
  assert.equal(field().value, "plum jam", "trimmed");
  assert.equal(field().getAttribute("aria-label"), "admin.list.search", "a label for screen readers");
  assert.deepEqual(api.queries[0], { kind: "post", limit: 20, status: "draft", q: "plum jam" });
  assert.ok(!el.querySelector(".device:not([hidden])") && !el.textContent.includes("admin.list.device_title"), "no kept drafts while searching");
  assert.equal(clearKey().hidden, false);
  assert.equal(lists.searchOf(`?q=${"x".repeat(150)}`).length, 100, "capped like the API");
});

test("typing asks once it pauses and keeps the text in the URL without a new history entry", async () => {
  const api = fakeApi(() => page([post(1)]));
  mount(api, { url: "/admin/?status=published" });
  await wait();
  const depth = history.length;
  assert.equal(clearKey(), null, "the clear key comes with the search code");
  field().dispatchEvent(new win.FocusEvent("focusin", { bubbles: true }));
  await wait();
  assert.equal(clearKey().hidden, true, "no clear key while empty");
  await type("p");
  await type("pl");
  await type(" plum ");
  assert.equal(api.queries.length, 1, "nothing asked while typing");
  await debounce();
  await wait();
  assert.equal(api.queries.length, 2, "one request for the paused text");
  assert.deepEqual(api.queries[1], { kind: "post", limit: 20, status: "published", q: "plum" });
  assert.equal(location.search, "?status=published&q=plum");
  assert.equal(history.length, depth, "typing replaces the entry");
  assert.equal(clearKey().hidden, false);
  // Enter with the same text asks nothing new.
  field().dispatchEvent(new win.KeyboardEvent("keydown", { key: "Enter" }));
  await wait();
  assert.equal(api.queries.length, 2);
});

test("a status filter keeps the search; the search keeps the status filter", async () => {
  const api = fakeApi(() => page([post(1, "draft")]));
  const el = mount(api, { url: "/admin/?q=plum" });
  await wait();
  button(el, "admin.status.draft").click();
  await wait();
  assert.equal(location.search, "?q=plum&status=draft");
  assert.deepEqual(api.queries.at(-1), { kind: "post", limit: 20, status: "draft", q: "plum" });
  assert.equal(field().value, "plum");
});

test("no match shows its own empty state; Clear empties the field, the URL and the search", async () => {
  const api = fakeApi((q) => page(q.q ? [] : [post(1)]));
  const el = mount(api, { url: "/admin/?q=walrus" });
  await wait();
  assert.ok(el.textContent.includes("admin.find.list_no_match"), "says nothing matched");
  assert.ok(!el.textContent.includes("admin.posts.empty"), "not the empty-blog state");
  const depth = history.length;
  button(el, "admin.find.clear").click();
  await wait();
  assert.equal(location.search, "", "q left the URL");
  assert.equal(history.length, depth + 1, "Clear is a step Back can undo");
  assert.equal(field().value, "");
  assert.equal(document.activeElement, field(), "focus back in the field");
  assert.equal(api.queries.at(-1).q, undefined);
  assert.deepEqual(titles(el), ["Post 1"]);
});

test("a failed search shows the error with a retry that asks the same search", async () => {
  let n = 0;
  const api = fakeApi(() => (n++ === 0 ? down : page([post(2)])));
  const el = mount(api, { url: "/admin/?q=plum" });
  await wait();
  assert.ok(el.textContent.includes("admin.state.network_title"), "offline says so");
  button(el, "admin.state.retry").click();
  await wait();
  assert.equal(api.queries[1].q, "plum");
  assert.deepEqual(titles(el), ["Post 2"]);
});

test("Escape and the clear key empty a typed search; / focuses the field outside other fields", async () => {
  const api = fakeApi(() => page([post(1)]));
  mount(api, { url: "/admin/?q=plum" });
  await wait();
  field().dispatchEvent(new win.KeyboardEvent("keydown", { key: "Escape", cancelable: true }));
  await wait();
  assert.equal(location.search, "");
  assert.equal(field().value, "");
  document.body.focus();
  const slash = new win.KeyboardEvent("keydown", { key: "/", bubbles: true, cancelable: true });
  document.body.dispatchEvent(slash);
  assert.equal(document.activeElement, field());
  assert.ok(slash.defaultPrevented, "the slash is not typed");
  // Typed in a field, `/` is text.
  const other = document.createElement("textarea");
  document.body.append(other);
  other.focus();
  const typed = new win.KeyboardEvent("keydown", { key: "/", bubbles: true, cancelable: true });
  other.dispatchEvent(typed);
  assert.equal(document.activeElement, other);
  assert.ok(!typed.defaultPrevented);
});

test("pages search: ?q= asks kind=page with q, and no match says pages", async () => {
  const api = fakeApi(() => page([]));
  history.replaceState(null, "", "/admin/pages?q=about");
  const find = document.createElement("div");
  document.body.replaceChildren(find, lists.pagesList(api, find));
  await wait();
  assert.deepEqual(api.queries[0], { kind: "page", limit: 20, q: "about" });
  assert.ok(document.body.textContent.includes("admin.find.pages_no_match"));
  await type("contact");
  await debounce();
  await wait();
  assert.equal(location.pathname + location.search, "/admin/pages?q=contact");
  assert.equal(api.queries.at(-1).q, "contact");
});

test("a boot prefetch with ?q= serves a list that asks the same search", async () => {
  const api = fakeApi(() => page([post(5)]));
  lists.prefetch(api, "post", "?q=plum");
  mount(api, { url: "/admin/?q=plum" });
  await wait();
  assert.equal(api.queries.length, 1, "the list used the prefetched page");
  assert.equal(api.queries[0].q, "plum");
});

test("during IME composition (Telex) Enter and Escape belong to the input method", async () => {
  const api = fakeApi(() => page([post(1)]));
  mount(api, { url: "/admin/?q=plum" });
  await wait();
  const depth = history.length;
  field().value = "plum vie";
  for (const init of [{ key: "Enter", isComposing: true }, { key: "Escape", isComposing: true }, { key: "Enter", keyCode: 229 }, { key: "Escape", keyCode: 229 }]) {
    const e = new win.KeyboardEvent("keydown", { ...init, cancelable: true });
    field().dispatchEvent(e);
    assert.ok(!e.defaultPrevented, `${init.key} left to the IME`);
  }
  await wait();
  assert.equal(field().value, "plum vie", "Escape did not clear the half-typed word");
  assert.equal(api.queries.length, 1, "Enter did not search the half-typed word");
  assert.equal(history.length, depth, "no history entry");
  assert.equal(location.search, "?q=plum");
});

test("typing searches from three characters; one or two are searched on Enter only", async () => {
  const api = fakeApi(() => page([post(1)]));
  mount(api);
  await wait();
  await type("p");
  await debounce();
  await wait();
  assert.equal(api.queries.length, 1, "one letter is not sent while typing");
  assert.equal(location.search, "");
  await type("\u0111\u00e0");
  await debounce();
  await wait();
  assert.equal(api.queries.length, 1, "two accented letters neither");
  field().dispatchEvent(new win.KeyboardEvent("keydown", { key: "Enter", cancelable: true }));
  await wait();
  assert.equal(api.queries.at(-1).q, "\u0111\u00e0", "Enter sends them");
  await type("\u0111\u00e0 l");
  await debounce();
  await wait();
  assert.equal(api.queries.at(-1).q, "\u0111\u00e0 l", "three characters are sent while typing");
  await type("");
  await debounce();
  await wait();
  assert.equal(api.queries.at(-1).q, undefined, "emptying the field shows the whole list");
  assert.equal(location.search, "");
});

test("typing back under three characters shows the whole list again, as clearing does", async () => {
  const api = fakeApi((q) => page(q.q ? [post(7)] : [post(1), post(2)]));
  const el = mount(api);
  await wait();
  await type("abc");
  await debounce();
  await wait();
  assert.equal(api.queries.at(-1).q, "abc");
  assert.deepEqual(titles(el), ["Post 7"]);
  assert.equal(location.search, "?q=abc");
  await type("ab");
  await debounce();
  await wait();
  assert.equal(api.queries.at(-1).q, undefined, "the list is not left on abc while the box says ab");
  assert.deepEqual(titles(el), ["Post 1", "Post 2"]);
  assert.equal(location.search, "");
  assert.equal(field().value, "ab", "the box keeps what was typed");
  field().dispatchEvent(new win.KeyboardEvent("keydown", { key: "Enter", cancelable: true }));
  await wait();
  assert.equal(api.queries.at(-1).q, "ab", "Enter still searches two letters");
});

test("nothing is asked mid-composition; the composition's end asks once", async () => {
  const api = fakeApi(() => page([post(1)]));
  mount(api);
  await wait();
  await type("\u306b\u307b\u3093", { composing: true });
  await debounce();
  await wait();
  assert.equal(api.queries.length, 1, "half-chosen text is not sent");
  await type("\u65e5\u672c\u8a9e", { composing: true });
  await debounce();
  await wait();
  assert.equal(api.queries.length, 1, "still composing");
  field().dispatchEvent(new win.Event("compositionend"));
  await debounce();
  await wait();
  assert.equal(api.queries.length, 2);
  assert.equal(api.queries.at(-1).q, "\u65e5\u672c\u8a9e", "the chosen text is sent");
});

test("the search code is not loaded until the field is used", async () => {
  const api = fakeApi(() => page([post(1)]));
  mount(api);
  await wait();
  assert.ok(field(), "the box is there");
  field().value = "plum";
  field().dispatchEvent(new win.InputEvent("input"));
  await debounce();
  await wait();
  assert.equal(api.queries.length, 1, "no listener before the first focus");
  field().focus();
  field().dispatchEvent(new win.FocusEvent("focusin", { bubbles: true }));
  await wait();
  await debounce();
  await wait();
  assert.equal(api.queries.at(-1).q, "plum", "text typed while the code loaded is searched once it is here");
});

test("a superseded search's late answer or error never draws over the newer one", async () => {
  const gates = [];
  const api = {
    queries: [],
    posts: (q) => {
      api.queries.push(q);
      return new Promise((r) => gates.push(r));
    },
  };
  const el = mount(api, { url: "/admin/?q=old" });
  await wait();
  await type("new");
  await debounce();
  await wait();
  assert.deepEqual(api.queries.map((q) => q.q), ["old", "new"]);
  gates[1]({ ok: true, value: page([post(2)]) });
  await wait();
  assert.deepEqual(titles(el), ["Post 2"]);
  gates[0](down);
  await wait();
  assert.deepEqual(titles(el), ["Post 2"], "the old search's error is dropped");
  assert.ok(!el.textContent.includes("admin.state.network_title"));
  // A late success of an older search is dropped too.
  await type("newer");
  await debounce();
  await wait();
  await type("newest");
  await debounce();
  await wait();
  gates[3]({ ok: true, value: page([post(4)]) });
  await wait();
  gates[2]({ ok: true, value: page([post(3)]) });
  await wait();
  assert.deepEqual(titles(el), ["Post 4"]);
});

test("a search says how many posts match in a polite live region; none is only heard", async () => {
  const api = fakeApi((q) => (q.q === "many" ? page([post(1), post(2)], "c1") : q.q === "two" ? page([post(1), post(2)]) : page(q.q ? [] : [post(1)])));
  const el = mount(api, { url: "/admin/?q=two" });
  await wait();
  const line = el.querySelector(".q-count");
  assert.equal(line.getAttribute("role"), "status");
  assert.equal(line.getAttribute("aria-live"), "polite");
  assert.equal(line.hidden, false);
  assert.equal(line.textContent, "admin.find.list_matches", "the plural message, two rows");
  assert.ok(!line.classList.contains("sr"));
  await type("many");
  await debounce();
  await wait();
  assert.equal(line.textContent, "admin.find.list_matches_more", "more remain past Load more");
  await type("walrus");
  await debounce();
  await wait();
  assert.equal(line.textContent, "admin.find.list_no_match", "heard");
  assert.ok(line.classList.contains("sr"), "not shown twice beside the empty state");
  await type("");
  await debounce();
  await wait();
  assert.equal(line.hidden, true, "no line without a search");
});

test("phones: a search key opens the field across the header; Escape closes it and focus returns", async () => {
  const before = globalThis.matchMedia;
  globalThis.matchMedia = () => ({ matches: true, addEventListener() {} });
  try {
    const api = fakeApi(() => page([post(1)]));
    history.replaceState(null, "", "/admin/");
    const head = document.createElement("header");
    head.className = "head";
    const find = document.createElement("div");
    head.append(document.createElement("h1"), find);
    document.body.replaceChildren(head, lists.postsList(api, { user: 1, newPost, drafts: async () => [], find }));
    await wait();
    const key = document.querySelector(".q-toggle");
    assert.equal(key.getAttribute("aria-label"), "admin.list.search");
    assert.ok(!head.classList.contains("q-open"));
    key.click();
    await wait();
    assert.ok(head.classList.contains("q-open"));
    assert.equal(key.getAttribute("aria-expanded"), "true");
    assert.equal(document.activeElement, field());
    field().dispatchEvent(new win.KeyboardEvent("keydown", { key: "Escape", cancelable: true }));
    assert.ok(!head.classList.contains("q-open"), "Escape on an empty field closes it");
    assert.equal(document.activeElement, key, "focus back on the key");
    // A search in the address opens it; Clear closes it.
    history.replaceState(null, "", "/admin/?q=plum");
    const find2 = document.createElement("div");
    head.replaceChildren(document.createElement("h1"), find2);
    document.body.replaceChildren(head, lists.postsList(api, { user: 1, newPost, drafts: async () => [], find: find2 }));
    await wait();
    assert.ok(head.classList.contains("q-open"));
    clearKey().click();
    await wait();
    assert.ok(!head.classList.contains("q-open"));
    assert.equal(location.search, "");
    assert.equal(document.activeElement, document.querySelector(".q-toggle"));
  } finally {
    globalThis.matchMedia = before;
  }
});

test("the +N key's spoken name carries the real count, in the English text", async () => {
  const en = { "admin.langs.n": "+{n}", "admin.langs.more_names": "+{n} other languages: {names}" };
  lists.initI18n({ lang: "en", langs: ["en"], site: "", nonce: "" }, { messages: en, fallback: en }, async () => ({ messages: en, fallback: en }));
  try {
    const langs = ["vi", "en", "fr", "de", "ja", "pt-br", "zh-hant"].map((l) => [l, "draft"]);
    const el = mount(fakeApi([page([grouped(40, langs)])]));
    await wait();
    const more = el.querySelector(".row-lc button.lc.more");
    // Four chips on a wide screen, two on a phone (an earlier test may leave the phone query on).
    const rest = langs.length - el.querySelectorAll(".row-lc a.lc").length;
    assert.ok(rest >= 3, `${rest} behind +N`);
    assert.equal(more.textContent, `+${rest}`);
    const name = more.getAttribute("aria-label");
    assert.ok(name.startsWith(`+${rest} other languages: `), name);
    assert.ok(!name.includes("{n}") && !name.includes("{names}"), name);
  } finally {
    lists.initI18n({ lang: "en", langs: ["en"], site: "", nonce: "" }, { messages: {}, fallback: {} }, async () => ({ messages: {}, fallback: {} }));
  }
});

test("the open phone search hides the page title only below 600px: a resize past it, or a search in the address on a wide screen, keeps the title shown", () => {
  const css = readFileSync(new URL("web/admin/css/components.css", root), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  // Each top-level rule with the media query it sits in ("" at the top level).
  const rules = [];
  for (let i = 0, depth = 0, start = 0, media = ""; i < css.length; i++) {
    if (css[i] === "{") {
      const head = css.slice(start, i).trim();
      if (depth === 0 && head.startsWith("@media")) media = head;
      else rules.push({ media: depth === 0 ? "" : media, sel: head });
      depth++;
      start = i + 1;
    } else if (css[i] === "}") {
      depth--;
      if (depth === 0) media = "";
      start = i + 1;
    } else if (css[i] === ";" && depth === 0) start = i + 1;
  }
  const hiders = rules.filter((r) => r.sel.split(",").some((s) => /\.q-open\b/.test(s) && /\bh1\b/.test(s) && !/:not\([^)]*h1/.test(s)));
  assert.ok(hiders.length > 0, "the rule that hides the title while the phone search is open still exists");
  for (const r of hiders) assert.equal(r.media, "@media (max-width: 599px)", `"${r.sel}" must sit in the phone query, or the title stays hidden once the screen is wider`);
});
