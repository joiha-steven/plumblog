// The editor's theme type (web/admin/src/editor/type.ts): a stylesheet link started at the route, one
// per open with one stable URL, the last theme's link kept until the new one is in, and never
// a failure for the editor: it keeps the admin's own type.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url).pathname;
const out = await build({ entryPoints: [`${root}web/admin/src/editor/type.ts`], bundle: true, write: false, format: "esm" });
// A page that loads nothing by itself: the test says when a link's answer comes.
const head = [];
const fake = {
  head: { append: (l) => head.push(l) },
  createElement: () => ({
    attrs: {},
    setAttribute(k, v) { this.attrs[k] = v; },
    remove() { if (head.includes(this)) head.splice(head.indexOf(this), 1); },
  }),
  documentElement: {},
  querySelectorAll: (q) => head.filter((l) => (q.includes("faces") ? "data-editor-faces" : "data-editor-type") in l.attrs),
  querySelector: () => head.find((l) => "data-editor-type" in l.attrs) ?? null,
};
const handlers = {};
globalThis.addEventListener = (ev, f) => (handlers[ev] ??= []).push(f);
const fire = (ev, arg) => handlers[ev]?.forEach((f) => f(arg));
Object.defineProperty(globalThis, "document", { value: fake, configurable: true, writable: true });
const { editorTypeReady, startEditorType, faces } = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const links = () => [...head];
const settle = (link, event) => link[event]();
const pause = (ms) => new Promise((r) => setTimeout(r, ms));

test("a link per open, the old one kept until the new one is in; the boot's start and the route's are one", async () => {
  startEditorType(true);
  assert.equal(links().length, 1);
  assert.equal(links()[0].href, "/admin/editor-type.css");
  startEditorType(); // the route of the same open
  assert.equal(links().length, 1);
  const ready = editorTypeReady();
  settle(links()[0], "onload");
  await ready;
  // A theme switch: the next open adds its own link, and the first goes when it has loaded.
  startEditorType();
  assert.equal(links().length, 2);
  assert.equal(links()[0].href, links()[1].href, "one URL for every open: the server's ETag tells a theme switch");
  const next = editorTypeReady();
  settle(links()[1], "onload");
  await next;
  assert.equal(links().length, 1);
});

test("a failed load leaves the last sheet, says so, and does not hold the editor back", async () => {
  const before = links()[0];
  const errors = [];
  const log = console.error;
  console.error = (...a) => errors.push(a.join(" "));
  startEditorType();
  const ready = editorTypeReady();
  settle(links()[1], "onerror");
  await ready;
  console.error = log;
  assert.deepEqual(links(), [before]);
  assert.equal(errors.length, 1);
  assert.match(errors[0], /did not load.*failed/);
});

test("no answer in 3 s: the editor goes on and the late sheet is not let in", async () => {
  const errors = [];
  const log = console.error;
  console.error = (...a) => errors.push(a.join(" "));
  startEditorType();
  const t0 = Date.now();
  const late = links()[1];
  await editorTypeReady();
  console.error = log;
  assert.ok(Date.now() - t0 >= 2800 && Date.now() - t0 < 4000);
  assert.equal(links().includes(late), false, "taken away, so a late answer cannot move the text");
  assert.match(errors[0], /no answer in 3 s/);
});

test("a slow older link cannot win over a newer one, and links do not pile up", async () => {
  startEditorType();
  const first = links().at(-1);
  startEditorType();
  const second = links().at(-1);
  assert.notEqual(first, second);
  const ready = editorTypeReady();
  settle(second, "onload");
  await ready;
  assert.deepEqual(links(), [second], "the newest one is in and took the others away");
  settle(first, "onload"); // the older answer comes last
  assert.deepEqual(links(), [second], "and it is not let in");
});

test("a link taken away by a newer one says nothing when its own 3 s are up, and its open goes on", async () => {
  const timers = [];
  const realSet = globalThis.setTimeout;
  globalThis.setTimeout = (f) => timers.push(f);
  const errors = [];
  const log = console.error;
  console.error = (...a) => errors.push(a.join(" "));
  try {
    startEditorType(); // open A
    const a = links().at(-1);
    const waitingForA = editorTypeReady();
    startEditorType(); // the user goes on to open B
    const b = links().at(-1);
    const ready = editorTypeReady();
    settle(b, "onload"); // B is in first
    await ready;
    await waitingForA; // A's open is not left hanging
    for (const t of timers) t(); // every timer's time is up now
    settle(a, "onerror"); // and A's error, if it comes, is not a failure of the editor either
  } finally {
    globalThis.setTimeout = realSet;
    console.error = log;
  }
  assert.deepEqual(errors, []);
  assert.equal(links().length, 1);
});

test("an open the writer left says nothing when its sheet fails or is late, and the open goes on", async () => {
  const errors = [];
  const log = console.error;
  console.error = (...a) => errors.push(a.join(" "));
  const timers = [];
  const realSet = globalThis.setTimeout;
  globalThis.setTimeout = (f) => timers.push(f);
  try {
    let screen = true; // the route is still the editor
    startEditorType(false, () => screen);
    const link = links().at(-1);
    const ready = editorTypeReady();
    screen = false; // the writer went elsewhere before the answer
    settle(link, "onerror");
    await ready;
    startEditorType(false, () => screen);
    const late = editorTypeReady();
    for (const t of timers) t();
    await late;
  } finally {
    globalThis.setTimeout = realSet;
    console.error = log;
  }
  assert.deepEqual(errors, []);
});

test("a page that is being left says nothing about its cut sheet", async () => {
  const errors = [];
  const log = console.error;
  console.error = (...a) => errors.push(a.join(" "));
  try {
    startEditorType();
    const link = links().at(-1);
    const ready = editorTypeReady();
    fire("pagehide"); // the browser cuts what is in flight as it unloads
    settle(link, "onerror");
    await ready;
  } finally {
    console.error = log;
  }
  assert.deepEqual(errors, []);
});

test("the editor's own start (the route has not started one yet) knows its open: left, it says nothing", async () => {
  const timers = [];
  const realSet = globalThis.setTimeout;
  globalThis.setTimeout = (f) => timers.push(f);
  const errors = [];
  const log = console.error;
  console.error = (...a) => errors.push(a.join(" "));
  try {
    // A module state with no start yet: the frame asks first.
    const fresh = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text + "\n//fresh").toString("base64")}`);
    let screen = true;
    const ready = fresh.editorTypeReady(() => screen);
    screen = false;
    for (const t of timers) t();
    await ready;
  } finally {
    globalThis.setTimeout = realSet;
    console.error = log;
  }
  assert.deepEqual(errors, []);
});

test("back from the back/forward cache, the page is alive again: a failed sheet is logged once more", async () => {
  const errors = [];
  const log = console.error;
  console.error = (...a) => errors.push(a.join(" "));
  try {
    fire("pageshow", { persisted: false }); // a plain load: nothing to undo
    startEditorType();
    const link = links().at(-1);
    const ready = editorTypeReady();
    fire("pageshow", { persisted: true });
    settle(link, "onerror");
    await ready;
  } finally {
    console.error = log;
  }
  assert.equal(errors.length, 1, "a real failure after the page came back says so");
});

// The theme's font rules (faces): linked after the first paint, the old link kept until the new one is in.
const faceLinks = () => head.filter((l) => "data-editor-faces" in l.attrs);
const withFaces = (on) => (globalThis.getComputedStyle = () => ({ getPropertyValue: () => (on ? "1" : "") }));

test("faces: no link without --ed-faces, one with it, and a second mount replaces it only when it has loaded", () => {
  withFaces(false);
  faces();
  assert.equal(faceLinks().length, 0);
  withFaces(true);
  faces();
  assert.equal(faceLinks().length, 1);
  faceLinks()[0].onload();
  faces(); // the next open
  assert.equal(faceLinks().length, 2, "the old one stays while the new one loads: no fallback type in between");
  faceLinks()[1].onload();
  assert.equal(faceLinks().length, 1);
});

test("faces: offline (the new link fails) keeps the working one, and a style with no font rules drops it", () => {
  const kept = faceLinks()[0];
  faces();
  faceLinks()[1].onerror();
  assert.deepEqual(faceLinks(), [kept]);
  withFaces(false);
  faces();
  assert.equal(faceLinks().length, 0);
});

test("the sheet the Worker's page already requested is adopted at the boot: no second link, turned on, one open", async () => {
  for (const l of links()) l.remove();
  // What the shell page holds: media="not all" until the editor takes it.
  const pre = fake.createElement();
  pre.attrs["data-editor-type"] = "";
  pre.href = "/admin/editor-type.css";
  pre.media = "not all";
  head.push(pre);
  startEditorType(true);
  assert.equal(links().length, 1, "no second link for the same sheet");
  assert.equal(links()[0], pre);
  assert.equal(pre.media, "all");
  const ready = editorTypeReady();
  settle(pre, "onload");
  await ready;
  assert.equal(links().length, 1);
});

test("a sheet that finished before the editor ran counts as loaded", async () => {
  for (const l of links()) l.remove();
  const pre = fake.createElement();
  pre.attrs["data-editor-type"] = "";
  pre.media = "not all";
  pre.sheet = {}; // its load event is gone, the sheet is there
  head.push(pre);
  globalThis.Event ??= class {};
  startEditorType(true);
  assert.equal(await Promise.race([editorTypeReady().then(() => "ready"), pause(500).then(() => "waited")]), "ready", "no wait for an event that already happened");
  assert.equal(links().length, 1, "the sheet stays: it loaded");
  assert.equal(pre.media, "all");
});
