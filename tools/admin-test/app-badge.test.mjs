// The app icon's badge (web/admin/src/comments/pending.ts): the pending-comment count, only in the
// installed app, only where the browser has the Badging API, cleared at zero and on sign-out.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url);
const out = await build({
  entryPoints: [new URL("web/admin/src/comments/pending.ts", root).pathname],
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
});
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

/** A navigator stand-in that records what the badge calls did. */
const nav = (o = {}) => {
  const calls = [];
  return { calls, setAppBadge: async (n) => void calls.push(["set", n]), clearAppBadge: async () => void calls.push(["clear"]), ...o };
};
const installed = { displayStandalone: true, standalone: undefined };
const tab = { displayStandalone: false, standalone: false };

test("the installed app shows the count", () => {
  const n = nav();
  m.syncAppBadge(7, { nav: n, ...installed });
  assert.deepEqual(n.calls, [["set", 7]]);
});

test("iOS Home Screen launch counts as installed", () => {
  const n = nav();
  m.syncAppBadge(2, { nav: n, displayStandalone: false, standalone: true });
  assert.deepEqual(n.calls, [["set", 2]]);
});

test("a browser tab never touches the badge", () => {
  const n = nav();
  m.syncAppBadge(7, { nav: n, ...tab });
  assert.deepEqual(n.calls, []);
});

test("zero clears it", () => {
  const n = nav();
  m.syncAppBadge(0, { nav: n, ...installed });
  assert.deepEqual(n.calls, [["clear"]]);
});

test("a browser without the API is left alone, without throwing", () => {
  m.syncAppBadge(3, { nav: {}, ...installed });
});

test("a refused badge (no notification permission) is not an error", async () => {
  const n = nav({ setAppBadge: () => Promise.reject(new Error("denied")) });
  m.syncAppBadge(3, { nav: n, ...installed });
  await new Promise((r) => setTimeout(r, 0));
});

test("signing out clears it", () => {
  const n = nav();
  m.clearAppBadge({ nav: n, ...installed });
  assert.deepEqual(n.calls, [["clear"]]);
});

test("an engine with no matchMedia (the test DOM, old browsers) never throws from the badge (the comments screens, which call it through setPending, run in that DOM)", () => {
  assert.equal(typeof globalThis.matchMedia, "undefined");
  m.syncAppBadge(3);
  m.clearAppBadge();
});

test("a badge call that throws synchronously is swallowed too", () => {
  const n = nav({ setAppBadge: () => { throw new Error("boom"); } });
  m.syncAppBadge(3, { nav: n, ...installed });
});
