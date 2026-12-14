// The preview's decisions without a DOM (web/admin/src/editor/preview-logic.ts): the device widths and the
// scale into the pane, the remembered choice, and which messages from the frame are believed. The frame
// itself, the switches and every failure run in a real browser against the real Worker:
// tools/worker-test/editor-frame.test.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url).pathname;
const out = await build({ entryPoints: [`${root}web/admin/src/editor/preview-logic.ts`], bundle: true, write: false, format: "esm", platform: "neutral" });
const { WIDTH, DEVICES, MIN_WRITE, MIN_PREVIEW, scaleFor, splitWidth, readPrefs, writePrefs, prefsKey, fromFrame, newNonce } = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

test("the widths are the devices readers hold", () => {
  assert.deepEqual(WIDTH, { phone: 390, tablet: 768, desktop: 1440 });
  assert.deepEqual([...DEVICES], ["fit", "phone", "tablet", "desktop"]);
});

test("fit is never scaled: text is the reader's size", () => {
  for (const avail of [360, 512, 960, 2400, 0]) assert.equal(scaleFor(avail, "fit"), 1, `pane ${avail}`);
});

test("the divider keeps both columns usable", () => {
  assert.equal(splitWidth(0.5, 1440), 720);
  assert.equal(splitWidth(0, 1440), MIN_WRITE);
  assert.equal(splitWidth(1, 1440), 1440 - MIN_PREVIEW);
  assert.equal(splitWidth(0.9, 900), 900 - MIN_PREVIEW);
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
  const fit = { device: "fit", scheme: "light", split: 0.5 };
  assert.deepEqual(readPrefs(JSON.stringify({ size: "phone", scheme: "dark", split: 0.62 }), false), { device: "phone", scheme: "dark", split: 0.62 });
  assert.deepEqual(readPrefs(null, false), fit);
  assert.deepEqual(readPrefs(null, true), { ...fit, scheme: "dark" }, "the system's colors until chosen");
  assert.deepEqual(readPrefs("{not json", false), fit);
  assert.deepEqual(readPrefs("null", false), fit);
  assert.deepEqual(readPrefs(JSON.stringify({ size: "watch", scheme: 3, split: 7 }), true), { ...fit, scheme: "dark" });
  // Saved before "fit" existed, with every color switch: no sign of a chosen size.
  assert.equal(readPrefs(JSON.stringify({ device: "desktop", scheme: "dark" }), false).device, "fit");
});

test("saving one choice keeps the others, and saves nothing that was not chosen", () => {
  const one = writePrefs(null, { split: 0.6 });
  assert.deepEqual(JSON.parse(one), { split: 0.6 });
  assert.deepEqual(JSON.parse(writePrefs(one, { device: "tablet" })), { split: 0.6, size: "tablet" });
  assert.deepEqual(JSON.parse(writePrefs("{not json", { scheme: "dark" })), { scheme: "dark" });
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

test("a source line comes only as a finite number", () => {
  assert.equal(fromFrame(msg({}, { k: "scroll", y: 1, line: 12.5 }), win, "abc").line, 12.5);
  assert.equal(fromFrame(msg({}, { k: "scroll", y: 1, line: -3 }), win, "abc").line, 0);
  for (const line of [undefined, "4", NaN, Infinity, null]) assert.equal(fromFrame(msg({}, { k: "scroll", line }), win, "abc").line, undefined, String(line));
});

test("a nonce is 32 hex characters and new each time", () => {
  const a = newNonce();
  assert.match(a, /^[0-9a-f]{32}$/);
  assert.notEqual(a, newNonce());
});
