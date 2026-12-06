// "Share" after publishing (web/admin/src/editor/share.ts): the system share sheet where the browser
// has one, "Copy link" where it does not, and a plain message when either is refused.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url);
const out = await build({
  entryPoints: [new URL("web/admin/src/editor/share.ts", root).pathname],
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  plugins: [
    {
      // The imports are stood in for: keys show as themselves, toasts and errors are recorded.
      name: "stand-in",
      setup(b) {
        b.onResolve({ filter: /^\.\.\/(ui|i18n)$/ }, (a) => ({ path: a.path, namespace: "fake" }));
        b.onLoad({ filter: /.*/, namespace: "fake" }, (a) => ({
          contents: a.path.endsWith("ui") ? "export const toast = (...a) => globalThis.__toasts.push(a);" : "export const t = (k) => k;",
          loader: "js",
        }));
      },
    },
  ],
});
globalThis.__toasts = [];
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
const URL_ = "https://blog.example/hello";
const wait = () => new Promise((r) => setTimeout(r, 0));
const quiet = async (f) => {
  const e = console.error;
  console.error = () => {};
  try {
    await f();
  } finally {
    console.error = e;
  }
};

test("with the share sheet, the button says Share and hands over the address and title", async () => {
  const sent = [];
  const nav = { share: async (d) => void sent.push(d) };
  const a = m.shareAction(URL_, "Hello", nav);
  assert.equal(a.label, "admin.editor.pub.share");
  a.run();
  await wait();
  assert.deepEqual(sent, [{ url: URL_, title: "Hello" }]);
});

test("closing the share sheet is not an error and says nothing", async () => {
  globalThis.__toasts.length = 0;
  const nav = { share: () => Promise.reject(Object.assign(new Error("closed"), { name: "AbortError" })) };
  m.shareAction(URL_, "Hello", nav).run();
  await wait();
  assert.equal(globalThis.__toasts.length, 0);
});

test("a share sheet that fails for another reason says so", async () => {
  globalThis.__toasts.length = 0;
  const nav = { share: () => Promise.reject(new Error("boom")) };
  await quiet(async () => {
    m.shareAction(URL_, "Hello", nav).run();
    await wait();
  });
  assert.equal(globalThis.__toasts[0][0], "admin.editor.pub.share_failed");
});

test("without it, the button says Copy link and copies the address", async () => {
  globalThis.__toasts.length = 0;
  const copied = [];
  const nav = { clipboard: { writeText: async (s) => void copied.push(s) } };
  const a = m.shareAction(URL_, "Hello", nav);
  assert.equal(a.label, "admin.editor.pub.copy_link");
  a.run();
  await wait();
  assert.deepEqual(copied, [URL_]);
  assert.equal(globalThis.__toasts[0][0], "admin.editor.pub.link_copied");
});

test("a refused clipboard says so", async () => {
  globalThis.__toasts.length = 0;
  const nav = { clipboard: { writeText: () => Promise.reject(new Error("denied")) } };
  await quiet(async () => {
    m.shareAction(URL_, "Hello", nav).run();
    await wait();
  });
  assert.equal(globalThis.__toasts[0][0], "admin.editor.pub.link_copy_failed");
});

test("no share sheet and no clipboard: no button", () => {
  assert.equal(m.shareAction(URL_, "Hello", {}), undefined);
});

test("the address is absolute, from the page's own origin", () => {
  assert.equal(m.absolute("/hello", "https://blog.example"), "https://blog.example/hello");
  assert.equal(m.absolute("/en/hello", "https://blog.example"), "https://blog.example/en/hello");
});
