// The editor's word count and reading time (web/admin/src/editor/words.ts, and the copy in the
// frame) against the cases the Rust renderer runs too (crates/markdown/tests/word-cases.json):
// Japanese and Chinese count by character, Korean by space, CJK punctuation not at all.
import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import { build } from "esbuild";
import { countText as editor } from "../../web/admin/src/editor/words.ts";

// The frame repeats the counter (it may import nothing from the editor): same cases for both.
const root = new URL("../../", import.meta.url).pathname;
const out = await build({
  stdin: { contents: `export { countText } from "./web/admin/src/editor/frame";`, resolveDir: root, loader: "ts" },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  define: { MOCK: "false" },
  nodePaths: [`${root}tools/node_modules`],
});
const { countText: frame } = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const shared = JSON.parse(readFileSync(new URL("../../crates/markdown/tests/word-cases.json", import.meta.url), "utf8"));

for (const c of shared.counts) {
  test(`shared case: ${c.name}`, () => {
    const text = c.text.repeat(c.repeat ?? 1) + (c.tail ?? "");
    assert.deepEqual(editor(text), { words: c.words, minutes: c.minutes });
    assert.deepEqual(frame(text), { words: c.words, minutes: c.minutes });
  });
}

test("Markdown syntax and links do not count, Japanese text around them does", () => {
  for (const count of [editor, frame]) assert.equal(count("## \u898B\u51FA\u3057\n\n[\u30EA\u30F3\u30AF](https://example.com/a) \u3067\u3059\u3002").words, 8);
});
