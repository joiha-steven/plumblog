// The first-run checklist on Posts (web/admin/src/onboarding.ts) in happy-dom against a fake Api:
// which steps the site finishes by itself, dismissing a step, hiding the list, and a writer seeing nothing.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/" });
for (const k of ["document", "Node", "HTMLElement", "addEventListener", "removeEventListener", "requestAnimationFrame", "localStorage"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
Object.defineProperty(globalThis, "location", { value: win.location, configurable: true, writable: true });
Object.defineProperty(globalThis, "navigator", { value: { onLine: true }, configurable: true, writable: true });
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

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { onboarding } from ${JSON.stringify(src("onboarding.ts"))};
      export { takeCounts, currentCounts, onNavData } from ${JSON.stringify(src("sidenav.ts"))};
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

const tick = () => new Promise((r) => setTimeout(r, 0));
const settle = async () => {
  for (let i = 0; i < 6; i++) await tick();
};
let hidden = 0;
const COUNTS = (posts) => ({ draft: posts, scheduled: 0, published: 0, trashed: 0, cap: 1000 });

/** A new owner's site by default: no title, no language chosen, no post. */
async function mount({ settings = {}, posts = 0, forbidden = false, user = 1 } = {}) {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en }, async () => ({ messages: {}, fallback: {} }));
  m.takeCounts(COUNTS(posts));
  const api = { call: async () => (forbidden ? { ok: false, error: { code: "auth.forbidden", status: 403 } } : { ok: true, value: { settings } }) };
  const made = m.onboarding(api, { user, newPost: () => Object.assign(document.createElement("button"), { textContent: "New post", className: "newpost" }), nav: { counts: m.currentCounts, onData: m.onNavData }, afterHide: () => hidden++ });
  const card = made.el;
  document.body.replaceChildren(card);
  made.live();
  await settle();
  return card;
}
const titles = (card) => [...card.querySelectorAll(".onb-step strong")].map((e) => e.firstChild.textContent);

test("a new owner sees all six steps open, with where each one goes", async () => {
  localStorage.clear();
  const card = await mount({ settings: { site_lang: "" } });
  assert.equal(card.hidden, false);
  assert.deepEqual(titles(card), ["Name your site", "Pick your language", "Write your first post", "Use your own domain", "Connect an AI", "Back up your blog"]);
  assert.equal(card.querySelector(".onb-head .hint").textContent, "0 of 6 done");
  assert.equal(card.querySelectorAll(".onb-step.done").length, 0);
  assert.ok(card.querySelector(".newpost"), "the post step offers New post");
  const hrefs = [...card.querySelectorAll(".onb-act a")].map((a) => a.getAttribute("href"));
  assert.deepEqual(hrefs, ["/admin/settings", "/admin/settings", "https://github.com/joiha-steven/plumblog/blob/main/guides/setup.md", "https://github.com/joiha-steven/plumblog/blob/main/guides/connect.md", "https://github.com/joiha-steven/plumblog/blob/main/guides/backup.md"]);
  assert.equal(card.querySelector(".onb-step:last-child code").textContent, "blog backup");
  assert.equal(card.querySelectorAll(".onb-act button.ib").length, 6, "every open step can be skipped");
});

test("a title, a language and a post finish their steps by themselves", async () => {
  localStorage.clear();
  const card = await mount({ settings: { site_title: "My blog", site_lang: "en" }, posts: 2 });
  assert.equal(card.querySelectorAll(".onb-step.done").length, 3);
  assert.equal(card.querySelector(".onb-head .hint").textContent, "3 of 6 done");
  assert.equal(card.querySelectorAll(".onb-act button.ib").length, 3, "a finished step has nothing to skip");
  assert.match(card.querySelector(".onb-step.done").textContent, /done/);
});

test("skipping a step removes it and is remembered; skipping them all removes the list", async () => {
  localStorage.clear();
  let card = await mount();
  card.querySelector(".onb-act button.ib").click();
  assert.equal(titles(card).includes("Name your site"), false);
  assert.equal(titles(card).length, 5);
  card = await mount();
  assert.equal(titles(card).includes("Name your site"), false, "still skipped after a reload");
  while (!card.hidden) card.querySelector(".onb-act button.ib").click();
  assert.equal(card.hidden, true);
  card = await mount();
  assert.equal(card.hidden, true, "and it stays away");
});

test("Hide this list hides it for good, for that person only", async () => {
  localStorage.clear();
  let card = await mount();
  card.querySelector(".onb-head .linkbtn").click();
  assert.equal(card.hidden, true);
  card = await mount();
  assert.equal(card.hidden, true);
  card = await mount({ user: 2 });
  assert.equal(card.hidden, false, "another owner still sees it");
});

test("a person who cannot read settings gets no list", async () => {
  localStorage.clear();
  const card = await mount({ forbidden: true });
  assert.equal(card.hidden, true);
});

test("a settings read that throws leaves the list hidden and logs, it does not break the screen", async () => {
  localStorage.clear();
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en }, async () => ({ messages: {}, fallback: {} }));
  m.takeCounts(COUNTS(0));
  const errs = console.error;
  const logged = [];
  console.error = (...a) => logged.push(a);
  try {
    const card = m.onboarding({ call: async () => Promise.reject(new Error("boom")) }, { user: 1, newPost: () => document.createElement("button"), nav: { counts: m.currentCounts, onData: m.onNavData }, afterHide: () => hidden++ }).el;
    document.body.replaceChildren(card);
    await settle();
    assert.equal(card.hidden, true);
    assert.equal(logged.length, 1, "logged once");
  } finally {
    console.error = errs;
  }
});

test("a finished site (title, language, a post) still shows the rest until dismissed, and dismissing all hides it", async () => {
  localStorage.clear();
  const card = await mount({ settings: { site_title: "Tea", site_lang: "en" }, posts: 3 });
  assert.equal(card.hidden, false);
  assert.deepEqual(titles(card).length, 6, "three done, three open");
  for (let i = 0; i < 3; i++) card.querySelector(".onb-act button.ib").click();
  assert.equal(card.hidden, true);
});

const fk = () => document.activeElement?.dataset?.fk;
const skipBtn = (card, step) => card.querySelector(`[data-fk="skip:${step}"]`);

test("a site with no language row counts as having chosen one: Settings shows the default as in use", async () => {
  localStorage.clear();
  const card = await mount({ settings: { site_title: "Tea" } });
  assert.ok([...card.querySelectorAll(".onb-step.done strong")].some((e) => e.firstChild.textContent === "Pick your language"));
});

test("skipping a step moves focus to the next step's dismiss button, and to the title after the last", async () => {
  localStorage.clear();
  const card = await mount({ settings: { site_lang: "" } });
  skipBtn(card, "site").focus();
  skipBtn(card, "site").click();
  assert.equal(fk(), "skip:lang");
  for (const step of ["lang", "post", "domain", "mcp"]) skipBtn(card, step).click();
  skipBtn(card, "backup").focus();
  // Backup is the last open step: focus goes to the title; all dismissed hides the card and hands focus on.
  const before = hidden;
  skipBtn(card, "backup").click();
  assert.equal(card.hidden, true);
  assert.equal(hidden, before + 1, "the list is told to take focus");
});

test("a repaint keeps focus on the same control", async () => {
  localStorage.clear();
  const card = await mount({ settings: { site_lang: "" } });
  skipBtn(card, "domain").focus();
  m.takeCounts(COUNTS(1)); // the sidebar data lands: the card redraws
  await settle();
  assert.equal(fk(), "skip:domain");
  assert.ok(document.activeElement.isConnected);
});

test("dismissing the last open step stores the list as hidden, so the chunk is not loaded again", async () => {
  localStorage.clear();
  const card = await mount({ settings: { site_lang: "" } });
  while (!card.hidden) card.querySelector(".onb-act button.ib").click();
  assert.equal(JSON.parse(localStorage.getItem("pb.onboarding.1")).hidden, true);
});

test("Hide this list hands focus back to the list", async () => {
  localStorage.clear();
  const card = await mount();
  const before = hidden;
  card.querySelector("[data-fk=hide]").click();
  assert.equal(hidden, before + 1);
});

test("skipping the last step in the list, with earlier ones still open, puts focus on the title", async () => {
  localStorage.clear();
  const card = await mount({ settings: { site_lang: "" } });
  skipBtn(card, "backup").focus();
  skipBtn(card, "backup").click();
  assert.equal(fk(), "title");
});

test("the card is drawn as it will show before it is placed: ready settles after the settings and the post count", async () => {
  localStorage.clear();
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en }, async () => ({ messages: {}, fallback: {} }));
  // No post count yet: the card must wait for it, or the post step would redraw (and the list move) later.
  const made = m.onboarding({ call: async () => ({ ok: true, value: { settings: { site_title: "Tea", site_lang: "en" } } }) }, { user: 1, newPost: () => document.createElement("button"), nav: { counts: () => undefined, onData: () => undefined }, afterHide: () => undefined });
  let done = false;
  void made.ready.then(() => (done = true));
  await settle();
  assert.equal(done, false, "not ready without the post count");
  assert.equal(made.el.hidden, true, "and nothing drawn yet");
});
