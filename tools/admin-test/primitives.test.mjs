// Shared primitives rules that the build cannot see: field sizes on touch, hidden labels.
// iOS Safari zooms the page when a field under 16 px takes focus. Every field style (input, textarea, select,
// in any variant) must use a field type token, and each of those is 16 px on touch. Found 2026-12-09: mono
// fields were 12 px and `.select.key` 14 px on touch (Update token, webhook URL, colour hex, People roles).
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { test } from "node:test";

const read = (p) => readFileSync(new URL(`../../web/admin/css/${p}`, import.meta.url), "utf8");
const FIELD = /(^|[\s,>])(\.input|\.textarea|\.select|input|textarea|select)\b/;
const TOKENS = ["--type-field", "--type-field-mono", "--type-ctl-field"];

// Every sheet, read from disk: a hand-written list missed pages added later.
const SHEETS = ["components.css", ...readdirSync(new URL("../../web/admin/css/pages/", import.meta.url)).filter((f) => f.endsWith(".css")).map((f) => `pages/${f}`)];

test("every field rule that sets a font uses a field type token", () => {
  for (const file of SHEETS) {
    for (const [, sel, body] of read(file).matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
      if (!sel.split(",").some((s) => FIELD.test(s.trim()) && !/\.(cb|rd|sw|pot-in|sr)\b|::|type="(checkbox|radio|color)"/.test(s))) continue;
      const font = /(?:^|;)\s*font:\s*([^;]+)/.exec(body)?.[1]?.trim();
      if (font && font !== "inherit") assert.ok(TOKENS.some((t) => font === `var(${t})`), `${file}: ${sel.trim()} { font: ${font} } is not a field type`);
      // A size alone bypasses the token just the same.
      const size = /(?:^|;)\s*font-size:\s*([^;]+)/.exec(body)?.[1]?.trim();
      assert.ok(!size || size === "inherit", `${file}: ${sel.trim()} { font-size: ${size} } sets a field size outside the field type`);
    }
  }
});

test("each field type is 16 px on touch", () => {
  const css = read("tokens.css");
  const coarse = /@media \(pointer: coarse\), \(max-width: 599px\) \{([\s\S]*?)\n\}/.exec(css)?.[1] ?? "";
  for (const t of TOKENS) assert.match(coarse, new RegExp(`${t}: var\\(--fw-[a-z]+\\) var\\(--fs-16\\)`), `${t} on touch`);
});

// Labels hidden on narrow screens stay in the accessibility tree: display: none on `.seg .lbl` left the editor's
// Write / Preview keys nameless at 375 px (axe button-name, 2026-12-09).
test("a segmented key's label is hidden from sight only, never display: none", () => {
  const css = read("components.css");
  assert.ok(!/\.seg \.lbl \{ display: none/.test(css), "display: none on .seg .lbl");
  assert.match(css, /@media \(max-width: 479px\) \{ \.seg \.lbl \{ position: absolute;[^}]*clip: rect\(0 0 0 0\); white-space: nowrap; \}/);
});
