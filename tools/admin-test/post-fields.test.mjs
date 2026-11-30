// The settings panel's post fields, pure parts: the tag picker's matching (web/admin/src/tags/logic.ts:
// case and accents, d-stroke = d, the server's order, how far it reads, the 1,000-tag cap), the excerpt
// placeholder and height in whole lines (editor/fields-logic.ts), and the field diff a draft keeps
// and an update sends (editor/meta.ts).
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/posts/1" });
for (const k of ["document", "location", "history", "Node", "HTMLElement", "addEventListener", "removeEventListener"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}

const root = new URL("../../", import.meta.url);
const out = await build({
  stdin: {
    contents: `export * from ${JSON.stringify(new URL("web/admin/src/tags/logic.ts", root).pathname)};
      export * from ${JSON.stringify(new URL("web/admin/src/editor/fields-logic.ts", root).pathname)};`,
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

test("typed text names an existing tag by name (case, accents) or by slug, else none (Create)", () => {
  assert.equal(L.exactTag(TAGS, "\u0111\u00e0 l\u1ea1t")?.id, 4);
  assert.equal(L.exactTag(TAGS, "Da Lat")?.id, 4);
  assert.equal(L.exactTag(TAGS, "Nau-an")?.id, 2, "same slug: a create would be refused, so it is that tag");
  assert.equal(L.exactTag(TAGS, "\u0110\u00e0"), undefined);
  assert.equal(L.exactTag(TAGS, "   "), undefined);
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
  const base = { tags: [1, 2], series_id: null, cover_media_id: 3, excerpt: "" };
  assert.deepEqual(M.diffFields({ ...base, tags: [2, 1] }, base), {}, "tag order does not count");
  assert.deepEqual(M.diffFields({ ...base, series_id: 4, excerpt: "x" }, base), { series_id: 4, excerpt: "x" });
  assert.deepEqual(M.diffFields({ ...base, cover_media_id: null }, base), { cover_media_id: null });
  assert.deepEqual(M.applyMeta(base, { series_id: 4 }), { ...base, series_id: 4 });
  assert.deepEqual(M.applyMeta(base, { tags: ["x"], series_id: "2", excerpt: 5 }), base, "a malformed stored draft changes nothing");
  assert.deepEqual(M.applyMeta(base, undefined), base);
  const p = { title: "T", markdown: "b", tags: [2, 1], series_id: null, cover_media_id: 3, excerpt: "Auto text", excerpt_auto: true };
  assert.deepEqual(M.fieldsOf(p), { ...base, tags: [2, 1] }, "an automatic excerpt reads as empty");
  assert.equal(M.fieldsOf({ ...p, excerpt_auto: false }).excerpt, "Auto text");
  assert.equal(M.sameText(["T", "b", base], M.textOf(p)), true);
  assert.equal(M.sameText(["T", "b", { ...base, excerpt: "x" }], M.textOf(p)), false);
  assert.equal(M.sameText(["T", "b", base], undefined), false);
});

test("meta: what an update and a create send", () => {
  const server = { tags: [1], series_id: 2, cover_media_id: null, excerpt: "Mine" };
  assert.deepEqual(M.fieldsInput(server, server), {}, "an unchanged written excerpt is not sent again");
  assert.deepEqual(M.fieldsInput({ ...server, excerpt: "" }, server), { excerpt: "" }, "clearing sends \"\" (automatic)");
  assert.deepEqual(M.fieldsInput({ ...server, series_id: null }, server), { series_id: null });
  assert.deepEqual(M.createFields(M.NO_FIELDS), {});
  assert.deepEqual(M.createFields({ ...M.NO_FIELDS, tags: [3], cover_media_id: 9 }), { tags: [3], cover_media_id: 9 });
});
