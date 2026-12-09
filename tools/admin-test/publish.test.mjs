// The publish flow (web/admin/src/editor/publish.ts) through the real modules with a fake Api,
// a Map behind IndexedDB and a stand-in DOM: the button label per status, one update per
// publish with the right fields, a past time refused before sending, unpublish, trash, the
// version and slug conflicts, and a new post published after a single create.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/posts/new?draft=abcdefghijkl" });
for (const k of ["document", "location", "history", "Node", "HTMLElement", "addEventListener", "removeEventListener", "ResizeObserver", "MutationObserver", "getComputedStyle"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}

Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });

// UI text from locales/en.toml, as "section.key".
const en = {};
{
  let section = "";
  for (const line of readFileSync(new URL("../../locales/en.toml", import.meta.url), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) en[`${section}.${kv[1]}`] = kv[2];
  }
}
const tx = (k) => {
  assert.ok(en[k], `locale key ${k}`);
  return en[k];
};

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export * from ${JSON.stringify(src("editor/publish.ts"))};
      export * from ${JSON.stringify(src("editor/pub.ts"))};
      export { startSync } from ${JSON.stringify(src("editor/sync.ts"))};
      export { startState } from ${JSON.stringify(src("editor/start.ts"))};
      export { fieldSections, loadNames, newFieldsUi } from ${JSON.stringify(src("editor/fields.ts"))};
      export { setSiteZone, atMs, localValue as zoneLocalValue } from ${JSON.stringify(src("zone-clock.ts"))};
      export { loadExtra, toast } from ${JSON.stringify(src("ui.ts"))};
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
// The panel loads its own text area beside its chunk; here it is already in `en`.
await m.loadExtra(); // the toast with its Undo button lives in the lazy part
m.initI18n({ lang: "en", langs: ["en"], site: "", nonce: "" }, { messages: en, fallback: en }, async () => ({ messages: {}, fallback: {} }));

// A Map behind the slice of IndexedDB drafts.ts uses (as in sync.test.mjs).
const rows = new Map();
{
  const request = (fn) => {
    const r = {};
    queueMicrotask(() => {
      r.result = fn();
      r.onsuccess?.();
    });
    return r;
  };
  const store = {
    get: (k) => request(() => rows.get(k)),
    put: (v, k) => request(() => (rows.set(k, structuredClone(v)), k)),
    delete: (k) => request(() => void rows.delete(k)),
  };
  const db = {
    objectStoreNames: { contains: () => true },
    close() {},
    transaction() {
      const tx = { objectStore: () => store };
      setTimeout(() => tx.oncomplete?.(), 0);
      return tx;
    },
  };
  globalThis.indexedDB = { open: () => request(() => db) };
}

const until = async (f, ms = 1500) => {
  const end = Date.now() + ms;
  while (!f()) {
    if (Date.now() > end) assert.fail("timed out");
    await new Promise((r) => setTimeout(r, 5));
  }
};
const quiet = (ms = 60) => new Promise((r) => setTimeout(r, ms));
/** A post's settings-panel fields at their defaults (editor/meta.ts): the text is compared and sent with them. */
const noFields = () => ({ tags: [], series_id: null, cover_media_id: null, excerpt: "" });
const post = (id, o = {}) => ({
  id, kind: "post", translation_group: id, lang: "en", slug: "hello", status: "draft", trashed_from: null, published_at: null, author_id: 1,
  title: "Hello", excerpt: "", excerpt_auto: true, word_count: 1, reading_minutes: 1, pinned: false, comments_enabled: true, cover_media_id: null, series_id: null,
  series_position: null, created_at: 1, updated_at: 100, version: 3, tags: [], markdown: "Body", html: "", media_ids: [], warnings: [], ...o,
});
const conflict = (field, version) => ({ ok: false, error: { code: "store.conflict", status: 409, field, ...(version ? { version } : {}) } });

/** A fake Api; `update` decides each answer. */
function fakeApi({ update, get, call, create } = {}) {
  const calls = [];
  return {
    calls,
    async createPost(input) {
      calls.push(["create", input]);
      return create ? create(input) : { ok: true, value: post(7, { slug: input.slug, title: input.title, markdown: input.markdown, version: 1 }) };
    },
    async updatePost(id, input) {
      calls.push(["update", id, input]);
      if (update) return update(id, input, calls);
      const { expected_version: v, ...rest } = input;
      const at = rest.status === "published" ? (rest.published_at ?? 5000) : (rest.published_at ?? null);
      return { ok: true, value: post(id, { ...rest, published_at: at, version: v + 1, updated_at: 200 + v }) };
    },
    async post(id) {
      calls.push(["get", id]);
      return get(id);
    },
    async call(method, path) {
      // The settings panel's series list (editor/fields.ts): none here, and not one of the calls under test.
      if (method === "GET" && path.startsWith("/api/v1/series")) return { ok: true, value: { series: [], next_cursor: null } };
      calls.push(["call", method, path]);
      return call ? call() : { ok: true, value: post(7, { status: "trashed" }) };
    },
  };
}

let n = 0;
/** The editor side of the flow around `p` (a server post, or none for a new one). */
function setup(api, p, text = ["Hello", "Body"]) {
  rows.clear();
  const url = p ? `/admin/posts/${p.id}` : `/admin/posts/new?draft=abcdefghij${(++n).toString(36)}`;
  history.replaceState(null, "", url);
  document.body.replaceChildren();
  const key = p ? `1:post-${p.id}` : `1:new-${new URLSearchParams(location.search).get("draft")}`;
  const { st } = m.startState(key, undefined, p);
  const e = { text, followed: [], chosen: [], applied: 0, relabeled: 0, lived: [], busy: [], online: true, sync: undefined };
  const pub = m.newPub(p);
  const gear = document.createElement("button");
  gear.setAttribute("data-panel-btn", "");
  const rootEl = document.createElement("div");
  rootEl.className = "ed";
  const body = document.createElement("div");
  rootEl.append(gear, body);
  document.body.append(rootEl);
  const anchor = document.createElement("button");
  rootEl.append(anchor);
  e.pub = pub;
  e.st = st;
  e.anchor = anchor;
  e.body = body;
  e.host = {
    api, root: rootEl, body, pub, st, lang: p?.lang ?? "en", multi: () => e.multi ?? true, ui: {},
    text: () => [e.text[0], e.text[1], e.fields ?? noFields()],
    fields: () => e.fields ?? noFields(),
    setFields: (f) => (e.fields = { ...(e.fields ?? noFields()), ...f }),
    autoExcerpt: () => "",
    canUpload: true,
    saved: () => undefined,
    follow: (l) => e.followed.push(l),
    sync: () => e.sync,
    offline: () => !e.online,
    busy: (on) => e.busy.push(on),
    // As index.ts: a post that is not a draft never autosaves.
    applied: () => {
      e.applied++;
      if (pub.status !== "draft") stopSync();
    },
    relabel: () => e.relabeled++,
    trashed: () => e.trashed === true,
    live: (s) => {
      e.lived.push(s);
      m.fromPost?.(pub, s);
      if (s.status !== "draft") stopSync();
    },
    choose: (s) => e.chosen.push(s),
  };
  const stopSync = () => {
    e.sync?.stop();
    e.sync = undefined;
  };
  e.sync = m.startSync({
    api, user: 1, lang: "en", st, id: p?.id, draft: pub.status === "draft", offline: () => !e.online, alive: () => true,
    text: () => [e.text[0], e.text[1], e.fields ?? noFields()], saved: () => undefined, say: () => undefined, choose: (s) => e.chosen.push(s), live: (s) => e.host.live(s),
    made: (s) => (m.created ?? m.fromPost)?.(pub, s), note: document.createElement("div"),
  }, 5);
  return e;
}
const popup = () => document.querySelector(".pop");
const clickIn = (sel) => document.querySelector(sel).click();
const updates = (api) => api.calls.filter((c) => c[0] === "update");
const toastText = () => document.querySelector(".toast")?.textContent;

test("the button says Publish for a draft, Update for a live post, Schedule for a scheduled one or when later is picked", () => {
  assert.equal(m.label(m.newPub(undefined)), tx("admin.editor.pub.publish"));
  assert.equal(m.label(m.newPub(post(1, { status: "published" }))), tx("admin.editor.pub.update"));
  assert.equal(m.label(m.newPub(post(1, { status: "scheduled", published_at: 9e12 }))), tx("admin.editor.pub.schedule"));
  const later = m.newPub(post(1));
  later.later = true;
  assert.equal(m.label(later), tx("admin.editor.pub.schedule"));
  const back = m.newPub(post(1, { status: "scheduled", published_at: 9e12 }));
  back.later = false;
  assert.equal(m.label(back), tx("admin.editor.pub.publish"), "a scheduled post switched to now publishes");
});

test("slugPlan follows the title for a draft named after it, keeps what the server has otherwise", () => {
  const draft = { ...m.newPub(post(1, { slug: "hello" })) };
  assert.deepEqual(m.slugPlan(draft, "Hello"), { slug: "hello", send: false });
  assert.deepEqual(m.slugPlan(draft, "Hello again"), { slug: "hello-again", send: true });
  assert.deepEqual(m.slugPlan({ ...draft, slug: "hello-2" }, "Hello"), { slug: "hello-2", send: false }, "a numbered variant stays");
  assert.deepEqual(m.slugPlan({ ...draft, typed: "My Link" }, "Hello"), { slug: "my-link", send: true });
  assert.deepEqual(m.slugPlan({ ...draft, typed: "hello" }, "Hello"), { slug: "hello", send: false });
  const live = m.newPub(post(1, { status: "published", slug: "old-name" }));
  assert.deepEqual(m.slugPlan(live, "Totally new title"), { slug: "old-name", send: false }, "a live link never follows the title");
  assert.deepEqual(m.slugPlan(m.newPub(undefined), "Hi there"), { slug: "hi-there", send: false });
  const custom = m.newPub(post(1, { slug: "custom" }));
  assert.deepEqual(m.slugPlan(custom, "Hello"), { slug: "custom", send: false }, "a slug that is not the title's stays");
});

test("slugs saved under the old rule never change when a draft or a live post is opened (issue #245)", () => {
  // Made before other scripts kept their letters: the title's slug is now different, so it is not
  // "named after the title" and stays; only the writer typing a slug changes it.
  const old = m.newPub(post(1, { slug: "untitled", title: "\u65e5\u672c\u8a9e" }));
  assert.deepEqual(m.slugPlan(old, "\u65e5\u672c\u8a9e"), { slug: "untitled", send: false });
  assert.deepEqual(m.slugPlan({ ...old, slug: "untitled-3" }, "\u65e5\u672c\u8a9e"), { slug: "untitled-3", send: false });
  const strasse = m.newPub(post(1, { slug: "stra-e", title: "Stra\u00dfe" }));
  assert.deepEqual(m.slugPlan(strasse, "Stra\u00dfe"), { slug: "stra-e", send: false });
  const live = m.newPub(post(1, { status: "published", slug: "untitled", title: "\u65e5\u672c\u8a9e" }));
  assert.deepEqual(m.slugPlan(live, "\u65e5\u672c\u8a9e"), { slug: "untitled", send: false });
  // A new draft takes the new rule.
  assert.deepEqual(m.slugPlan(m.newPub(undefined), "\u65e5\u672c\u8a9e"), { slug: "\u65e5\u672c\u8a9e", send: false });
});

// Review item 1: autosave moves the server title, so the slug must not be compared with it.
test("a draft retitled and autosaved still gets the new title's slug; the address shown is the slug sent", async () => {
  const api = fakeApi();
  const e = setup(api, post(7));
  e.text = ["Hello again", "Body"];
  e.sync.changed();
  await until(() => updates(api).length === 1 && e.st.server[0] === "Hello again");
  m.publishClick(e.host, e.anchor);
  assert.match(popup().textContent, /\/en\/hello-again/);
  // Retitled again while the confirm is open: what was shown is what is sent.
  e.text = ["Third title", "Body"];
  popup().querySelector(".btn.primary").click();
  await until(() => e.applied === 1);
  const sent = updates(api)[1][2];
  assert.equal(sent.slug, "hello-again");
  assert.equal(sent.title, "Third title");
});

// Review item 2.
test("a scheduled post can be rescheduled before the settings panel was ever drawn", async () => {
  const api = fakeApi();
  const at = Math.ceil((Date.now() + 2 * 86_400_000) / 60_000) * 60_000;
  const e = setup(api, post(7, { status: "scheduled", published_at: at }));
  e.text = ["Hello", "Edited"];
  m.publishClick(e.host, e.anchor);
  assert.notEqual(toastText(), tx("admin.editor.pub.time_missing"));
  assert.ok(popup(), "the confirm opens");
  popup().querySelector(".btn.primary").click();
  await until(() => e.applied === 1);
  assert.deepEqual(updates(api)[0][2], { expected_version: 3, title: "Hello", markdown: "Edited", status: "scheduled", published_at: at });
});

// Review item 3: picking now/later only relabels the button; the status line is not redrawn.
test("choosing later in the panel relabels the button and nothing else", () => {
  const e = setup(fakeApi(), post(7));
  m.openPanel(e.host);
  const radios = document.querySelectorAll('input[name="pub-when"]');
  radios[1].dispatchEvent(new win.Event("change"));
  assert.equal(e.pub.later, true);
  assert.equal(e.relabeled, 1);
  assert.equal(e.applied, 0);
});

// Review item 4: no autosave goes out while the publish update is in flight.
test("autosave waits while a publish request is out, so no second update carries the same version", async () => {
  let release;
  const gate = new Promise((r) => (release = r));
  const api = fakeApi({
    update: async (id, input) => {
      if (input.status) await gate;
      const { expected_version: v, ...rest } = input;
      return { ok: true, value: post(id, { ...rest, published_at: rest.status === "published" ? 5000 : null, version: v + 1 }) };
    },
  });
  const e = setup(api, post(7));
  e.text = ["Hello", "Body edited"];
  m.publishClick(e.host, e.anchor);
  popup().querySelector(".btn.primary").click();
  await until(() => updates(api).length === 1);
  e.text = ["Hello", "Typed during publish"];
  e.sync?.changed();
  await quiet(60);
  assert.equal(updates(api).length, 1, "no autosave during the publish request");
  release();
  await until(() => e.applied === 1);
  await quiet(60);
  assert.equal(updates(api).length, 1, "a published post never autosaves after");
});

test("a save answered after the sync stopped is not acted on", async () => {
  let release;
  const gate = new Promise((r) => (release = r));
  const api = fakeApi({ update: async () => (await gate, conflict("expected_version", 9)), get: () => ({ ok: true, value: post(7, { markdown: "Else", version: 9 }) }) });
  const e = setup(api, post(7));
  e.text = ["Hello", "Mine"];
  e.sync.changed();
  await until(() => updates(api).length === 1);
  e.sync.stop();
  const warn = console.warn;
  console.warn = () => undefined;
  try {
    release();
    await quiet(60);
  } finally {
    console.warn = warn;
  }
  assert.deepEqual(api.calls.map((c) => c[0]), ["update"], "no read, no choice after stop");
  assert.equal(e.chosen.length, 0);
});

// Review item 5: another tab published it; Keep mine must not autosave over the live post.
test("a 409 from a post published elsewhere adopts its status; Keep mine then autosaves nothing", async () => {
  const server = post(7, { status: "published", published_at: 1000, markdown: "Theirs", version: 5, updated_at: 500 });
  const api = fakeApi({ update: (id, input) => (input.status ? conflict("expected_version", 5) : assert.fail("autosave sent over a live post")), get: () => ({ ok: true, value: server }) });
  const e = setup(api, post(7));
  e.text = ["Hello", "Mine"];
  const warn = console.warn;
  console.warn = () => undefined;
  try {
    m.publishClick(e.host, e.anchor);
    popup().querySelector(".btn.primary").click();
    await until(() => e.chosen.length === 1);
    assert.equal(e.pub.status, "published", "the new status is adopted");
    // Keep mine, as index.ts serverChoice does it.
    Object.assign(e.st, { hold: false, base: server.updated_at, version: server.version, server: [server.title, server.markdown, noFields()] });
    e.sync?.changed();
    await quiet(60);
  } finally {
    console.warn = warn;
  }
  assert.deepEqual(api.calls.map((c) => c[0]), ["update", "get"]);
  assert.equal(m.label(e.pub), tx("admin.editor.pub.update"));
});

// Review item 6: a post created by autosave shows Trash without a publish or a reload.
test("a post created by autosave knows its id: the panel shows Trash", async () => {
  const api = fakeApi();
  const e = setup(api, undefined, ["Hello", "Body"]);
  e.sync.changed();
  await until(() => api.calls.length === 1 && location.pathname === "/admin/posts/7");
  assert.equal(e.pub.id, 7);
  m.openPanel(e.host);
  assert.ok(document.querySelector('[data-act="trash"]'), "Trash shows");
});

test("publishing a draft sends one update: text, status, version; no time, no slug when unchanged", async () => {
  const api = fakeApi();
  const e = setup(api, post(7));
  e.text = ["Hello", "Body edited"];
  m.publishClick(e.host, e.anchor);
  assert.match(popup().textContent, new RegExp(tx("admin.editor.pub.q_publish")));
  assert.match(popup().textContent, /\/en\/hello/);
  popup().querySelector(".btn.primary").click();
  await until(() => e.applied === 1);
  assert.deepEqual(api.calls, [["update", 7, { expected_version: 3, title: "Hello", markdown: "Body edited", status: "published" }]]);
  assert.equal(e.pub.status, "published");
  assert.equal(e.st.version, 4);
  assert.equal(toastText(), `${tx("admin.editor.pub.published_toast")}${tx("admin.editor.pub.view_post")}`);
  assert.equal(document.querySelector(".toast a").getAttribute("href"), "/en/hello");
  assert.deepEqual(e.busy, [true, false]);
});

test("multiple languages off: the confirm, the slug field and the View link show /<slug>, not /<lang>/<slug>", async () => {
  const api = fakeApi();
  const e = setup(api, post(7));
  e.multi = false;
  m.openPanel(e.host);
  assert.ok(!document.querySelector(".panel").textContent.includes("/en/"), "no language prefix by the slug field");
  assert.ok(document.querySelector(".panel").textContent.includes("/"));
  m.publishClick(e.host, e.anchor);
  assert.match(popup().querySelector("dl").textContent, /\/hello/);
  assert.doesNotMatch(popup().querySelector("dl").textContent, /\/en\/hello/);
  popup().querySelector(".btn.primary").click();
  await until(() => e.applied === 1);
  assert.equal(document.querySelector(".toast a").getAttribute("href"), "/hello");
});

test("the confirm shows address, when and length; Cancel sends nothing", async () => {
  const api = fakeApi();
  const e = setup(api, post(7));
  m.publishClick(e.host, e.anchor);
  const text = popup().textContent;
  for (const k of ["address", "when", "length", "now"]) assert.ok(text.includes(tx(`admin.editor.pub.${k}`)), k);
  popup().querySelector(".btn.quiet").click();
  await quiet();
  assert.equal(api.calls.length, 0);
});

test("a changed slug is sent; Update on a live post sends status published and no time", async () => {
  const api = fakeApi();
  const e = setup(api, post(7, { status: "published", published_at: 1000 }));
  e.pub.typed = "new-link";
  e.text = ["Hello", "Fixed typo"];
  m.publishClick(e.host, e.anchor);
  assert.match(popup().textContent, new RegExp(tx("admin.editor.pub.q_update")));
  popup().querySelector(".btn.primary").click();
  await until(() => e.applied === 1);
  assert.deepEqual(api.calls, [["update", 7, { expected_version: 3, title: "Hello", markdown: "Fixed typo", status: "published", slug: "new-link" }]]);
});

test("scheduling refuses a past time before sending anything", async () => {
  const api = fakeApi();
  const e = setup(api, post(7));
  e.pub.later = true;
  e.pub.at = m.localValue(Date.now() - 3_600_000);
  m.publishClick(e.host, e.anchor);
  assert.equal(popup(), null, "no confirm");
  assert.equal(toastText(), tx("admin.editor.pub.time_past"));
  await quiet();
  assert.equal(api.calls.length, 0);
  e.pub.at = "";
  m.publishClick(e.host, e.anchor);
  assert.equal(toastText(), tx("admin.editor.pub.time_missing"));
  assert.equal(api.calls.length, 0);
});

test("scheduling sends status scheduled and the chosen time", async () => {
  const api = fakeApi();
  const e = setup(api, post(7));
  e.pub.later = true;
  e.pub.at = m.localValue(Date.now() + 86_400_000);
  const at = new Date(e.pub.at).getTime();
  m.publishClick(e.host, e.anchor);
  assert.match(popup().textContent, new RegExp(tx("admin.editor.pub.q_schedule")));
  popup().querySelector(".btn.primary").click();
  await until(() => e.applied === 1);
  assert.deepEqual(api.calls, [["update", 7, { expected_version: 3, title: "Hello", markdown: "Body", status: "scheduled", published_at: at }]]);
  assert.match(toastText(), /Scheduled for/);
  assert.equal(e.pub.later, true);
});

test("a scheduled post switched to now sends the current time, so it does not keep its future one", async () => {
  const api = fakeApi();
  const e = setup(api, post(7, { status: "scheduled", published_at: Date.now() + 9e8 }));
  e.pub.later = false;
  const before = Date.now();
  m.publishClick(e.host, e.anchor);
  popup().querySelector(".btn.primary").click();
  await until(() => e.applied === 1);
  const input = api.calls[0][2];
  assert.equal(input.status, "published");
  assert.ok(input.published_at >= before && input.published_at <= Date.now());
});

test("unpublish asks first, then sends status draft and published_at null", async () => {
  const api = fakeApi();
  const e = setup(api, post(7, { status: "published", published_at: 1000 }));
  m.openPanel(e.host);
  document.querySelector('[data-act="unpublish"]').click();
  await quiet();
  assert.equal(api.calls.length, 0, "not before the confirm");
  clickIn(".confirm .btn.danger");
  await until(() => e.applied === 1);
  assert.deepEqual(api.calls, [["update", 7, { expected_version: 3, status: "draft", published_at: null }]]);
  assert.equal(e.pub.status, "draft");
  assert.equal(toastText(), tx("admin.editor.pub.unpublished"));
});

test("trash asks first, then calls the trash route", async () => {
  const api = fakeApi();
  const e = setup(api, post(7));
  m.openPanel(e.host);
  document.querySelector('[data-act="trash"]').click();
  assert.equal(api.calls.length, 0);
  clickIn(".confirm .btn.danger");
  await until(() => api.calls.length === 1);
  assert.deepEqual(api.calls, [["call", "POST", "/api/v1/posts/7/trash"]]);
  await until(() => toastLine() === tx("admin.editor.pub.trashed"));
  assert.equal(location.pathname, "/admin/");
});

/** The toast's sentence without its Undo button. */
const toastLine = () => document.querySelector(".toast")?.firstChild?.textContent;
const undoBtn = () => [...document.querySelectorAll(".toast button")].find((b) => b.textContent === tx("admin.editor.pub.undo"));

test("trashing a published post says it is offline now; Undo restores it and reopens the editor", async () => {
  const api = fakeApi();
  const e = setup(api, post(7, { status: "published", published_at: 5000 }));
  m.openPanel(e.host);
  document.querySelector('[data-act="trash"]').click();
  clickIn(".confirm .btn.danger");
  await until(() => toastLine() === tx("admin.editor.pub.trashed_offline"));
  assert.equal(location.pathname, "/admin/");
  assert.ok(undoBtn(), "the toast offers Undo");
  undoBtn().click();
  await until(() => api.calls.length === 2);
  assert.deepEqual(api.calls[1], ["call", "POST", "/api/v1/posts/7/restore"]);
  await until(() => location.pathname === "/admin/posts/7");
  assert.equal(toastText(), tx("admin.editor.pub.restored"));
});

test("trashing a draft says only that it moved; a failed Undo says the connection is down and stays on the list", async () => {
  let n = 0;
  const api = fakeApi({ call: () => (++n === 1 ? { ok: true, value: post(7, { status: "trashed" }) } : { ok: false, error: { code: "network", status: 0 } }) });
  const e = setup(api, post(7));
  m.openPanel(e.host);
  document.querySelector('[data-act="trash"]').click();
  clickIn(".confirm .btn.danger");
  await until(() => toastLine() === tx("admin.editor.pub.trashed"));
  undoBtn().click();
  await until(() => api.calls.length === 2);
  await until(() => toastText() === tx("admin.state.network_title"));
  assert.equal(location.pathname, "/admin/");
});

const trashIt = async (api, p = post(7)) => {
  const e = setup(api, p);
  m.openPanel(e.host);
  document.querySelector('[data-act="trash"]').click();
  clickIn(".confirm .btn.danger");
  await until(() => toastLine() === tx(p.status === "published" ? "admin.editor.pub.trashed_offline" : "admin.editor.pub.trashed"));
  return e;
};
const failing = (error) => {
  let n = 0;
  return fakeApi({ call: () => (++n === 1 ? { ok: true, value: post(7, { status: "trashed" }) } : { ok: false, error }) });
};

test("Undo failing while offline says the connection is down, and focus lands on the page title", async () => {
  const api = failing({ code: "network", status: 0 });
  await trashIt(api);
  // The editor is gone by now (its controls with it), as in the app: the toast gives focus back only to what is still there.
  for (const n of [...document.body.children]) if (n.id !== "toasts") n.remove();
  const h1 = document.createElement("h1");
  h1.tabIndex = -1;
  document.body.append(h1);
  undoBtn().click();
  await until(() => toastText() === tx("admin.state.network_title"));
  assert.equal(document.activeElement === h1, true, "focus is on the page title");
});

test("Undo failing for another reason says the post is in the trash", async () => {
  const api = failing({ code: "internal", status: 500 });
  await trashIt(api);
  undoBtn().click();
  await until(() => toastText() === tx("admin.editor.pub.undo_failed"));
  assert.match(toastText(), /trash/);
});

test("Undo failing with 404 says the post is gone; with 409 that it was restored elsewhere or its address is taken", async () => {
  for (const [status, key] of [[404, "undo_gone"], [409, "undo_conflict"]]) {
    document.body.replaceChildren();
    const api = failing({ code: status === 404 ? "post.not_found" : "store.conflict", status });
    await trashIt(api);
    undoBtn().click();
    await until(() => toastText() === tx(`admin.editor.pub.${key}`));
    assert.notEqual(tx(`admin.editor.pub.${key}`), tx("admin.editor.pub.undo_failed"));
  }
});

test("an error while the Undo toast is up shows at once, above it, and is announced; Undo is still there", async () => {
  await trashIt(fakeApi());
  const first = document.querySelector(".toast");
  m.toast("Network is down");
  await until(() => document.querySelectorAll(".toast").length === 2);
  assert.equal(!!undoBtn(), true, "the Undo toast stays");
  assert.equal(first.isConnected, true);
  await until(() => document.getElementById("live")?.textContent === "Network is down");
});

test("while Undo restores, a Restoring status shows; after it, focus is not on the body", async () => {
  let release;
  let n = 0;
  const api = fakeApi({ call: () => (++n === 1 ? { ok: true, value: post(7, { status: "trashed" }) } : new Promise((r) => (release = () => r({ ok: true, value: post(7) })))) });
  await trashIt(api);
  // The editor is gone by now (its controls with it), as in the app: the toast gives focus back only to what is still there.
  for (const n of [...document.body.children]) if (n.id !== "toasts") n.remove();
  const h1 = document.createElement("h1");
  h1.tabIndex = -1;
  document.body.append(h1);
  undoBtn().focus();
  undoBtn().click();
  await until(() => toastText() === tx("admin.editor.pub.restoring"));
  await until(() => document.getElementById("live")?.textContent === tx("admin.editor.pub.restoring")); // announced, a moment after it shows
  release();
  await until(() => toastText() === tx("admin.editor.pub.restored"));
  assert.equal(document.activeElement === h1, true, "focus is on the page title");
});

test("an Undo confirmed by keyboard takes focus; confirmed by pointer it does not", async () => {
  await trashIt(fakeApi());
  assert.equal(!!undoBtn() && document.activeElement === undoBtn(), true, "click with detail 0 is a key press");
  const e = setup(fakeApi(), post(7));
  m.openPanel(e.host);
  document.querySelector('[data-act="trash"]').click();
  document.querySelector(".confirm .btn.danger").dispatchEvent(new win.MouseEvent("click", { bubbles: true, detail: 1 }));
  await until(() => toastLine() === tx("admin.editor.pub.trashed"));
  assert.equal(document.activeElement === undoBtn(), false);
});

test("a stale version opens the choice and sends nothing more", async () => {
  const server = post(7, { markdown: "From elsewhere", version: 5 });
  const api = fakeApi({ update: () => conflict("expected_version", 5), get: () => ({ ok: true, value: server }) });
  const e = setup(api, post(7));
  e.text = ["Hello", "Mine"];
  m.publishClick(e.host, e.anchor);
  popup().querySelector(".btn.primary").click();
  await until(() => e.chosen.length === 1);
  assert.equal(e.chosen[0], server);
  await quiet(80);
  assert.deepEqual(api.calls.map((c) => c[0]), ["update", "get"]);
  assert.equal(e.st.hold, true, "held until the writer picks");
  assert.equal(e.pub.status, "draft");
});

test("a taken slug says so and opens the slug field", async () => {
  const api = fakeApi({ update: () => conflict("slug") });
  const e = setup(api, post(7));
  e.pub.typed = "taken";
  m.publishClick(e.host, e.anchor);
  popup().querySelector(".btn.primary").click();
  await until(() => toastText() === tx("admin.editor.pub.slug_conflict"));
  const panel = document.querySelector(".panel");
  assert.ok(panel, "panel open");
  assert.equal(panel.querySelector(".err").textContent, tx("admin.editor.pub.slug_conflict"));
  assert.equal(document.activeElement === panel.querySelector("[data-slug]"), true, "focus is on the field");
  assert.equal(e.pub.status, "draft");
});

test("a taken slug that the server traces to a post links to it, in the toast and under the slug field", async () => {
  const api = fakeApi({ update: () => ({ ok: false, error: { code: "store.conflict", status: 409, field: "slug", post_id: 42 } }) });
  const e = setup(api, post(7));
  e.pub.typed = "taken";
  m.publishClick(e.host, e.anchor);
  popup().querySelector(".btn.primary").click();
  await until(() => document.querySelector(".panel .err")?.textContent.startsWith(tx("admin.editor.pub.slug_conflict")));
  assert.equal(document.querySelector(".toast a").getAttribute("href"), "/admin/posts/42");
  const link = document.querySelector(".panel .err a");
  assert.equal(link.getAttribute("href"), "/admin/posts/42");
  assert.equal(link.textContent, tx("admin.editor.pub.slug_conflict_open"));
  const field = document.querySelector("[data-slug]");
  field.value = "another";
  field.dispatchEvent(new win.Event("input"));
  assert.equal(document.querySelector(".panel .err a") === null, true, "typing clears the message and its link");
});

test("a taken slug with the panel already open shows the message there", async () => {
  const api = fakeApi({ update: () => conflict("slug") });
  const e = setup(api, post(7));
  m.openPanel(e.host);
  const field = document.querySelector("[data-slug]");
  field.value = "taken";
  field.dispatchEvent(new win.Event("input"));
  field.dispatchEvent(new win.Event("change"));
  m.publishClick(e.host, e.anchor);
  popup().querySelector(".btn.primary").click();
  await until(() => document.querySelector(".panel .err").textContent === tx("admin.editor.pub.slug_conflict"));
  assert.equal(document.querySelector("[data-slug]").value, "taken", "what the writer typed stays");
  assert.equal(document.activeElement === document.querySelector("[data-slug]"), true, "focus is on the field");
});

test("another failure says so plainly and keeps the text", async () => {
  const api = fakeApi({ update: () => ({ ok: false, error: { code: "internal", status: 500 } }) });
  const e = setup(api, post(7));
  const log = console.error;
  const logged = [];
  console.error = (...a) => logged.push(a.join(" "));
  try {
    m.publishClick(e.host, e.anchor);
    popup().querySelector(".btn.primary").click();
    await until(() => toastText() === tx("admin.editor.pub.failed"));
  } finally {
    console.error = log;
  }
  assert.match(logged.join("\n"), /the update failed: internal \(500\)/);
  assert.equal(e.applied, 0);
});

test("Update refused for a cover deleted elsewhere names the field, logs the code and keeps the text", async () => {
  // As the Worker answers (posts.rs `missing_ref`): the cover id is gone.
  const api = fakeApi({ update: (id, input) => (input.cover_media_id === 5 ? { ok: false, error: { code: "input.invalid", status: 400, field: "cover_media_id" } } : undefined) });
  const e = setup(api, post(7, { status: "published" }));
  e.fields = { ...noFields(), cover_media_id: 5 };
  const log = console.error;
  const logged = [];
  console.error = (...a) => logged.push(a.join(" "));
  try {
    m.publishClick(e.host, e.anchor);
    popup().querySelector(".btn.primary").click();
    await until(() => toastText() === tx("admin.editor.fields.save_cover"));
  } finally {
    console.error = log;
  }
  assert.match(logged.join("\n"), /the update failed: input\.invalid \(400\) cover_media_id/);
  assert.equal(updates(api).at(-1)[2].cover_media_id, 5);
  assert.equal(e.applied, 0, "nothing adopted: the editor keeps its text and fields");
  assert.equal(e.fields.cover_media_id, 5);
});

test("the excerpt field stops at 1,000 characters and counts from 900", async () => {
  const api = fakeApi();
  let fields = noFields();
  const host = { api, fieldsUi: m.newFieldsUi(), fields: () => fields, setFields: (f) => (fields = { ...fields, ...f }), autoExcerpt: () => "", canUpload: false, offline: () => false };
  const box = document.createElement("div");
  document.body.replaceChildren(box);
  box.append(...m.fieldSections(host));
  const ta = box.querySelector("#pf-excerpt");
  const count = box.querySelector("#pf-excerpt-count");
  assert.equal(ta.getAttribute("maxlength"), "1000", "the browser cuts a longer paste at the server's cap");
  assert.match(ta.getAttribute("aria-describedby"), /pf-excerpt-count/);
  assert.equal(count.hidden, true);
  const type = (text) => {
    ta.value = text;
    ta.dispatchEvent(new win.Event("input"));
  };
  type("x".repeat(899));
  assert.equal(count.hidden, true, "not shown below 900");
  type("x".repeat(950));
  assert.equal(count.hidden, false);
  assert.equal(count.textContent, "950 / 1,000");
  // What the browser leaves of a 1,200-character paste (maxlength; checked in Chrome by worker-test).
  type("y".repeat(1200).slice(0, Number(ta.getAttribute("maxlength"))));
  assert.equal(count.textContent, "1,000 / 1,000");
  assert.equal(fields.excerpt.length, 1000);
  assert.equal(box.querySelector("#pf-excerpt-hint").textContent, tx("admin.editor.fields.excerpt_hint"));
});

test("offline: the button says so and sends nothing", async () => {
  const api = fakeApi();
  const e = setup(api, post(7));
  e.online = false;
  m.publishClick(e.host, e.anchor);
  assert.match(popup().textContent, new RegExp(tx("admin.editor.pub.offline_title")));
  assert.equal(popup().querySelector(".btn"), null);
  assert.equal(api.calls.length, 0);
});

test("a new post publishes after a single create, then one update", async () => {
  const api = fakeApi();
  const e = setup(api, undefined, ["Hello", "Body"]);
  m.publishClick(e.host, e.anchor);
  assert.match(popup().textContent, /\/en\/hello/);
  popup().querySelector(".btn.primary").click();
  await until(() => e.applied === 1);
  assert.deepEqual(api.calls.map((c) => c[0]), ["create", "update"]);
  assert.equal(api.calls[1][1], 7);
  assert.deepEqual(api.calls[1][2], { expected_version: 1, title: "Hello", markdown: "Body", status: "published" });
  assert.equal(e.pub.id, 7);
  assert.equal(location.pathname, "/admin/posts/7");
  await quiet(80);
  assert.equal(api.calls.length, 2, "nothing else is sent");
});

// Found in the merge: the create's answer (a draft) must not undo "later" and its time.
test("a new post scheduled before it exists is created once, then scheduled", async () => {
  const api = fakeApi();
  const e = setup(api, undefined, ["Later", "Body"]);
  e.pub.later = true;
  e.pub.at = m.localValue(Date.now() + 86_400_000);
  const at = new Date(e.pub.at).getTime();
  m.publishClick(e.host, e.anchor);
  popup().querySelector(".btn.primary").click();
  await until(() => e.applied === 1);
  assert.deepEqual(api.calls.map((c) => c[0]), ["create", "update"]);
  assert.deepEqual(api.calls[1][2], { expected_version: 1, title: "Later", markdown: "Body", status: "scheduled", published_at: at });
});

test("a failed create publishes nothing, and says why in the log", async () => {
  const api = fakeApi({ create: () => ({ ok: false, error: { code: "internal", status: 500 } }) });
  const e = setup(api, undefined);
  const log = console.error;
  const logged = [];
  console.error = (...a) => logged.push(a.join(" "));
  try {
    m.publishClick(e.host, e.anchor);
    popup().querySelector(".btn.primary").click();
    await until(() => toastText() === tx("admin.editor.pub.failed"));
  } finally {
    console.error = log;
  }
  assert.deepEqual(api.calls.map((c) => c[0]), ["create"]);
  // Review item 7: the toast alone left nothing for the next person to find.
  assert.match(logged.join("\n"), /nothing to publish yet/);
});

// PR #91 review, item 4: no autosave PATCH races the trash.
test("Trash holds autosave: a save waiting to go is not sent beside the trash request", async () => {
  let release;
  const gate = new Promise((r) => (release = r));
  const api = fakeApi({ call: async () => (await gate, { ok: true, value: post(7, { status: "trashed" }) }) });
  const e = setup(api, post(7));
  e.text = ["Hello", "Typed just before"];
  e.sync.changed(); // autosave due in 5 ms
  m.openPanel(e.host);
  document.querySelector('[data-act="trash"]').click();
  clickIn(".confirm .btn.danger");
  await quiet(60);
  release();
  await until(() => toastLine() === tx("admin.editor.pub.trashed"));
  await quiet(60);
  assert.deepEqual(api.calls.map((c) => c[0]), ["call"], "no PATCH beside the trash");
});

// Item 5: Unpublish and Trash wait while an update is out.
test("the panel's Unpublish and Trash are off while a publish step is out", async () => {
  let release;
  const gate = new Promise((r) => (release = r));
  const api = fakeApi({
    update: async (id, input) => {
      await gate;
      return { ok: true, value: post(id, { ...input, status: "published", published_at: 5000, version: input.expected_version + 1 }) };
    },
  });
  const e = setup(api, post(7, { status: "published", published_at: 1000 }));
  m.openPanel(e.host);
  m.publishClick(e.host, e.anchor);
  popup().querySelector(".btn.primary").click();
  await until(() => updates(api).length === 1);
  for (const act of ["unpublish", "trash"]) assert.equal(document.querySelector(`[data-act="${act}"]`).disabled, true, `${act} off while busy`);
  release();
  await until(() => e.applied === 1);
  for (const act of ["unpublish", "trash"]) assert.equal(document.querySelector(`[data-act="${act}"]`).disabled, false, `${act} back on`);
});

// Item 6: the server's time refusal is the time message, with the time field open.
test("a published_at refusal says the time is past and opens the time field", async () => {
  const api = fakeApi({ update: () => ({ ok: false, error: { code: "validation.invalid", status: 422, field: "published_at" } }) });
  const e = setup(api, post(7));
  e.pub.later = true;
  e.pub.at = m.localValue(Date.now() + 86_400_000);
  const warn = console.warn;
  console.warn = () => undefined;
  try {
    m.publishClick(e.host, e.anchor);
    popup().querySelector(".btn.primary").click();
    await until(() => toastText() === tx("admin.editor.pub.time_past"));
  } finally {
    console.warn = warn;
  }
  assert.ok(document.querySelector(".panel"), "panel open");
  assert.equal(document.activeElement === document.querySelector("[data-at]"), true, "focus is on the field");
});

// Item 7: an Unpublish stopped by a text choice says so; it is not dropped silently.
test("Unpublish that meets a 409 with other text shows the choice and says to press it again", async () => {
  const server = post(7, { status: "published", published_at: 1000, markdown: "Theirs", version: 5 });
  const api = fakeApi({ update: () => conflict("expected_version", 5), get: () => ({ ok: true, value: server }) });
  const e = setup(api, post(7, { status: "published", published_at: 1000 }));
  e.text = ["Hello", "Mine"];
  m.openPanel(e.host);
  document.querySelector('[data-act="unpublish"]').click();
  clickIn(".confirm .btn.danger");
  await until(() => e.chosen.length === 1);
  const said = tx("admin.editor.pub.pick_then_again").replace("{button}", tx("admin.editor.pub.unpublish"));
  assert.equal(toastText(), said);
  assert.equal(e.pub.status, "published", "nothing unpublished yet");
});

// Items 1 and 3: a trashed post offers only Restore; Restore brings it back.
test("a trashed post: the panel has no Trash; Restore calls the restore route and adopts the post", async () => {
  const restored = post(7, { status: "draft", version: 4, updated_at: 300 });
  const api = fakeApi({ call: () => ({ ok: true, value: restored }) });
  const e = setup(api, post(7, { status: "trashed", version: 3 }));
  e.trashed = true;
  m.openPanel(e.host);
  assert.equal(document.querySelector('[data-act="trash"]') === null, true);
  assert.equal(typeof m.restore, "function");
  await m.restore(e.host);
  assert.deepEqual(api.calls, [["call", "POST", "/api/v1/posts/7/restore"]]);
  assert.deepEqual(e.lived, [restored]);
  assert.equal(e.st.version, 4, "based on the trashed copy: the restored version is the base");
  assert.equal(toastText(), tx("admin.editor.pub.restored"));
});

test("a trashed post's Restore refused over the address says why instead of \"try again\"", async () => {
  const quiet = console.error;
  console.error = () => {};
  try {
    for (const [error, text, linked] of [
      [{ code: "store.conflict", status: 409, field: "slug", post_id: 9 }, "admin.langs.restore_taken", "/admin/posts/9"],
      [{ code: "store.conflict", status: 409, field: "slug" }, "admin.langs.restore_taken", undefined],
      [{ code: "input.invalid", status: 400, field: "slug" }, "admin.langs.restore_reserved", undefined],
    ]) {
      document.querySelector(".toast")?.remove();
      const api = fakeApi({ call: () => ({ ok: false, error }) });
      const e = setup(api, post(7, { status: "trashed", version: 3 }));
      e.trashed = true;
      await m.restore(e.host);
      assert.equal(toastText()?.includes(tx(text)), true, `says ${text}`);
      assert.equal(toastText()?.includes(tx("admin.editor.pub.failed")), false);
      assert.equal(document.querySelector(".toast a")?.getAttribute("href"), linked);
      if (linked) assert.equal(document.querySelector(".toast a").textContent, tx("admin.langs.restore_open"));
      assert.deepEqual(e.lived, [], "nothing adopted");
    }
    // The chunk's text cannot load: the generic line, not silence.
    m.initI18n({ lang: "en", langs: ["en"], site: "", nonce: "" }, { messages: en, fallback: en }, async () => {
      throw new Error("offline");
    });
    document.querySelector(".toast")?.remove();
    const e = setup(fakeApi({ call: () => ({ ok: false, error: { code: "store.conflict", status: 409, field: "slug", post_id: 9 } }) }), post(7, { status: "trashed", version: 3 }));
    e.trashed = true;
    await m.restore(e.host);
    assert.equal(toastText(), tx("admin.editor.pub.failed"), "the generic line");
    m.initI18n({ lang: "en", langs: ["en"], site: "", nonce: "" }, { messages: en, fallback: en }, async () => ({ messages: {}, fallback: {} }));
  } finally {
    console.error = quiet;
  }
});

// ---- tag names on the post's chips (editor/fields.ts): a failed lookup never loops or hides a chip ----

/** The Tags field drawn for a post with `tags`, over an Api whose tag lookups answer `byId`. */
async function tagsPanel(tags, byId) {
  const asked = [];
  const api = {
    async call(method, path) {
      const one = /^\/api\/v1\/tags\/(\d+)$/.exec(path);
      if (one) {
        asked.push(Number(one[1]));
        return byId(Number(one[1]));
      }
      if (path.startsWith("/api/v1/series")) return { ok: true, value: { series: [], next_cursor: null } };
      return { ok: false, error: { code: "network", status: 0 } };
    },
  };
  const ui = m.newFieldsUi();
  let fields = { ...noFields(), tags };
  const host = { api, fieldsUi: ui, fields: () => fields, setFields: (f) => (fields = { ...fields, ...f }), autoExcerpt: () => "", canUpload: false, offline: () => false };
  const box = document.createElement("div");
  document.body.replaceChildren(box);
  box.append(...m.fieldSections(host));
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 5));
  const chips = () => [...box.querySelectorAll(".tags .tag")].map((c) => ({ text: c.querySelector("span").textContent, cls: c.className, remove: [...c.querySelectorAll("button")].at(-1)?.getAttribute("aria-label") }));
  return { asked, ui, box, chips, fields: () => fields };
}

test("a tag name that cannot load (offline) shows a visible chip with its remove key, asked once, no loop", async () => {
  const p = await tagsPanel([3, 5], (id) => (id === 5 ? { ok: true, value: { id: 5, slug: "five", name: "Five" } } : { ok: false, error: { code: "network", status: 0 } }));
  assert.deepEqual(p.asked.sort(), [3, 5], "one request per id, not repeated");
  assert.deepEqual(p.chips(), [
    { text: "Tag #3", cls: "tag primary", remove: "Remove tag Tag #3" },
    { text: "Five", cls: "tag", remove: "Remove tag Five" },
  ]);
  assert.equal(p.ui.nameState.get(3), "failed");
  p.box.querySelector(".tags .tag button[aria-label^=\"Remove\"]").click();
  assert.deepEqual(p.fields().tags, [5], "the writer can take it off");
});

test("a tag deleted elsewhere (404) is marked deleted, says why, and can be removed", async () => {
  const p = await tagsPanel([4], () => ({ ok: false, error: { code: "store.not_found", status: 404 } }));
  assert.deepEqual(p.asked, [4]);
  assert.deepEqual(p.chips(), [{ text: "Deleted tag #4", cls: "tag gone primary", remove: "Remove tag Deleted tag #4" }]);
  const err = p.box.querySelector("#pf-tags-err");
  assert.equal(err.hidden, false);
  assert.equal(err.textContent, tx("admin.editor.fields.tags_gone"));
  p.box.querySelector(".tags .tag button[aria-label^=\"Remove\"]").click();
  assert.deepEqual(p.fields().tags, []);
  assert.equal(err.hidden, true, "the message goes with the tag");
});

test("tag names already read by the picker are not asked again", async () => {
  const ui = m.newFieldsUi();
  ui.tagCache.list.push({ id: 6, slug: "six", name: "Six" });
  const asked = [];
  let settled = 0;
  m.loadNames(ui, { call: async (_m, path) => (asked.push(path), { ok: true, value: { id: 7, slug: "s", name: "Seven" } }) }, [6, 7], () => settled++);
  await new Promise((r) => setTimeout(r, 5));
  m.loadNames(ui, { call: async () => assert.fail("asked twice") }, [6, 7], () => settled++);
  assert.deepEqual(asked, ["/api/v1/tags/7"]);
  assert.equal(ui.names.get(6), "Six");
  assert.equal(settled, 1);
});

test("while a tag's name is still loading the whole chip row is held hidden, then shows in one go", async () => {
  const answers = {};
  const api = {
    async call(_method, path) {
      const one = /^\/api\/v1\/tags\/(\d+)$/.exec(path);
      if (one) return new Promise((r) => (answers[one[1]] = r));
      if (path.startsWith("/api/v1/series")) return { ok: true, value: { series: [], next_cursor: null } };
      return { ok: false, error: { code: "network", status: 0 } };
    },
  };
  let fields = { ...noFields(), tags: [8, 9] };
  const host = { api, fieldsUi: m.newFieldsUi(), fields: () => fields, setFields: (f) => (fields = { ...fields, ...f }), autoExcerpt: () => "", canUpload: false, offline: () => false };
  const box = document.createElement("div");
  document.body.replaceChildren(box);
  box.append(...m.fieldSections(host));
  const well = () => box.querySelector(".tags");
  const labels = () => [...box.querySelectorAll(".tags .tag > span:first-child")].map((s) => s.textContent);
  // The first draw, before any answer: the row is held, and no chip says "Tag #8".
  assert.ok(well().classList.contains("is-pending"));
  assert.ok(!labels().includes(tx("admin.editor.fields.tag_unknown").replace("{id}", "8")));
  answers[8]({ ok: true, value: { id: 8, slug: "eight", name: "Eight" } });
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 5));
  assert.ok(well().classList.contains("is-pending"), "one name known, one still out: still held");
  answers[9]({ ok: false, error: { code: "network", status: 0 } });
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 5));
  assert.ok(!well().classList.contains("is-pending"), "every name settled (one failed): shown");
  assert.deepEqual(labels(), ["Eight", tx("admin.editor.fields.tag_unknown").replace("{id}", "9")]);
});

test("tag names the editor already holds (a post's tag_names) draw at once, with no request", async () => {
  const api = {
    async call(_method, path) {
      if (/^\/api\/v1\/tags\/\d+$/.test(path)) assert.fail(`asked ${path}`);
      if (path.startsWith("/api/v1/series")) return { ok: true, value: { series: [], next_cursor: null } };
      return { ok: false, error: { code: "network", status: 0 } };
    },
  };
  let fields = { ...noFields(), tags: [8, 9] };
  const names = new Map([
    [8, "Eight"],
    [9, "Nine"],
  ]);
  const host = { api, fieldsUi: m.newFieldsUi(names), fields: () => fields, setFields: (f) => (fields = { ...fields, ...f }), autoExcerpt: () => "", canUpload: false, offline: () => false };
  const box = document.createElement("div");
  document.body.replaceChildren(box);
  box.append(...m.fieldSections(host));
  assert.ok(!box.querySelector(".tags").classList.contains("is-pending"));
  assert.deepEqual(
    [...box.querySelectorAll(".tags .tag > span:first-child")].map((s) => s.textContent),
    ["Eight", "Nine"],
  );
});

/** The settings panel's cover field on a fake Api; `mediaItem` and `upload` answer as given. */
async function coverPanel(api, cover = null) {
  let fields = { ...noFields(), cover_media_id: cover };
  const host = { api: { async call() { return { ok: true, value: { series: [], next_cursor: null } }; }, ...api }, fieldsUi: m.newFieldsUi(), fields: () => fields, setFields: (f) => (fields = { ...fields, ...f }), autoExcerpt: () => "", canUpload: true, offline: () => false };
  const box = document.createElement("div");
  document.body.replaceChildren(box);
  box.append(...m.fieldSections(host));
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 5));
  return box;
}
const limitError = (resets) => ({ ok: false, error: { code: "store.daily_limit", status: 503, resets_at: resets } });
const limitLine = (resets) => tx("admin.state.daily_limit").replace("{time}", new Date(resets).toLocaleTimeString("en", { hour: "numeric", minute: "2-digit" }));

test("cover upload: D1's daily limit says when it resets, not that the upload failed", async () => {
  const resets = Date.UTC(2026, 11, 2);
  const box = await coverPanel({ upload: async () => limitError(resets) });
  const input = box.querySelector("input[type=file]");
  Object.defineProperty(input, "files", { value: [new File(["x"], "cover.png", { type: "image/png" })], configurable: true });
  input.dispatchEvent(new window.Event("change"));
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 5));
  assert.equal(box.querySelector("#pf-cover-err").textContent, limitLine(resets));
});

test("cover load: D1's daily limit says when it resets, not a cover code", async () => {
  const resets = Date.UTC(2026, 11, 2);
  const box = await coverPanel({ mediaItem: async () => limitError(resets) }, 5);
  assert.equal(box.querySelector("#pf-cover-err").textContent, limitLine(resets));
});

// The panel's languages load after its first draw; one that finds nothing new must not redraw, or the writer's focus jumps while typing.
test("the panel keeps focus in a field when its languages load returns nothing new", async () => {
  const e = setup(fakeApi(), post(7));
  e.host.site = Promise.resolve(undefined);
  m.openPanel(e.host);
  const slug = document.querySelector("[data-slug]");
  slug.focus();
  await quiet(80);
  assert.ok(document.activeElement === slug && document.querySelector("[data-slug]") === slug, "same field, still focused");
});

// The schedule picker names the clock its time is on: the blog's, the device's, or says the browser lacks the blog's.
test("the picker names the zone: blog time, device time, or a zone this browser lacks", () => {
  const line = (zone) => {
    const warn = console.warn;
    console.warn = () => undefined;
    try {
      m.setSiteZone(zone);
    } finally {
      console.warn = warn;
    }
    const e = setup(fakeApi(), post(7));
    e.pub.later = true;
    e.pub.at = m.localValue(Date.now() + 86_400_000);
    m.openPanel(e.host);
    return document.querySelector("[data-zone]").textContent;
  };
  assert.match(line("Asia/Ho_Chi_Minh"), /^Ho Chi Minh \(UTC\+7\), blog time$/);
  assert.match(line(undefined), /, your device's time$/);
  const lost = line("Mars/Base");
  assert.match(lost, /does not know the time zone Base/);
  assert.match(lost, /your device's time/);
  m.setSiteZone(undefined);
});

test("a scheduled time is read in the blog's zone and the confirmation names it", () => {
  m.setSiteZone("Asia/Ho_Chi_Minh");
  const e = setup(fakeApi(), post(7));
  e.pub.later = true;
  e.pub.at = "2099-12-31T14:05";
  m.publishClick(e.host, e.anchor);
  const text = popup().textContent;
  assert.match(text, /Ho Chi Minh \(UTC\+7\)/);
  assert.equal(m.atMs("2099-12-31T14:05"), Date.UTC(2099, 11, 31, 7, 5));
  m.setSiteZone(undefined);
});

// The language change is an update like a publish step: the sync's waiting save goes on the version it answers with.
test("changing the language while an autosave waits: no conflict, nothing lost, the next save is on the new version", async () => {
  const api = fakeApi();
  const e = setup(api, post(7, { version: 3 }));
  e.text = ["Hello", "Typed while the language changes"];
  e.sync.changed(); // an autosave is now waiting (5 ms in this setup)
  const r = await m.setLang(e.host, "fr");
  assert.equal(r.post?.lang, "fr");
  await until(() => updates(api).length === 2);
  const [lang, save] = updates(api);
  assert.deepEqual(lang.slice(1), [7, { expected_version: 3, lang: "fr" }], "the change goes first, on the version the editor holds");
  assert.equal(save[2].expected_version, 4, "the typed text goes on the version the change answered with");
  assert.equal(save[2].markdown, "Typed while the language changes", "nothing typed is lost");
  assert.equal(e.chosen.length, 0, "no edited-elsewhere choice");
  assert.equal(toastText(), undefined, "no error");
  assert.deepEqual(e.followed, ["fr"], "the editor follows the new language");
});

test("a language another version already has is refused with that version named, and nothing else is sent", async () => {
  const api = fakeApi({ update: () => ({ ok: false, error: { code: "store.conflict", status: 409, field: "lang", post_id: 5 } }) });
  const e = setup(api, post(7));
  const r = await m.setLang(e.host, "en");
  assert.deepEqual(r, { taken: 5 });
  assert.equal(toastText(), undefined, "the panel says it, not a toast");
  assert.deepEqual(e.followed, []);
});

test("the panel opens with focus on its Close key, and keeps it there when the language sections arrive", async () => {
  const e = setup(fakeApi(), post(7));
  m.openPanel(e.host);
  const close = () => document.querySelector(".panel .panel-head .ib");
  assert.equal(document.activeElement === close(), true, "focus moved into the panel");
  // The language and translation sections load after the first paint and redraw the panel.
  e.host.ui.draw();
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(document.activeElement === close(), true, "a redraw hands focus to the new Close key, never to the page");
});
