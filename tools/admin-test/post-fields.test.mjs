// The settings panel's post fields, pure parts: the tag picker's matching (web/admin/src/tags/logic.ts:
// case and accents, d-stroke = d, never by slug, the server's order, how far it reads, the 1,000-tag
// cap), the picker's create when another tag holds the slug (tags/pick.ts, with a fake Api), the excerpt
// placeholder and height in whole lines (editor/fields-logic.ts), and the field diff a draft keeps
// and an update sends (editor/meta.ts).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/posts/1" });
for (const k of ["document", "location", "history", "Node", "HTMLElement", "addEventListener", "removeEventListener", "navigator"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}

const root = new URL("../../", import.meta.url);
const out = await build({
  stdin: {
    contents: `export * from ${JSON.stringify(new URL("web/admin/src/tags/logic.ts", root).pathname)};
      export * from ${JSON.stringify(new URL("web/admin/src/editor/fields-logic.ts", root).pathname)};
      export { mountTagPicker } from ${JSON.stringify(new URL("web/admin/src/tags/pick.ts", root).pathname)};
      export { initI18n } from ${JSON.stringify(new URL("web/admin/src/i18n.ts", root).pathname)};`,
    resolveDir: new URL("web/admin/src", root).pathname,
    loader: "ts",
  },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
});
const L = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
const M = await import(new URL("web/admin/src/editor/meta.ts", root).href);

// UI text from locales/en.toml, as "section.key" (as in publish.test.mjs).
const en = {};
{
  let section = "";
  for (const line of readFileSync(new URL("locales/en.toml", root), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) en[`${section}.${kv[1]}`] = kv[2];
  }
}
const tx = (k, args = {}) => {
  assert.ok(en[k], `locale key ${k}`);
  return en[k].replace(/\{(\w+)\}/g, (w, n) => args[n] ?? w);
};
L.initI18n({ lang: "en", langs: ["en"], site: "", nonce: "" }, { messages: en, fallback: en });

// In the server's order (by display name), as GET /api/v1/tags pages them.
const TAGS = [
  { id: 5, slug: "anh", name: "\u1ea2nh" },
  { id: 4, slug: "dalat", name: "\u0110\u00e0 L\u1ea1t" },
  { id: 7, slug: "ha-noi", name: "H\u00e0 N\u1ed9i" },
  { id: 2, slug: "nau-an", name: "N\u1ea5u \u0103n" },
  { id: 9, slug: "travel", name: "Travel" },
];

test("matching ignores case and accents, d-stroke is d, and keeps the server's order", () => {
  assert.equal(L.fold("  \u0110\u00c0 L\u1ea1t "), "da lat");
  assert.deepEqual(L.suggest(TAGS, [], "da").map((x) => x.id), [4]);
  assert.deepEqual(L.suggest(TAGS, [], "HA NOI").map((x) => x.id), [7]);
  assert.deepEqual(L.suggest(TAGS, [], "a").map((x) => x.id), [5, 4, 7, 2, 9], "server order kept");
  assert.deepEqual(L.suggest(TAGS, [4, 7], "a").map((x) => x.id), [5, 2, 9], "tags already on the post are left out");
  assert.deepEqual(L.suggest(TAGS, [], "xyz"), []);
});

// slugify maps every emoji-only name to "untitled" and C, C++, C# to "c"; other scripts keep
// their letters (issue #245), so these share no slug by script alone.
const PARTY = { id: 11, slug: "untitled", name: "\u{1f389}" };
const CAKE = { id: 12, slug: "untitled-2", name: "\u{1f382}" };
const BALLOON = "\u{1f388}";
const C = { id: 13, slug: "c", name: "C" };

test("typed text names an existing tag by its name only (case, accents), never by slug", () => {
  assert.equal(L.exactTag(TAGS, "\u0111\u00e0 l\u1ea1t")?.id, 4);
  assert.equal(L.exactTag(TAGS, "Da Lat")?.id, 4);
  assert.equal(L.exactTag(TAGS, "\u0110\u00e0"), undefined);
  assert.equal(L.exactTag(TAGS, "   "), undefined);
  assert.equal(L.exactTag([PARTY, C], BALLOON), undefined, "same slug \"untitled\", another name: not that tag");
  assert.equal(L.exactTag([PARTY, C], "C++"), undefined, "same slug \"c\", another name: not that tag");
  assert.equal(L.exactTag([PARTY, C], "c")?.id, 13);
  assert.equal(L.takenBy(PARTY, BALLOON), "other");
  assert.equal(L.takenBy(C, "C#"), "other");
  assert.equal(L.takenBy(C, " c "), "use", "the same name holding the slug is that tag");
});

/**
 * A server's tags behind a fake Api: GET pages them all, POST refuses a held slug with 409 as the Worker does.
 * `racer`: slugs another writer takes just before this create (a tag of another name holds it).
 */
function tagServer(tags, racer = () => false) {
  const all = tags.map((x) => ({ ...x }));
  const posts = [];
  return {
    all,
    posts,
    async call(method, path, body) {
      if (method === "GET") return { ok: true, value: { tags: [...all].sort((a, b) => a.name.localeCompare(b.name)), next_cursor: null } };
      posts.push(body.slug);
      if (racer(body.slug)) all.push({ id: 900 + posts.length, slug: body.slug, name: `Racer ${posts.length}` });
      if (all.some((x) => x.slug === body.slug)) return { ok: false, error: { code: "store.conflict", status: 409, field: "slug" } };
      const made = { id: 100 + posts.length, slug: body.slug, name: body.name };
      all.push(made);
      return { ok: true, value: made };
    },
  };
}
function picker(api) {
  const el = document.createElement("div");
  document.body.replaceChildren(el);
  const got = { picked: [], said: "" };
  const p = L.mountTagPicker(el, {
    api, id: "tp", label: "Tags", create: true, offline: () => false, onChange: (tag) => got.picked.push(tag), onError: (text) => (got.said = text),
  });
  p.input.focus();
  got.options = () => [...el.querySelectorAll("[role=option]")].map((o) => o.textContent);
  got.enter = async (text) => {
    if (text !== undefined) {
      p.input.value = text;
      p.input.dispatchEvent(new win.Event("input"));
    }
    p.input.dispatchEvent(new win.KeyboardEvent("keydown", { key: "Enter" }));
    await new Promise((r) => setTimeout(r, 30));
  };
  return got;
}

test("picker: creating a tag on D1's daily limit says when it resets, not that the tag failed", async () => {
  const resets = Date.UTC(2026, 11, 2);
  const g = picker({ call: async (method) => (method === "GET" ? { ok: true, value: { tags: [], next_cursor: null } } : { ok: false, error: { code: "store.daily_limit", status: 503, resets_at: resets } }) });
  await g.enter("Brand new");
  const time = new Date(resets).toLocaleTimeString("en", { hour: "numeric", minute: "2-digit" });
  assert.equal(g.said, tx("admin.state.daily_limit", { time }));
  assert.deepEqual(g.picked, []);
});

test("picker: a name whose slug another tag holds never gets that tag; it offers the -2 address", async () => {
  const api = tagServer([PARTY, CAKE, C]);
  const g = picker(api);
  await g.enter(BALLOON);
  assert.deepEqual(g.picked, [], PARTY.name + " is never attached for " + BALLOON);
  assert.equal(g.said, tx("admin.tags.pick.slug_taken", { slug: "untitled", tag: PARTY.name }));
  assert.deepEqual(g.options(), [tx("admin.tags.pick.create_at", { slug: "untitled-2" })]);
  // Agreed: -2 is held by another name too (CAKE), so -3, as the server suffixes a post's slug.
  await g.enter();
  assert.deepEqual(api.posts, ["untitled", "untitled-2", "untitled-3"]);
  assert.deepEqual(g.picked.map((x) => [x.slug, x.name]), [["untitled-3", BALLOON]]);
  assert.equal(g.said, "");
  // Typed again: now it names a tag, so it is picked with no create (no duplicate of the name).
  await g.enter(` ${BALLOON} `);
  assert.equal(api.posts.length, 3);
  assert.equal(g.picked.at(-1).slug, "untitled-3");
});

test("picker: C++ is not C; Create with address c-2 makes it", async () => {
  const api = tagServer([C]);
  const g = picker(api);
  await g.enter("C++");
  assert.deepEqual(g.picked, []);
  assert.equal(g.said, tx("admin.tags.pick.slug_taken", { slug: "c", tag: "C" }));
  await g.enter();
  assert.deepEqual(g.picked.map((x) => [x.slug, x.name]), [["c-2", "C++"]]);
  // Another name typed after the message: the offer goes, a plain create again.
  await g.enter("C#");
  assert.equal(g.said, tx("admin.tags.pick.slug_taken", { slug: "c", tag: "C" }));
  assert.equal(g.picked.length, 1);
});

test("picker: a 409 from the same name (made meanwhile) is that tag; every suffix taken says so", async () => {
  const api = tagServer([C]);
  const g = picker(api);
  await new Promise((r) => setTimeout(r, 20));
  // Made elsewhere after the picker read the list: the list says it is new, the create says it exists.
  api.all.push({ id: 50, slug: "go", name: "Go" });
  await g.enter("go");
  assert.deepEqual(g.picked.map((x) => x.id), [50], "never a second Go");
  const full = tagServer([C, ...[2, 3, 4, 5, 6].map((n) => ({ id: 60 + n, slug: `c-${n}`, name: `Other ${n}` }))], (slug) => /^c-[a-z0-9]{6}$/.test(slug));
  const h = picker(full);
  await h.enter("C++");
  await h.enter();
  assert.deepEqual(h.picked, []);
  assert.equal(h.said, tx("admin.tags.pick.slug_all_taken", { name: "C++" }));
  assert.deepEqual(full.posts.slice(0, 6), ["c", "c-2", "c-3", "c-4", "c-5", "c-6"], "five numbered suffixes");
  assert.equal(full.posts.length, 9, "bounded: then three random tails");
  for (const s of full.posts.slice(6)) assert.match(s, /^c-[a-z0-9]{6}$/);
});

test("picker: a slug the server refuses (input.invalid) is one request and the plain create error", async () => {
  const api = tagServer([]);
  const call = api.call;
  api.call = async (method, path, body) => {
    if (method !== "POST") return call(method, path, body);
    api.posts.push(body.slug);
    return { ok: false, error: { code: "input.invalid", status: 400, field: "slug" } };
  };
  const g = picker(api);
  await g.enter("\u65e5\u672c");
  assert.equal(api.posts.length, 1);
  assert.equal(g.said, tx("admin.tags.pick.create_failed", { name: "\u65e5\u672c" }));
  assert.deepEqual(g.picked, []);
  // Same when the server says 409 for another reason than a held slug: no suffix tries.
  api.call = async (method, path, body) => {
    if (method !== "POST") return call(method, path, body);
    api.posts.push(body.slug);
    return { ok: false, error: { code: "input.invalid", status: 409, field: "slug" } };
  };
  await g.enter("\u6771\u4eac");
  assert.equal(api.posts.length, 2);
  assert.equal(g.said, tx("admin.tags.pick.create_failed", { name: "\u6771\u4eac" }));
});

test("picker: non-Latin names keep their letters in the slug; one slug, one tag", async () => {
  const api = tagServer([]);
  const g = picker(api);
  await g.enter("\u65e5\u672c");
  await g.enter("\u041c\u043e\u0441\u043a\u0432\u0430");
  assert.deepEqual(api.posts, ["\u65e5\u672c", "\u043c\u043e\u0441\u043a\u0432\u0430"]);
  assert.equal(g.said, "");
  // A long name is cut to the 64 chars a tag slug may have.
  await g.enter("\u4e2d".repeat(90));
  assert.equal([...api.posts.at(-1)].length, 64);
});

test("picker: seven emoji-only tags in a row are all created; the 7th gets a random tail (issue #245)", async () => {
  const api = tagServer([]);
  const g = picker(api);
  const names = ["\u{1f389}", "\u{1f382}", "\u{1f388}", "\u{1f381}", "\u{1f384}", "\u{1f383}", "\u{1f380}", "\u{1f386}"];
  for (const name of names) {
    await g.enter(name);
    // Every name after the first finds "untitled" held by another: the writer agrees to another address.
    if (g.picked.at(-1)?.name !== name) await g.enter();
    assert.equal(g.picked.at(-1)?.name, name, `${name} is created`);
  }
  const slugs = g.picked.map((x) => x.slug);
  assert.deepEqual(slugs.slice(0, 6), ["untitled", "untitled-2", "untitled-3", "untitled-4", "untitled-5", "untitled-6"]);
  for (const s of slugs.slice(6)) assert.match(s, /^untitled-[a-z0-9]{6}$/);
  assert.equal(new Set(slugs).size, names.length);
});

test("the tag list stops at 10 pages of 100 and says so only when tags are left", () => {
  assert.equal(L.TAG_PAGE * L.TAG_PAGES, 1000);
  assert.equal(L.capped(10, "next"), true);
  assert.equal(L.capped(10, null), false, "exactly 1,000: nothing past the cap");
  assert.equal(L.capped(3, null), false);
});

test("the picker reads pages only until 8 tags match, the list ends, or the cap", () => {
  assert.equal(L.SHOWN, 8);
  assert.equal(L.wantMore(0, 0, null, false), true, "nothing read yet");
  assert.equal(L.wantMore(3, 1, "c", false), true, "too few matches, pages left");
  assert.equal(L.wantMore(8, 1, "c", false), false, "enough to show");
  assert.equal(L.wantMore(3, 2, null, true), false, "the list ended");
  assert.equal(L.wantMore(3, 10, "c", false), false, "the cap");
  const many = Array.from({ length: 20 }, (_, i) => ({ id: i + 1, slug: `t${i}`, name: `Tag ${i}` }));
  assert.equal(L.suggest(many, [], "tag").length, 8, "at most 8 shown");
});

test("excerpt placeholder: the automatic excerpt, else the generic line; height in whole lines, 3 to 8", () => {
  assert.equal(L.excerptPlaceholder("Start of the post.", "generic"), "Start of the post.");
  assert.equal(L.excerptPlaceholder("  ", "generic"), "generic");
  assert.equal(L.excerptPlaceholder("", "generic"), "generic");
  assert.equal(L.excerptLines(0, 20), 3);
  assert.equal(L.excerptLines(80, 20), 4);
  assert.equal(L.excerptLines(82, 20), 5, "never a half line");
  assert.equal(L.excerptLines(57, 18.9), 3, "scrollHeight rounded up a pixel is not a new line");
  assert.equal(L.excerptLines(500, 20), 8);
});

test("meta: diff and merge of the fields a draft keeps", () => {
  const base = { tags: [1, 2], series_id: null, cover_media_id: 3, excerpt: "", word_goal: null };
  assert.deepEqual(M.diffFields({ ...base, tags: [1, 2] }, base), {});
  // The first tag is the primary one, so a reorder alone is a change and is sent in its order.
  assert.deepEqual(M.diffFields({ ...base, tags: [2, 1] }, base), { tags: [2, 1] }, "tag order counts");
  assert.deepEqual(M.diffFields({ ...base, series_id: 4, excerpt: "x" }, base), { series_id: 4, excerpt: "x" });
  assert.deepEqual(M.diffFields({ ...base, cover_media_id: null }, base), { cover_media_id: null });
  assert.deepEqual(M.applyMeta(base, { series_id: 4 }), { ...base, series_id: 4 });
  assert.deepEqual(M.applyMeta(base, { tags: ["x"], series_id: "2", excerpt: 5 }), base, "a malformed stored draft changes nothing");
  assert.deepEqual(M.applyMeta(base, undefined), base);
  const p = { title: "T", markdown: "b", tags: [1, 2], series_id: null, cover_media_id: 3, excerpt: "Auto text", excerpt_auto: true };
  assert.deepEqual(M.fieldsOf(p), base, "an automatic excerpt reads as empty");
  assert.equal(M.fieldsOf({ ...p, excerpt_auto: false }).excerpt, "Auto text");
  assert.equal(M.sameText(["T", "b", base], M.textOf(p)), true);
  assert.equal(M.sameText(["T", "b", { ...base, excerpt: "x" }], M.textOf(p)), false);
  assert.equal(M.sameText(["T", "b", base], undefined), false);
});

test("meta: the word goal is a field like the others; a stored draft's bad goal is ignored", () => {
  const base = { tags: [], series_id: null, cover_media_id: null, excerpt: "", word_goal: null };
  assert.deepEqual(M.diffFields({ ...base, word_goal: 1000 }, base), { word_goal: 1000 });
  assert.deepEqual(M.diffFields(base, { ...base, word_goal: 1000 }), { word_goal: null }, "clearing it is sent as null");
  const { word_goal: _, ...before } = base;
  assert.deepEqual(M.diffFields(before, base), {}, "fields kept before goals existed: no goal");
  assert.deepEqual(M.applyMeta(base, { word_goal: 250 }), { ...base, word_goal: 250 });
  assert.deepEqual(M.applyMeta({ ...base, word_goal: 9 }, { word_goal: null }), base);
  for (const bad of [0, -1, 1.5, "300", 1_000_001]) assert.deepEqual(M.applyMeta(base, { word_goal: bad }), base, `goal ${bad}`);
  assert.equal(M.fieldsOf({ tags: [], series_id: null, cover_media_id: null, excerpt: "", excerpt_auto: true, word_goal: 700 }).word_goal, 700);
  assert.equal(M.fieldsOf({ tags: [], series_id: null, cover_media_id: null, excerpt: "", excerpt_auto: true }).word_goal, null, "a list row has none");
});

test("meta: what an update and a create send", () => {
  const server = { tags: [1], series_id: 2, cover_media_id: null, excerpt: "Mine" };
  assert.deepEqual(M.fieldsInput(server, server), {}, "an unchanged written excerpt is not sent again");
  assert.deepEqual(M.fieldsInput({ ...server, excerpt: "" }, server), { excerpt: "" }, "clearing sends \"\" (automatic)");
  assert.deepEqual(M.fieldsInput({ ...server, series_id: null }, server), { series_id: null });
  assert.deepEqual(M.createFields(M.NO_FIELDS), {});
  assert.deepEqual(M.createFields({ ...M.NO_FIELDS, tags: [3], cover_media_id: 9 }), { tags: [3], cover_media_id: 9 });
});

test("a save refused while multilang is off says the post must be in the main language and where to turn it on", () => {
  const said = L.fieldSaveError({ code: "post.multilang_off", status: 409, field: "lang" });
  assert.equal(said, en["error.post.multilang_off"]);
  assert.match(said, /Settings > General > Language > Multiple languages/);
  assert.equal(L.fieldSaveError({ code: "store.conflict", status: 409, field: "lang" }), undefined);
});

test("an address another post already has says so, and links to that post when the server names it", () => {
  const e = { code: "store.conflict", status: 409, field: "slug", post_id: 42 };
  assert.equal(L.fieldSaveError(e), en["admin.editor.pub.slug_conflict"]);
  assert.deepEqual(L.slugTakenLink(e), { text: en["admin.editor.pub.slug_conflict_open"], href: "/admin/posts/42" });
  assert.equal(L.slugTakenLink({ ...e, post_id: undefined }), undefined, "no post named: the message alone");
  assert.equal(L.slugTakenLink({ code: "store.conflict", status: 409, field: "lang", post_id: 42 }), undefined, "only an address");
});
