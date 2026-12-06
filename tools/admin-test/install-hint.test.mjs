// The "Add to Home Screen" card (web/admin/src/install-hint.ts): only in iOS Safari in a browser tab (the
// installed app and every other browser never see it), once per device, one close button, the reason in the text.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/" });
for (const k of ["document", "Node", "HTMLElement"]) Object.defineProperty(globalThis, k, { value: win[k], configurable: true, writable: true });

const root = new URL("../../", import.meta.url);
const out = await build({
  entryPoints: [new URL("web/admin/src/install-hint.ts", root).pathname],
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  plugins: [
    {
      // The text side is stood in for: keys show as themselves (the share spot keeps its mark).
      name: "stand-in",
      setup(b) {
        b.onResolve({ filter: /^\.\/i18n$/ }, (a) => ({ path: a.path, namespace: "fake" }));
        b.onLoad({ filter: /.*/, namespace: "fake" }, () => ({
          contents: "export const t = (k, a) => (a?.share ? 'before' + a.share + 'after' : k);",
          loader: "js",
        }));
      },
    },
  ],
});
const hint = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const SAFARI = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1";
const CHROME_IOS = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/130.0 Mobile/15E148 Safari/604.1";
const FIREFOX_IOS = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) FxiOS/130.0 Mobile/15E148 Safari/605.1.15";
const APP_VIEW = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148";
const store = () => {
  const m = new Map();
  return { getItem: (k) => m.get(k) ?? null, setItem: (k, v) => void m.set(k, v) };
};
const env = (o = {}) => ({ standalone: false, displayStandalone: false, userAgent: SAFARI, storage: store(), ...o });
const cards = () => document.querySelectorAll(".install-card");

test("iOS Safari in a browser tab shows it", () => {
  assert.equal(hint.shouldShow(env()), true);
});

test("the installed app never shows it", () => {
  assert.equal(hint.shouldShow(env({ standalone: true })), false);
  assert.equal(hint.shouldShow(env({ displayStandalone: true })), false);
});

test("a browser with no standalone flag (not iOS: Android, desktop) never shows it", () => {
  assert.equal(hint.shouldShow(env({ standalone: undefined, userAgent: "Mozilla/5.0 (Linux; Android 14) Chrome/130.0 Mobile Safari/537.36" })), false);
});

test("Chrome, Firefox and an app's web view on iOS do not show it: only Safari does", () => {
  for (const userAgent of [CHROME_IOS, FIREFOX_IOS, APP_VIEW]) assert.equal(hint.shouldShow(env({ userAgent })), false, userAgent);
});

test("it shows once: the second visit is quiet", () => {
  document.body.replaceChildren();
  const e = env();
  hint.maybeShow(e);
  assert.equal(cards().length, 1);
  document.body.replaceChildren();
  hint.maybeShow(e);
  assert.equal(cards().length, 0);
});

test("the card says what and why, and has the Share glyph in the steps", () => {
  document.body.replaceChildren();
  hint.maybeShow(env());
  const c = document.querySelector(".install-card");
  assert.equal(c.querySelector("strong").textContent, "admin.install.title");
  const ps = [...c.querySelectorAll("p")];
  assert.equal(ps[0].textContent, "beforeafter");
  assert.ok(ps[0].querySelector("svg.install-glyph"), "the Share glyph sits between the two halves");
  assert.equal(ps[1].textContent, "admin.install.why");
});

test("one close button, labelled, and it removes the card", () => {
  document.body.replaceChildren();
  hint.maybeShow(env());
  const buttons = document.querySelectorAll(".install-card button");
  assert.equal(buttons.length, 1);
  assert.equal(buttons[0].getAttribute("aria-label"), "admin.state.close");
  buttons[0].click();
  assert.equal(cards().length, 0);
});

test("storage that refuses writes still shows it, without throwing", () => {
  document.body.replaceChildren();
  const bad = { getItem: () => { throw new Error("denied"); }, setItem: () => { throw new Error("denied"); } };
  hint.maybeShow(env({ storage: bad }));
  assert.equal(cards().length, 1);
});
