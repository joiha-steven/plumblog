// The editor's preview tells the rendered page (marked by the Worker) from a failure by its frame's document
// (web/admin/src/editor/preview.ts). The frame itself, posting, cancelling and the notes run in a
// real browser against the real Worker: tools/worker-test/editor-frame.test.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url).pathname;
const out = await build({ entryPoints: [`${root}web/admin/src/editor/preview.ts`], bundle: true, write: false, format: "esm", platform: "neutral" });
const { previewProblem } = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const doc = (contentType, text = "", marked = false) => ({
  contentDocument: { contentType, body: { textContent: text }, querySelector: (sel) => (marked && sel === 'meta[name="plumblog-preview"]' ? {} : null) },
});

test("the rendered page, marked by the Worker, is no problem", () => {
  assert.equal(previewProblem(doc("text/html", "A post", true)), undefined);
});

test("other HTML (a proxy's 502 page) is a problem", () => {
  assert.match(previewProblem(doc("text/html", "502 Bad Gateway")), /^text\/html: 502 Bad Gateway/);
});

test("an API error (JSON) is a problem, with its code for the log", () => {
  assert.match(previewProblem(doc("application/json", '{"error":"auth.unauthenticated"}')), /^application\/json: .*auth\.unauthenticated/);
});

test("a failed request (no readable document) is a problem", () => {
  assert.match(previewProblem({ contentDocument: null }), /request failed/);
  const blocked = {
    get contentDocument() {
      throw new Error("SecurityError");
    },
  };
  assert.match(previewProblem(blocked), /unreadable frame/);
});
