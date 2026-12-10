// The editor's word count and reading time (web/admin/src/editor/words.ts, and the frame's copy
// frame-count.ts) against the cases the Rust renderer runs too
// (crates/markdown/tests/word-cases.json): Han and Kana count by character, other scripts by space.
import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import { countText as editor } from "../../web/admin/src/editor/words.ts";
import { countText as frame } from "../../web/admin/src/editor/frame-count.ts";
import { WIDE, spacedCount } from "../../web/admin/src/editor/frame-words.ts";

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

test("Markdown marks around words do not count, hyphens and underscores inside them stay", () => {
  for (const count of [editor, frame]) assert.equal(count("- **bold** and _soft_ well-known snake_case\n> quote\n---").words, 6);
});

// The frame counts text without Han, Kana or South-East Asian script on its own (frame-words.ts) and loads frame-count.ts
// only for the rest: the two must agree wherever WIDE lets the quick path run.
test("the frame's quick count equals the full count for every character WIDE lets through", () => {
  const bad = [];
  for (let c = 0; c <= 0x3ffff; c++) {
    if (c >= 0xd800 && c <= 0xdfff) continue;
    const ch = String.fromCodePoint(c);
    if (WIDE.test(ch)) continue;
    const text = `a${ch}b ${ch} c${ch}`;
    if (JSON.stringify(spacedCount(text)) !== JSON.stringify(frame(text))) bad.push(c.toString(16));
  }
  assert.deepEqual(bad, []);
});

test("every character the full count treats as a unit or as dropped punctuation is WIDE", () => {
  for (const c of [0x3042, 0x4e00, 0x30fb, 0xff01, 0x2026, 0x0e01, 0x1000, 0x1780, 0x20000, 0x1b001, 0xff66]) assert.ok(WIDE.test(String.fromCodePoint(c)), c.toString(16));
  // Korean and Latin-script text stay on the quick path.
  for (const ch of ["\uac00", "h", "\u00e9", "\u1ea1"]) assert.ok(!WIDE.test(ch), ch);
});

test("the quick count matches the shared cases that have no wide character", () => {
  for (const c of shared.counts) {
    const text = c.text.repeat(c.repeat ?? 1) + (c.tail ?? "");
    if (!WIDE.test(text)) assert.deepEqual(spacedCount(text), { words: c.words, minutes: c.minutes }, c.name);
  }
});
