// The editor's word count and reading time (web/admin/src/editor/words.ts, and the frame's copy
// frame-count.ts) against the cases the Rust renderer runs too
// (crates/markdown/tests/word-cases.json): Han and Kana count by character, other scripts by space.
import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import { countText as editor } from "../../web/admin/src/editor/words.ts";
import { countText as frame } from "../../web/admin/src/editor/frame-count.ts";

const shared = JSON.parse(readFileSync(new URL("../../crates/markdown/tests/word-cases.json", import.meta.url), "utf8"));

for (const c of shared.counts) {
  test(`shared case: ${c.name}`, () => {
    const text = c.text.repeat(c.repeat ?? 1) + (c.tail ?? "");
    assert.deepEqual(editor(text), { words: c.words, minutes: c.minutes });
    assert.deepEqual(frame(text), { words: c.words, minutes: c.minutes });
    assert.deepEqual(frame(text), { words: c.words, minutes: c.minutes });
  });
}

test("Markdown syntax and links do not count, Japanese text around them does", () => {
  for (const count of [editor, frame]) assert.equal(count("## \u898B\u51FA\u3057\n\n[\u30EA\u30F3\u30AF](https://example.com/a) \u3067\u3059\u3002").words, 8);
});

test("Markdown marks around words do not count, hyphens and underscores inside them stay", () => {
  for (const count of [editor, frame]) assert.equal(count("- **bold** and _soft_ well-known snake_case\n> quote\n---").words, 6);
});
