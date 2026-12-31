// The import screen in happy-dom, over the engine tests' site, database and locks: real file, real
// converter, real engine; only the blog, the clock and the browser's stores are stand-ins.
import { readFileSync } from "node:fs";
import { build } from "esbuild";
import { Window } from "happy-dom";
import { world } from "./import-world.mjs";

const win = new Window({ url: "http://localhost/admin/settings/import" });
for (const k of ["document", "Node", "HTMLElement", "addEventListener", "removeEventListener", "dispatchEvent", "requestAnimationFrame"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
Object.defineProperty(globalThis, "location", { value: win.location, configurable: true, writable: true });
export const nav = { onLine: true, clipboard: { writeText: async (text) => void (nav.copied = text) } };
Object.defineProperty(globalThis, "navigator", { value: nav, configurable: true, writable: true });
document.documentElement.lang = "en";
export { win };

/** A locale file as the admin gets it: `a.b.c` to its text. */
export function texts(lang) {
  const out = {};
  let section = "";
  const un = (s) => JSON.parse(`"${s}"`);
  for (const line of readFileSync(new URL(`../../locales/${lang}.toml`, import.meta.url), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = (.*)$/.exec(line);
    if (!kv) continue;
    if (kv[2].startsWith("{")) for (const [, form, text] of kv[2].matchAll(/(\w+) = "((?:[^"\\]|\\.)*)"/g)) out[`${section}.${kv[1]}.${form}`] = un(text);
    else if (/^"(?:[^"\\]|\\.)*"$/.test(kv[2])) out[`${section}.${kv[1]}`] = un(kv[2].slice(1, -1));
  }
  return out;
}

const root = new URL("../../", import.meta.url);
const src = (f) => JSON.stringify(new URL(`web/admin/src/${f}`, root).pathname);
const out = await build({
  stdin: {
    contents: `export { mountImport } from ${src("importer/index.ts")};
      export { Session } from ${src("importer/session.ts")};
      export { readFacts } from ${src("importer/facts.ts")};
      export * as words from ${src("importer/words.ts")};
      export * as report from ${src("importer/report.ts")};
      export { importLive } from ${src("import-live.ts")};
      export { settingsNav } from ${src("settings.ts")};
      export { signOutFlow } from ${src("auth/account.ts")};
      export { initI18n } from ${src("i18n.ts")};
      export { session as signIn } from ${src("api/client.ts")};
      export { loadExtra, closePop } from ${src("ui.ts")};`,
    resolveDir: new URL("tools/", root).pathname,
    loader: "ts",
  },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  nodePaths: [new URL("tools/node_modules", root).pathname],
});
export const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
await m.loadExtra();

export const speak = (lang) => {
  const messages = texts(lang);
  m.initI18n({ nonce: "", site: "S", lang, langs: ["en", "vi"] }, { messages, fallback: messages }, async () => ({ messages: {}, fallback: {} }));
  return messages;
};
export const en = speak("en");

/** What the blog answers besides what the engine asks. */
function lists(w) {
  w.settings = { site_lang: "en", cloudflare_plan: "free" };
  w.webhooks = [];
  const { api } = w.site;
  const { call } = api;
  api.call = (method, path, body) => {
    const url = new URL(path, "http://x");
    if (method !== "GET" || !["/api/v1/settings", "/api/v1/webhooks", "/api/v1/posts"].includes(url.pathname)) return call(method, path, body);
    w.site.asked.push([method, path]);
    if (w.refuse) return Promise.resolve(w.refuse);
    const value = url.pathname.endsWith("settings") ? { settings: w.settings } : url.pathname.endsWith("webhooks") ? { webhooks: w.webhooks } : { posts: w.site.posts.map((p) => ({ ...p })), next_cursor: null };
    return Promise.resolve({ ok: true, value });
  };
}

const tick = () => new Promise((r) => setTimeout(r, 0));
/** Waits until `see` gives something, and gives it back. */
export async function until(see, what = "it") {
  for (let i = 0; i < 4000; i++) {
    const got = see();
    if (got) return got;
    await tick();
  }
  throw new Error(`never saw ${what}: ${document.body.textContent}`);
}

/** A blog, a file and the import's screen; `signIn.expired` counts how often the page would have gone to sign in. */
export async function screen(t, o = {}) {
  const w = world(t, o);
  lists(w);
  w.expired = 0;
  const gone = () => void w.expired++;
  m.signIn.expired = gone;
  w.givenBack = () => m.signIn.expired === gone;
  document.body.replaceChildren();
  m.closePop(false);
  nav.onLine = true;
  delete nav.copied;
  w.box = document.createElement("div");
  document.body.append(w.box);
  const all = [];
  w.session = () => {
    const s = new m.Session({ api: w.site.api, locks: w.locks, now: w.clock.now, sleep: w.clock.sleep });
    all.push(s);
    return s;
  };
  w.s = w.session();
  w.show = () => m.mountImport(w.box, w.site.api, w.s);
  w.show();
  w.text = () => w.box.textContent;
  w.button = (name) => [...document.querySelectorAll("button")].find((b) => b.textContent === name && !b.closest("[hidden]"));
  w.press = (name) => (w.button(name) ?? assertButton(name)).click();
  w.sees = (text) => until(() => w.text().includes(text), JSON.stringify(text));
  w.at = (at) => until(() => w.s.stage.at === at, at);
  w.phase = (phase) => until(() => w.s.stage.at === "run" && w.s.stage.now.phase === phase, phase);
  t.after(() => {
    // An unfinished one would hold the page in the next test.
    for (const s of all) s.leave()(true);
    w.box.remove();
    for (const x of document.querySelectorAll(".toast")) x.remove();
  });
  await until(() => w.button("Choose file") || w.button("Choose the same file"), "the first step");
  return w;
}
const assertButton = (name) => {
  throw new Error(`no button ${name}: ${[...document.querySelectorAll("button")].map((b) => b.textContent).join(" | ")}`);
};
/** Up to the running import. */
export async function begun(w) {
  void w.s.choose(w.file);
  await w.at("preview");
  w.press([...document.querySelectorAll("button")].map((b) => b.textContent).find((x) => x.startsWith("Import ")));
}
/** Turns a switch of the preview. */
export const flip = (key, on) => {
  const box = document.getElementById(`imp-keep-${key}`);
  box.checked = on;
  box.dispatchEvent(new win.Event("change"));
  return box;
};
/** Catches the timers of a second and more, which a test then fires by hand: `{ ms, fire }`, the latest last. */
export function timers(t) {
  const real = { set: globalThis.setTimeout, clear: globalThis.clearTimeout };
  const held = [];
  globalThis.setTimeout = (f, ms, ...rest) => {
    if (!(ms >= 1000)) return real.set(f, ms, ...rest);
    const one = { ms, fire: () => (held.splice(held.indexOf(one), 1), f()) };
    held.push(one);
    return one;
  };
  globalThis.clearTimeout = (id) => (held.includes(id) ? void held.splice(held.indexOf(id), 1) : real.clear(id));
  t.after(() => ((globalThis.setTimeout = real.set), (globalThis.clearTimeout = real.clear)));
  return held;
}
/** Whether the page may go without the browser asking. */
export const leaves = () => win.dispatchEvent(new win.Event("beforeunload", { cancelable: true }));
