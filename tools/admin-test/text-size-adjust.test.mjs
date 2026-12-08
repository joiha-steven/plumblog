// Safari autosizes wide text blocks on wide screens (iPhone Duo open, landscape) unless the page opts out;
// that made hints and list text larger than the type scale (found on the Duo simulator, 2026-12-09).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

test("the admin turns off Safari text autosizing", () => {
  const css = readFileSync(new URL("../../web/admin/css/components.css", import.meta.url), "utf8");
  assert.match(css, /html\s*\{[^}]*-webkit-text-size-adjust:\s*100%/);
});
