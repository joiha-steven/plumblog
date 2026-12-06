// The "Add to Home Screen" hint (web/admin/src/install-hint.ts): only in a browser tab on iOS (the
// installed app and every other browser never see it), once per device, with the reason in the text.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url);
const out = await build({
  entryPoints: [new URL("web/admin/src/install-hint.ts", root).pathname],
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  external: ["./ui", "./i18n"],
  plugins: [
    {
      // The hint's two imports are stood in for: keys show as themselves, the toast is recorded.
      name: "stand-in",
      setup(b) {
        b.onResolve({ filter: /^\.\/(ui|i18n)$/ }, (a) => ({ path: a.path, namespace: "fake" }));
        b.onLoad({ filter: /.*/, namespace: "fake" }, (a) => ({
          contents: a.path === "./ui" ? "export const toast = (...a) => globalThis.__toasts.push(a);" : "export const t = (k) => k;",
          loader: "js",
        }));
      },
    },
  ],
});
globalThis.__toasts = [];
const hint = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const store = () => {
  const m = new Map();
  return { getItem: (k) => m.get(k) ?? null, setItem: (k, v) => void m.set(k, v), m };
};
const env = (o = {}) => ({ standalone: false, displayStandalone: false, storage: store(), ...o });

test("a browser tab on iOS shows it", () => {
  assert.equal(hint.shouldShow(env()), true);
});

test("the installed app never shows it", () => {
  assert.equal(hint.shouldShow(env({ standalone: true })), false);
  assert.equal(hint.shouldShow(env({ displayStandalone: true })), false);
});

test("a browser that has no standalone flag (not iOS) never shows it", () => {
  assert.equal(hint.shouldShow(env({ standalone: undefined })), false);
});

test("it shows once: the second visit is quiet", () => {
  const e = env();
  globalThis.__toasts.length = 0;
  hint.maybeShow(e);
  assert.equal(globalThis.__toasts.length, 1);
  hint.maybeShow(e);
  assert.equal(globalThis.__toasts.length, 1);
});

test("the text says why, and the toast stays until closed", () => {
  globalThis.__toasts.length = 0;
  hint.maybeShow(env());
  const [text, o] = globalThis.__toasts[0];
  assert.equal(text, "admin.install.hint");
  assert.equal(o.action.label, "admin.install.got_it");
});

test("storage that refuses writes still shows it, without throwing", () => {
  globalThis.__toasts.length = 0;
  const bad = { getItem: () => { throw new Error("denied"); }, setItem: () => { throw new Error("denied"); } };
  hint.maybeShow(env({ storage: bad }));
  assert.equal(globalThis.__toasts.length, 1);
});
