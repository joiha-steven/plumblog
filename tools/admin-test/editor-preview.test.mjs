// The preview's decisions without a DOM (web/admin/src/editor/preview-logic.ts): the device widths and the
// scale into the pane, the remembered choice, and which messages from the frame are believed. The frame
// itself, the switches and every failure run in a real browser against the real Worker:
// tools/worker-test/editor-frame.test.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url).pathname;
const out = await build({ entryPoints: [`${root}web/admin/src/editor/preview-logic.ts`], bundle: true, write: false, format: "esm", platform: "neutral" });
const { WIDTH, DEVICES, scaleFor, readPrefs, prefsKey, fromFrame, newNonce } = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

test("the widths are the devices readers hold", () => {
  assert.deepEqual(WIDTH, { phone: 390, tablet: 768, desktop: 1440 });
  assert.deepEqual([...DEVICES], ["phone", "tablet", "desktop"]);
});

test("a device is scaled down into a narrower pane, never up, never to nothing", () => {
  assert.equal(scaleFor(720, "desktop"), 0.5);
  assert.equal(scaleFor(2000, "desktop"), 1);
  assert.equal(scaleFor(500, "phone"), 1);
  assert.equal(scaleFor(300, "phone"), 0.769);
  assert.equal(scaleFor(0, "desktop"), 1, "a pane not laid out yet");
  assert.equal(scaleFor(10, "desktop"), 0.2, "a floor");
});

test("the remembered choice is per user, and anything unreadable is the default", () => {
  assert.notEqual(prefsKey(1), prefsKey(2));
  assert.deepEqual(readPrefs(JSON.stringify({ device: "phone", scheme: "dark" }), false), { device: "phone", scheme: "dark" });
  assert.deepEqual(readPrefs(null, false), { device: "desktop", scheme: "light" });
  assert.deepEqual(readPrefs(null, true), { device: "desktop", scheme: "dark" }, "the system's colors until chosen");
  assert.deepEqual(readPrefs("{not json", false), { device: "desktop", scheme: "light" });
  assert.deepEqual(readPrefs(JSON.stringify({ device: "watch", scheme: 3 }), true), { device: "desktop", scheme: "dark" });
});

const win = {};
const msg = (over = {}, data = {}) => ({ origin: "null", source: win, data: { pb: "preview", n: "abc", k: "ready", ...data }, ...over });

test("a message counts only from that frame's window, with origin null and its nonce", () => {
  assert.deepEqual(fromFrame(msg(), win, "abc"), { k: "ready", y: 0, m: "", s: false });
  assert.equal(fromFrame(msg({ origin: "https://evil.example" }), win, "abc"), undefined, "another origin");
  assert.equal(fromFrame(msg({ origin: "http://localhost:8787" }), win, "abc"), undefined, "the admin's own origin is not the frame's");
  assert.equal(fromFrame(msg({ source: {} }), win, "abc"), undefined, "another window, even one that says null");
  assert.equal(fromFrame(msg({}, { n: "other" }), win, "abc"), undefined, "another frame's nonce");
  assert.equal(fromFrame(msg({}, { pb: "x" }), win, "abc"), undefined);
  assert.equal(fromFrame(msg({}, { k: "eval" }), win, "abc"), undefined, "an unknown kind");
  assert.equal(fromFrame(msg({ data: "ready" }), win, "abc"), undefined);
  assert.equal(fromFrame(msg({ data: null }), win, "abc"), undefined);
  assert.equal(fromFrame(msg(), null, "abc"), undefined, "no window yet");
  assert.equal(fromFrame(msg({ source: null }), null, "abc"), undefined, "null equals null is no proof");
});

test("a scroll position is a finite non-negative number, and a note is cut short", () => {
  assert.equal(fromFrame(msg({}, { k: "scroll", y: 412.5 }), win, "abc").y, 412.5);
  assert.equal(fromFrame(msg({}, { k: "scroll", y: -5 }), win, "abc").y, 0);
  assert.equal(fromFrame(msg({}, { k: "scroll", y: "9" }), win, "abc").y, 0);
  assert.equal(fromFrame(msg({}, { k: "scroll", y: Infinity }), win, "abc").y, 0);
  assert.equal(fromFrame(msg({}, { k: "script-error", m: "x".repeat(900) }), win, "abc").m.length, 200);
  assert.equal(fromFrame(msg({}, { k: "script-error", s: true }), win, "abc").s, true, "a storage error says so");
  assert.equal(fromFrame(msg({}, { k: "script-error", s: "yes" }), win, "abc").s, false, "only a real true counts");
});

test("a nonce is 32 hex characters and new each time", () => {
  const a = newNonce();
  assert.match(a, /^[0-9a-f]{32}$/);
  assert.notEqual(a, newNonce());
});
