// The editor's early post GET and read-only frame (web/admin/src/main.ts `editor`, editor/frame.ts):
// the post is asked for once, at boot beside `me`, and the editor reads that very answer; every
// failed answer ends in the screen it ended in before the frame; the frame paints before the
// editor chunk is in, keeps keys from doing anything, hands its place over, and stays with Try
// again when the editor chunk fails. The real entry runs in happy-dom (as chunk-retry.test.mjs);
// boot.ts is replaced, and the editor chunk is a module this test holds back, fails or lets in.
// happy-dom has no indexedDB: no draft can exist, so the frame draws the post (`shown` below). The
// local draft cases need a real browser: tools/worker-test/editor-frame.test.mjs.
// Box metrics, typing and the caret need a real browser: tools/worker-test/editor-frame.test.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import { build } from "esbuild";
import { Window } from "happy-dom";

const root = new URL("../../", import.meta.url).pathname;
const win = new Window({ url: "http://localhost/admin/" });
for (const k of ["document", "Node", "HTMLElement", "Element", "addEventListener", "removeEventListener", "getComputedStyle", "requestAnimationFrame", "matchMedia", "MutationObserver"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
// Each test is a page load of its own: the window listeners of the loads before it (popstate,
// online) are dropped, so an in-app navigation reaches this page's router only.
const listeners = [];
globalThis.addEventListener = (...a) => {
  listeners.push(a);
  win.addEventListener(...a);
};
/** Animation frames: on the next tick, or queued while `raf.held` until the test runs them (`frame()`). */
const raf = { held: false, queue: [] };
globalThis.requestAnimationFrame = (cb) => (raf.held ? raf.queue.push(cb) : setTimeout(cb, 0), 1);
/** One animation frame: the callbacks queued so far (those they queue wait for the next). */
const animationFrame = () => raf.queue.splice(0).forEach((cb) => cb(0));
const nav = { onLine: true };
Object.defineProperty(globalThis, "navigator", { value: nav, configurable: true, writable: true });

const page = { path: "/admin/", reloads: 0, assigned: [] };
Object.defineProperty(globalThis, "location", {
  value: {
    get pathname() {
      return page.path;
    },
    get href() {
      return `http://localhost${page.path}`;
    },
    search: "",
    origin: "http://localhost",
    reload: () => void page.reloads++,
    assign: (u) => void page.assigned.push(u),
  },
  configurable: true,
  writable: true,
});

const ME = { id: 1, role: "owner", login: "o", display_name: "O", slug: "o", email: "o@x" };
const POST = { id: 7, title: "A title", markdown: "First line.\n\n## A heading\nLast line.", status: "draft", lang: "en", tags: [], tag_names: [] };

/** Per test: how `me` and the post answer, and every request made. */
let api;
const reset = (over = {}) => {
  api = { calls: [], me: 200, post: 200, meGate: null, ...over };
};
const reply = (status, body) => new Response(JSON.stringify(body), { status });
globalThis.fetch = async (path, init) => {
  const p = String(path);
  api.calls.push(`${init?.method ?? "GET"} ${p}`);
  if (p === "/api/auth/me") {
    if (api.meGate) await api.meGate;
    if (api.me === "offline") throw new TypeError("Failed to fetch");
    if (api.me === 500) return reply(500, { error: "internal" });
    return api.me === 200 ? reply(200, { user: ME }) : reply(401, { error: "auth.unauthenticated" });
  }
  if (p === "/api/v1/posts/7") {
    if (api.post === "offline") throw new TypeError("Failed to fetch");
    if (api.post === 200) return reply(200, POST);
    if (api.post === "odd") return reply(200, { ...POST, markdown: 42 });
    const code = { 401: "auth.unauthenticated", 403: "auth.forbidden", 404: "post.not_found" }[api.post];
    return reply(api.post, { error: code });
  }
  if (p.startsWith("/api/v1/posts?")) return reply(200, { posts: [], next_cursor: null, counts: null });
  if (p === "/api/v1/settings" && api.settings) return reply(200, { settings: api.settings });
  return reply(200, {});
};

/** The editor chunk, as this test lets it in: held until `release`, or failing as a gone chunk does. */
const ed = { gate: Promise.resolve(), release: () => {}, fail: false, mounts: [], mountGate: Promise.resolve(), imported: 0, direct: 0 };
globalThis.__ed = ed;
const hold = () => {
  ed.gate = new Promise((r) => (ed.release = r));
};
const EDITOR = `
globalThis.__ed.imported++;
await globalThis.__ed.gate;
if (globalThis.__ed.fail) throw new TypeError("Failed to fetch dynamically imported module");
// As index.ts does: some awaits (drafts in IndexedDB), then the frame's state is read at the swap.
export async function mountEditor(o) {
  await globalThis.__ed.mountGate;
  globalThis.__ed.mounts.push({ ...o, start: o.start?.() });
  const el = document.createElement("div");
  el.className = "ed-mounted";
  o.root.replaceChildren(el);
}
// index.ts openDirect, as far as main.ts sees it: the editor without its frame.
export async function openDirect(c) {
  globalThis.__ed.direct++;
  const r = c.id === undefined ? undefined : await c.api.post(c.id);
  await mountEditor({ ...c, post: r?.value });
}`;

const STUB = `
export const readBoot = () => ({ lang: "en", langs: ["en"], site: "S", nonce: "" });
export const loadText = async () => ({
  messages: { "admin.state.retry": "Try again", "admin.state.network_title": "No connection", "admin.state.error_title": "Something went wrong", "admin.state.error_hint": "Code {code}" },
  fallback: {},
});
export const areaUrl = (lang, area) => "/admin/i18n/" + lang + "/" + area + ".js";
export async function loadAreaText() {
  return { messages: { "admin.editor.loading": "Loading the editor", "admin.editor.title_label": "Title" }, fallback: {} };
}`;
const out = await build({
  entryPoints: [`${root}web/admin/src/main.ts`],
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  define: { MOCK: "false" },
  nodePaths: [`${root}tools/node_modules`],
  plugins: [
    {
      name: "stubs",
      setup: (b) => {
        b.onLoad({ filter: /web\/admin\/src\/boot\.ts$/ }, () => ({ contents: STUB, loader: "js" }));
        // Left out of the bundle: a module of its own per page load, so it can wait and fail like a chunk.
        // main.ts and editor/frame.ts both import it.
        b.onResolve({ filter: /^\.\/(editor\/)?index$/ }, (a) => (/src\/(main|editor\/frame)\.ts$/.test(a.importer) ? { path: "__EDITOR__", external: true } : undefined));
        // A frame chunk that never answers, when a test asks for one.
        b.onLoad({ filter: /web\/admin\/src\/editor\/frame\.ts$/ }, async (a) => ({
          contents: `if (globalThis.__frameHangs) await new Promise(() => {});\nif (globalThis.__frameFails) throw new TypeError("Failed to fetch dynamically imported module");\n${readFileSync(a.path, "utf8")}`,
          loader: "ts",
        }));
      },
    },
  ],
});
const code = out.outputFiles[0].text;

const tick = () => new Promise((r) => setTimeout(r, 0));
const settle = async () => {
  for (let i = 0; i < 30; i++) await tick();
};
let run = 0;
const logged = [];
const quiet = async (f) => {
  const log = [console.error, console.warn];
  console.error = console.warn = (...a) => void logged.push(a.map(String).join(" "));
  try {
    return await f();
  } finally {
    [console.error, console.warn] = log;
  }
};
/** One page load of the real entry at `path`. */
async function open(path) {
  page.path = path;
  page.reloads = 0;
  page.assigned = [];
  ed.mounts = [];
  ed.imported = 0;
  ed.direct = 0;
  document.body.replaceChildren();
  for (const a of listeners.splice(0)) win.removeEventListener(...a);
  const n = run++;
  const editorUrl = `data:text/javascript;base64,${Buffer.from(`${EDITOR}\n//${n}`).toString("base64")}`;
  await quiet(async () => {
    await import(`data:text/javascript;base64,${Buffer.from(`${code.replaceAll("__EDITOR__", editorUrl)}\n//${n}`).toString("base64")}`);
    await settle();
  });
}
/** An in-app navigation (a link click or Back: the router's popstate path, render() without a page load). */
const go = async (path) => {
  page.path = path;
  await quiet(async () => {
    window.dispatchEvent(new win.PopStateEvent("popstate"));
    await settle();
  });
};
const postGets = () => api.calls.filter((c) => c === "GET /api/v1/posts/7").length;
const alertText = () => document.querySelector("[role=alert]")?.textContent ?? "";
const retryButton = () => [...document.querySelectorAll("[role=alert] button")].find((b) => b.textContent === "Try again");

test("leaving the edit route before `me` answers drops the early answer: a later open asks again", async () => {
  reset();
  let answerMe;
  api.meGate = new Promise((r) => (answerMe = r));
  ed.gate = Promise.resolve();
  const loading = open("/admin/posts/7");
  await settle();
  assert.equal(postGets(), 1, "asked at boot");
  // Another post's editor (a list screen would need list fixtures): any route but post 7's.
  page.path = "/admin/posts/8";
  window.dispatchEvent(new win.PopStateEvent("popstate"));
  answerMe();
  await loading;
  await settle();
  page.path = "/admin/posts/7";
  window.dispatchEvent(new win.PopStateEvent("popstate"));
  await quiet(settle);
  assert.equal(postGets(), 2, "the post is read again, not the boot-time copy");
  assert.equal(ed.mounts.at(-1).post.title, POST.title);
});

for (const [what, failure] of [
  ["offline", "offline"],
  ["a 500", 500],
]) {
  test(`\`me\` ${what}, then Try again: the post is asked for again and the editor opens`, async () => {
    reset({ me: failure, post: "offline" });
    ed.gate = Promise.resolve();
    await open("/admin/posts/7");
    assert.ok(retryButton(), "the failed state with Try again");
    assert.equal(postGets(), 1);
    assert.equal(ed.mounts.length, 0);
    api.me = 200;
    api.post = 200;
    await quiet(async () => {
      retryButton().click();
      await settle();
    });
    assert.equal(postGets(), 2, "not the early answer from before the failure");
    assert.equal(ed.mounts.length, 1, "the editor opens");
    assert.equal(ed.mounts[0].post.title, POST.title);
  });
}

test("scroll and a click while the editor is mounting (before the swap) are kept", async () => {
  reset();
  hold();
  let swap;
  ed.mountGate = new Promise((r) => (swap = r));
  try {
    await open("/admin/posts/7");
    const frame = document.querySelector("[data-frame]");
    assert.ok(frame);
    ed.release();
    await settle();
    assert.equal(ed.mounts.length, 0, "mountEditor started, not swapped yet");
    frame.querySelector(".ed-write").scrollTop = 200;
    frame.querySelector(".title-in").click();
    swap();
    await settle();
    assert.equal(ed.mounts.length, 1);
    assert.deepEqual(ed.mounts[0].start, { shown: { title: POST.title, body: POST.markdown }, scroll: 200, title: true });
  } finally {
    ed.mountGate = Promise.resolve();
  }
});

test("a frame chunk that never answers does not hold the editor back", async () => {
  reset();
  ed.gate = Promise.resolve();
  globalThis.__frameHangs = true;
  try {
    await open("/admin/posts/7");
    assert.equal(ed.mounts.length, 0, "waits a bounded time for the frame");
    await new Promise((r) => setTimeout(r, 3100));
    await settle();
    assert.equal(ed.direct, 1, "then the editor chunk opens it alone");
    assert.equal(ed.mounts.length, 1, "the editor mounted without the frame");
    assert.equal(ed.mounts[0].post.title, POST.title);
    assert.equal(ed.mounts[0].start, undefined);
  } finally {
    globalThis.__frameHangs = false;
  }
});

test("edit route: the editor chunk starts in the animation frame after the frame's first paint", async () => {
  reset();
  raf.held = true;
  try {
    await open("/admin/posts/7");
    assert.ok(document.querySelector("[data-frame]"), "the frame is drawn");
    assert.equal(ed.imported, 0, "not with the frame, nor at boot");
    animationFrame(); // the frame that paints the text
    await settle();
    assert.equal(ed.imported, 0, "not before that paint");
    animationFrame(); // the next one
    await settle();
    assert.equal(ed.imported, 1, "started right after it");
    assert.equal(ed.mounts.length, 1);
  } finally {
    raf.held = false;
    animationFrame();
  }
});

// Changed with the requirement (2026-12-01): a new post used to start its chunk at once; measured,
// that kept it on the LCP path, so /new now waits for the frame's paint like a post.
test("new post: the editor chunk starts in the animation frame after the frame's first paint, not at boot", async () => {
  reset();
  raf.held = true;
  try {
    await open("/admin/posts/new");
    assert.ok(document.querySelector("[data-frame] .cm-placeholder"), "the frame's placeholder is drawn");
    assert.equal(ed.imported, 0, "not at boot, nor with the frame");
    animationFrame();
    await settle();
    assert.equal(ed.imported, 0, "not before that paint");
    animationFrame();
    await settle();
    assert.equal(ed.imported, 1, "started right after it");
    assert.equal(ed.mounts.length, 1);
  } finally {
    raf.held = false;
    animationFrame();
  }
});

test("the frame chunk fails: the editor chunk opens the post alone", async () => {
  reset();
  globalThis.__frameFails = true;
  try {
    await open("/admin/posts/7");
    assert.equal(ed.direct, 1);
    assert.equal(ed.mounts.length, 1);
    assert.equal(ed.mounts[0].post.title, POST.title);
    // One GET (the boot-time answer read by the real openDirect): tools/worker-test/editor-frame.
  } finally {
    globalThis.__frameFails = false;
  }
});

test("edit route: the post is asked for at boot beside `me`, and only once", async () => {
  reset();
  let answerMe;
  api.meGate = new Promise((r) => (answerMe = r));
  hold();
  const loading = open("/admin/posts/7");
  await settle();
  assert.ok(api.calls.includes("GET /api/auth/me"));
  assert.equal(postGets(), 1, "asked before `me` answered");
  answerMe();
  await loading;
  await settle();
  ed.release();
  await settle();
  assert.equal(ed.mounts.length, 1, "the editor mounted");
  assert.equal(ed.mounts[0].post.title, POST.title, "with the early answer");
  assert.equal(postGets(), 1, "one request, never two");
});

test("new post: only the site language is asked for beyond `me`, and the editor is written in it", async () => {
  reset({ settings: { site_lang: "vi" } });
  ed.gate = Promise.resolve();
  await open("/admin/posts/new");
  assert.deepEqual(api.calls.filter((c) => c.includes("/api/v1/")), ["GET /api/v1/settings"]);
  assert.equal(ed.mounts.length, 1);
  assert.equal(ed.mounts[0].post, undefined);
  assert.equal(ed.mounts[0].lang, "vi", "the site's main language, not the admin's (en)");
});

test("new post: a site language that cannot be read falls back to the admin's, and the editor still opens", async () => {
  reset();
  ed.gate = Promise.resolve();
  await open("/admin/posts/new");
  assert.equal(ed.mounts.length, 1);
  assert.equal(ed.mounts[0].lang, "en");
});

test("the frame of a new post carries the site language; an existing post keeps its own, and both learn if multiple languages is on", async () => {
  reset({ settings: { site_lang: "vi" } });
  hold();
  await open("/admin/posts/new");
  assert.equal(document.querySelector("[data-frame] .fr-content").getAttribute("lang"), "vi");
  ed.release();
  await settle();
  reset({ settings: { site_lang: "vi" } });
  await open("/admin/posts/7");
  assert.equal(api.calls.filter((c) => c.includes("/api/v1/settings")).length, 1, "the same one read gives the address form");
  assert.equal(ed.mounts[0].lang, "en", "an existing post keeps the lang it has");
  assert.deepEqual(await ed.mounts[0].site, { lang: "vi", multilang: false });
});

test("the post answers 401: sign-in, as before", async () => {
  reset({ post: 401 });
  ed.gate = Promise.resolve();
  await open("/admin/posts/7");
  assert.ok(page.assigned.length >= 1, "went to sign-in");
  assert.ok(page.assigned.every((u) => u === "/admin/signin?next=%2Fadmin%2Fposts%2F7"), String(page.assigned));
  assert.equal(ed.mounts.length, 0);
  assert.equal(document.querySelector("[data-frame]"), null, "no frame drawn for a post never read");
});

test("`me` and the post both answer 401: sign-in, as before", async () => {
  reset({ me: 401, post: 401 });
  ed.gate = Promise.resolve();
  await open("/admin/posts/7");
  assert.ok(page.assigned.length >= 1);
  assert.ok(page.assigned.every((u) => u === "/admin/signin?next=%2Fadmin%2Fposts%2F7"), String(page.assigned));
  assert.equal(ed.mounts.length, 0);
});

for (const [status, code] of [
  [403, "auth.forbidden"],
  [404, "post.not_found"],
]) {
  test(`the post answers ${status}: the error screen with its code and Try again, as before`, async () => {
    reset({ post: status });
    ed.gate = Promise.resolve();
    await open("/admin/posts/7");
    assert.match(alertText(), new RegExp(`Something went wrong.*Code ${code.replace(".", "\\.")}`));
    assert.ok(retryButton());
    assert.ok(document.querySelector(".side, nav, header"), "inside the admin shell");
    assert.equal(document.querySelector("[data-frame]"), null);
    assert.equal(ed.mounts.length, 0);
    assert.equal(postGets(), 1);
  });
}

test("offline: No connection with Try again, which asks for the post again", async () => {
  reset({ post: "offline" });
  ed.gate = Promise.resolve();
  await open("/admin/posts/7");
  assert.match(alertText(), /No connection/);
  assert.equal(document.querySelector("[data-frame]"), null);
  assert.equal(postGets(), 1);
  api.post = 200;
  await quiet(async () => {
    retryButton().click();
    await settle();
  });
  assert.equal(postGets(), 2);
  assert.equal(ed.mounts.length, 1, "the editor opens once the post answers");
});

test("the frame paints before the editor, read-only, and hands over scroll and the title click", async () => {
  reset();
  hold();
  await open("/admin/posts/7");
  const frame = document.querySelector("[data-frame]");
  assert.ok(frame, "the frame is drawn while the editor chunk is held");
  assert.equal(ed.mounts.length, 0);
  const title = frame.querySelector(".title-in");
  assert.equal(title.textContent, POST.title);
  assert.equal(title.tagName, "DIV", "the title is text: nothing to focus, type into or put a caret in");
  const focusable = [...frame.querySelectorAll("a[href], button, input, textarea, select, [tabindex], [contenteditable]")];
  assert.ok(focusable.length > 10, "the look-alikes are there");
  assert.deepEqual(
    focusable.filter((el) => !el.closest("[inert]")).map((el) => el.outerHTML.slice(0, 80)),
    [],
    "nothing in the frame takes focus: every link and button is in an inert box",
  );
  assert.equal(title.hasAttribute("tabindex"), false);
  // Item 5: named like the editor's title field (index.ts: aria-label admin.editor.title_label).
  assert.equal(title.getAttribute("role"), "textbox");
  assert.equal(title.getAttribute("aria-readonly"), "true");
  assert.equal(title.getAttribute("aria-label"), "Title");
  const lines = [...frame.querySelectorAll(".fr-content .cm-line")];
  assert.deepEqual(
    lines.map((l) => [l.textContent, l.className]),
    [
      ["First line.", "cm-line"],
      ["", "cm-line"],
      ["## A heading", "cm-line cm-h2"],
      ["Last line.", "cm-line"],
    ],
  );
  assert.equal(frame.querySelector("[contenteditable]"), null, "nothing in the frame is editable");
  const tools = frame.querySelector(".tools");
  assert.equal(tools.getAttribute("aria-busy"), "true");
  assert.equal(tools.textContent, "Loading the editor", "the visible line");
  // Heard: one live region, outside the busy and inert boxes (whose content is not read).
  const status = [...frame.querySelectorAll("[role=status]")];
  assert.equal(status.length, 1);
  assert.equal(status[0].textContent, "Loading the editor");
  assert.equal(status[0].closest("[aria-busy], [inert]"), null, "the status is not inside a busy or inert box");
  assert.equal(document.querySelector("[role=toolbar]"), null, "no toolbar a test or a reader could take for the editor's");
  // Keys at the frame: nothing changes, nothing is sent.
  const before = api.calls.length;
  for (const type of ["keydown", "keypress", "input", "keyup"]) title.dispatchEvent(new win.KeyboardEvent(type, { key: "x", bubbles: true }));
  await settle();
  assert.equal(title.textContent, POST.title);
  assert.deepEqual(api.calls.slice(before), [], "no request while the frame is up");
  // The writer scrolled and clicked the title.
  frame.querySelector(".ed-write").scrollTop = 120;
  title.click();
  ed.release();
  await settle();
  assert.equal(ed.mounts.length, 1);
  assert.deepEqual(ed.mounts[0].start, { shown: { title: POST.title, body: POST.markdown }, scroll: 120, title: true });
  assert.equal(document.querySelector("[data-frame]"), null, "replaced in place");
  assert.ok(document.querySelector(".ed-mounted"));
});

test("new post: the frame shows the body placeholder", async () => {
  reset();
  hold();
  await open("/admin/posts/new");
  const line = document.querySelector("[data-frame] .fr-content .cm-line");
  assert.ok(line?.querySelector("span.cm-placeholder"), "the placeholder where CodeMirror draws it");
  assert.equal(document.querySelector("[data-frame] .title-in").textContent, "", "empty: the placeholder is CSS");
  ed.release();
  await settle();
  assert.equal(ed.mounts.length, 1);
  assert.equal(ed.mounts[0].start?.caret, undefined);
});

test("editor chunk gone online: the frame stays read-only with Try again, which reloads", async () => {
  reset();
  hold();
  ed.fail = true;
  nav.onLine = true;
  try {
    await open("/admin/posts/7");
    ed.release();
    await settle();
    const frame = document.querySelector("[data-frame]");
    assert.ok(frame, "the frame stays");
    assert.equal(frame.querySelector("textarea"), null, "still nothing to type into");
    assert.equal(frame.querySelector(".tools").getAttribute("aria-busy"), null, "no longer says loading");
    assert.equal(frame.querySelector("[role=status]"), null, "nor is it heard");
    assert.equal(frame.querySelector(".ed-top a[href]").hasAttribute("inert"), false, "Back works again: the editor is not coming");
    const retry = retryButton();
    assert.ok(retry && frame.contains(retry), "Try again in the frame");
    retry.click();
    await settle();
    assert.equal(page.reloads, 1, "online: a reload (the old chunk name is gone for good)");
  } finally {
    ed.fail = false;
  }
});

test("editor chunk fails offline: Try again tries again without a reload", async () => {
  reset();
  hold();
  ed.fail = true;
  nav.onLine = false;
  try {
    await open("/admin/posts/7");
    ed.release();
    await settle();
    assert.ok(document.querySelector("[data-frame]"));
    const retry = retryButton();
    assert.ok(retry);
    await quiet(async () => {
      retry.click();
      await settle();
    });
    assert.equal(page.reloads, 0);
    assert.equal(postGets(), 2, "editor() ran again");
    assert.ok(document.querySelector("[data-frame]") && retryButton(), "still the frame with Try again (the chunk is still failing)");
  } finally {
    ed.fail = false;
    nav.onLine = true;
  }
});

test("the loading status is in the page empty, then gets its text (so it is announced)", async () => {
  reset();
  hold();
  const seen = [];
  const mo = new win.MutationObserver((records) => {
    for (const r of records) for (const n of r.addedNodes) if (n.matches?.("[data-frame]")) seen.push(n.querySelector("[role=status]")?.textContent);
  });
  mo.observe(document.body, { childList: true, subtree: true });
  try {
    await open("/admin/posts/7");
    assert.deepEqual(seen, [""], "inserted with the frame, empty");
    assert.equal(document.querySelector("[data-frame] [role=status]").textContent, "Loading the editor", "then the text");
  } finally {
    mo.disconnect();
    ed.release();
    await settle();
  }
});

test("opened from the posts list: the post's GET starts at once, not after the frame chunk", async () => {
  reset();
  ed.gate = Promise.resolve();
  await open("/admin/");
  assert.equal(postGets(), 0);
  globalThis.__frameHangs = true; // the frame chunk on a slow network: the GET must not wait for it
  try {
    await go("/admin/posts/7");
    assert.equal(postGets(), 1, "asked while the frame chunk is still out");
  } finally {
    await go("/admin/");
    globalThis.__frameHangs = false;
  }
});

test("opened from the posts list: one GET, and the editor chunk still waits for the frame's paint", async () => {
  reset();
  ed.gate = Promise.resolve();
  await open("/admin/");
  raf.held = true;
  try {
    await go("/admin/posts/7");
    assert.ok(document.querySelector("[data-frame]"), "the frame is drawn");
    assert.equal(ed.imported, 0, "not before the frame's paint");
    animationFrame();
    await settle();
    animationFrame();
    await settle();
    assert.equal(ed.imported, 1);
    assert.equal(ed.mounts.length, 1);
    assert.equal(ed.mounts[0].post.title, POST.title);
    assert.equal(postGets(), 1, "one request for the post");
  } finally {
    raf.held = false;
    animationFrame();
  }
});

test("opened from the posts list with paint timing: the editor is writable within ~100 ms, not after the 1 s fallback", async () => {
  // Chrome stops reporting largest paints at the first click or key; its buffered entry is the
  // list that was on screen before. An observer that waited for the frame's own entry met the timer.
  reset();
  ed.gate = Promise.resolve();
  const real = globalThis.PerformanceObserver;
  const gone = document.createElement("div");
  globalThis.PerformanceObserver = class {
    static supportedEntryTypes = ["largest-contentful-paint"];
    constructor(cb) {
      this.cb = cb;
    }
    observe() {
      setTimeout(() => this.cb({ getEntries: () => [{ element: gone }] }));
    }
    disconnect() {}
  };
  nav.userActivation = { hasBeenActive: true };
  try {
    await open("/admin/");
    const t0 = Date.now();
    await go("/admin/posts/7");
    for (let i = 0; i < 20 && !ed.mounts.length; i++) await new Promise((r) => setTimeout(r, 10));
    assert.equal(ed.mounts.length, 1, "the editor is mounted");
    assert.ok(Date.now() - t0 < 400, `writable after ${Date.now() - t0} ms`);
  } finally {
    globalThis.PerformanceObserver = real;
    delete nav.userActivation;
    await go("/admin/");
  }
});

test("New post from the posts list: the frame first, then the editor chunk after its paint", async () => {
  reset();
  ed.gate = Promise.resolve();
  await open("/admin/");
  raf.held = true;
  try {
    await go("/admin/posts/new");
    assert.ok(document.querySelector("[data-frame] .cm-placeholder"), "the frame is drawn");
    assert.equal(ed.imported, 0, "not before the frame's paint");
    animationFrame();
    await settle();
    animationFrame();
    await settle();
    assert.equal(ed.imported, 1);
    assert.equal(ed.mounts.length, 1);
    assert.equal(ed.mounts[0].post, undefined);
  } finally {
    raf.held = false;
    animationFrame();
  }
});

test("a frame that throws on the post's data is reported, and the editor opens without it", async () => {
  reset({ post: "odd" });
  ed.gate = Promise.resolve();
  logged.length = 0;
  await open("/admin/posts/7");
  assert.ok(logged.some((l) => l.includes("admin: editor frame failed")), `logged: ${logged.join("\n")}`);
  assert.equal(ed.direct, 1, "the editor opened alone");
  assert.equal(ed.mounts.length, 1);
  assert.ok(document.querySelector(".ed-mounted"), "not the loading rows");
});

test("the editor chunk fails after the writer left: nothing is drawn over the new screen", async () => {
  reset();
  hold();
  ed.fail = true;
  globalThis.__frameFails = true;
  try {
    await open("/admin/posts/7");
    await go("/admin/");
    const shown = document.getElementById("app").firstElementChild;
    const gets = postGets();
    await quiet(async () => {
      ed.release();
      await settle();
    });
    assert.ok(document.getElementById("app").firstElementChild === shown, "the posts list was not redrawn");
    assert.equal(retryButton(), undefined, "no failure state over it");
    assert.equal(postGets(), gets, "and the post is not asked for after leaving");
  } finally {
    ed.fail = false;
    globalThis.__frameFails = false;
  }
});

for (const [status, code] of [
  [404, "post.not_found"],
  [403, "auth.forbidden"],
]) {
  test(`frame and editor chunks both fail, the post answers ${status}: its screen, not "could not load"`, async () => {
    reset({ post: status });
    ed.fail = true;
    globalThis.__frameFails = true;
    try {
      await open("/admin/posts/7");
      assert.match(alertText(), new RegExp(`Code ${code.replace(".", "\\.")}`));
      assert.ok(retryButton());
      assert.equal(postGets(), 1);
    } finally {
      ed.fail = false;
      globalThis.__frameFails = false;
    }
  });
}

test("frame and editor chunks both fail, the post reads: the chunk's failure with Try again", async () => {
  reset();
  ed.fail = true;
  globalThis.__frameFails = true;
  try {
    await open("/admin/posts/7");
    assert.match(alertText(), /No connection/);
    assert.ok(retryButton());
  } finally {
    ed.fail = false;
    globalThis.__frameFails = false;
  }
});
