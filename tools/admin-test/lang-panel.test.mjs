// The post settings panel's Language and Translations sections (web/admin/src/editor/lang.ts), driven
// with a fake host in a stand-in DOM: which languages it offers to add, what an add sends, and its errors.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/posts/1" });
for (const k of ["document", "location", "history", "Node", "HTMLElement", "sessionStorage"]) {
  Object.defineProperty(globalThis, k, { value: win[k], configurable: true, writable: true });
}
const root = new URL("../../", import.meta.url);
const out = await build({ entryPoints: [new URL("web/admin/src/editor/lang.ts", root).pathname], bundle: true, write: false, format: "esm", logLevel: "silent" });
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const wait = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};
const full = { id: 1, lang: "vi", title: "Hello", markdown: "Body text", tags: [], cover_media_id: null, series_id: null, excerpt: "", excerpt_auto: true, version: 2, translation_group: 1 };
const tr = (id, lang, status = "published") => ({ id, lang, title: `T${id}`, status, slug: `t${id}` });

/** The editor's text as it is now: newer than the server's copy (`full`), so a copy made from the server's would show it. */
const editorText = ["Typed title", "Typed body, not saved yet", { tags: [3], series_id: 2, cover_media_id: 5, excerpt: "Typed excerpt", word_goal: null }];

/** Draws the panel for `post` on a blog of `languages`; `create` decides the answer to a new translation, `setLang` to a language change. */
async function panel({ translations = [], languages = ["en", "fr"], offline = false, create, setLang, unsaved = false } = {}) {
  const calls = [];
  const events = { setLang: [], follow: [] };
  const api = {
    async post() { throw new Error("the panel must not read the server copy"); },
    async call(method, path) { assert.equal(`${method} ${path}`, "GET /api/v1/settings"); return { ok: true, value: { settings: { site_languages: languages } } }; },
    async createPost(input) { calls.push(input); return create ? create(input) : { ok: true, value: { ...full, id: 9, lang: input.lang } }; },
    async updatePost() { throw new Error("a language change goes through the editor's save path, not a direct update"); },
  };
  const key = {};
  const box = document.createElement("div");
  document.body.replaceChildren(box);
  const draw = () => box.replaceChildren(...m.langSections({
    api, id: unsaved ? undefined : 1, lang: "vi", multi: () => true, offline: () => offline, status: "published", site: Promise.resolve({ lang: "vi", multilang: true }), post: { ...full, translations },
    text: () => editorText, follow: (l) => events.follow.push(l), setLang: async (l) => { events.setLang.push(l); return setLang ? setLang(l) : { post: { ...full, lang: l } }; },
  }, key, draw));
  draw();
  await wait();
  return { box, calls, events };
}
const adds = (box) => [...box.querySelectorAll(".lang-adds button[lang]")].map((b) => b.getAttribute("lang"));

test("one button per blog language that has no version yet", async () => {
  const { box } = await panel({ translations: [tr(2, "en")] });
  assert.deepEqual(adds(box), ["fr"], "vi is this post, en has a version");
  assert.equal(box.querySelectorAll(".trow").length, 2, "this post and one translation");
  assert.ok(box.querySelector("a.trow[href='/admin/posts/2']"), "a translation opens its editor");
});

test("a button creates a draft copy linked by translation_of, then opens it", async () => {
  const { box, calls } = await panel();
  box.querySelector(".lang-adds button[lang=en]").click();
  await wait();
  assert.equal(calls.length, 1);
  assert.equal(calls[0].lang, "en");
  assert.equal(calls[0].translation_of, 1);
  // Made of the editor's text, typed and unsaved included.
  assert.equal(calls[0].title, "Typed title");
  assert.equal(calls[0].markdown, "Typed body, not saved yet");
  assert.deepEqual([calls[0].tags, calls[0].series_id, calls[0].cover_media_id, calls[0].excerpt], [[3], 2, 5, "Typed excerpt"]);
  assert.ok(calls[0].slug, "the copy gets an address of its own");
  assert.equal(location.pathname, "/admin/posts/9");
});

test("another language opens a code field that refuses a bad code and sends a good one", async () => {
  const { box, calls } = await panel();
  const open = [...box.querySelectorAll(".lang-adds button")].at(-1);
  open.click();
  const field = () => box.querySelector("#pf-tr-code");
  assert.equal(box.querySelector("#pf-tr-other").hidden, false);
  field().value = "Portuguese!";
  [...box.querySelectorAll("#pf-tr-other button")][0].click();
  assert.equal(calls.length, 0);
  assert.ok(box.querySelector("#pf-tr-err").textContent.includes("admin.langs.code_bad"));
  field().value = "pt-BR";
  [...box.querySelectorAll("#pf-tr-other button")][0].click();
  await wait();
  assert.equal(calls[0].lang, "pt-br", "lower case");
});

test("a language that already has a version answers with a link to it", async () => {
  const { box } = await panel({ create: async () => ({ ok: false, error: { code: "store.conflict", status: 409, field: "lang", post_id: 5 } }) });
  box.querySelector(".lang-adds button[lang=en]").click();
  await wait();
  const err = box.querySelector("#pf-tr-err");
  assert.equal(err.hidden, false);
  assert.equal(err.querySelector("a").getAttribute("href"), "/admin/posts/5");
});

test("a group that just changed between post and page says to try again, not that the language exists", async () => {
  const { box } = await panel({ create: async () => ({ ok: false, error: { code: "store.conflict", status: 409, field: "translation_of" } }) });
  box.querySelector(".lang-adds button[lang=en]").click();
  await wait();
  const err = box.querySelector("#pf-tr-err");
  assert.ok(err.textContent.includes("admin.langs.kind_err"), err.textContent);
  assert.equal(err.querySelector("a"), null);
});

test("offline: the add buttons are disabled and the hint says why", async () => {
  const { box } = await panel({ offline: true });
  assert.ok([...box.querySelectorAll(".lang-adds button")].every((b) => b.disabled));
  assert.ok(box.querySelector("#pf-tr-hint").textContent.includes("admin.langs.offline"));
});

test("many languages: eight versions list as eight rows, and nothing is offered to add twice", async () => {
  const many = ["en", "fr", "de", "ja", "pt-br", "zh-hant", "es"].map((l, i) => tr(i + 2, l));
  const { box } = await panel({ translations: many, languages: ["en", "fr", "de", "ja", "pt-br", "zh-hant", "es", "it"] });
  assert.equal(box.querySelectorAll(".trow").length, 8);
  assert.deepEqual(adds(box), ["it"]);
});

test("this post's own row shows its real status", async () => {
  const { box } = await panel();
  assert.ok(box.querySelector(".trow.here .st.published"));
});

test("an invalid code, or a failed add, leaves what was typed in the field", async () => {
  const { box } = await panel({ create: async () => ({ ok: false, error: { code: "internal", status: 500 } }) });
  [...box.querySelectorAll(".lang-adds button")].at(-1).click();
  const val = () => box.querySelector("#pf-tr-code").value;
  box.querySelector("#pf-tr-code").value = "Portuguese!";
  box.querySelector("#pf-tr-code").dispatchEvent(new win.Event("input"));
  box.querySelector("#pf-tr-other button").click();
  assert.equal(val(), "Portuguese!", "kept after an invalid code");
  box.querySelector("#pf-tr-code").value = "pt-br";
  box.querySelector("#pf-tr-code").dispatchEvent(new win.Event("input"));
  box.querySelector("#pf-tr-other button").click();
  await wait();
  assert.ok(box.querySelector("#pf-tr-err").textContent.includes("admin.langs.failed"), "the failure is said");
  assert.equal(val(), "pt-br", "kept after a failed add");
});

test("the language select changes the language through the editor, and a taken one shows a link", async () => {
  const { box, events } = await panel({ languages: ["en", "fr"], setLang: async () => ({ taken: 5 }) });
  const sel = box.querySelector("#pf-lang");
  sel.value = "en";
  sel.dispatchEvent(new win.Event("change"));
  await wait();
  assert.deepEqual(events.setLang, ["en"]);
  const err = box.querySelector("#pf-lang-err");
  assert.equal(err.hidden, false);
  assert.equal(err.querySelector("a").getAttribute("href"), "/admin/posts/5");
});

test("a post that does not exist yet keeps the chosen language for its first save and tells the editor", async () => {
  const { box, events } = await panel({ unsaved: true });
  const sel = box.querySelector("#pf-lang");
  sel.value = "fr";
  sel.dispatchEvent(new win.Event("change"));
  await wait();
  assert.deepEqual(events.follow, ["fr"]);
  assert.deepEqual(events.setLang, [], "nothing to update yet");
});

test("code field: an Enter that belongs to an input method sends nothing", async () => {
  const { box, calls } = await panel();
  [...box.querySelectorAll(".lang-adds button")].at(-1).click();
  const field = box.querySelector("#pf-tr-code");
  field.value = "pt-BR";
  for (const ime of [{ isComposing: true }, { keyCode: 229 }]) field.dispatchEvent(new win.KeyboardEvent("keydown", { key: "Enter", cancelable: true, ...ime }));
  await wait();
  assert.equal(calls.length, 0);
});
