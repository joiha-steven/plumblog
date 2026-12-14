// The admin's QR encoder (web/admin/src/auth/qr.ts) against the Rust `qrcodegen` crate the Worker
// used to draw the code with: tools/admin-test/qr-reference.json holds its `size` and `path` for
// each text (made with `QrCode::encode_text(text, Medium)`), and the encoder must match to the byte.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url);
const out = await build({
  entryPoints: [new URL("web/admin/src/auth/qr.ts", root).pathname],
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
});
const { qrPath } = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
const cases = JSON.parse(readFileSync(new URL("tools/admin-test/qr-reference.json", root), "utf8"));

test("the reference fixture covers short, long, non-ASCII and version 10+ texts", () => {
  assert.ok(cases.length >= 6);
  assert.ok(cases.some((c) => c.size - 8 >= 17 + 4 * 10), "a version 10 or larger code");
  assert.ok(cases.some((c) => /[^\x00-\x7f]/.test(c.text)), "a non-ASCII text");
});

for (const [i, c] of cases.entries()) {
  test(`case ${i} (${c.text.length} chars, ${c.size} modules with quiet zone) matches qrcodegen`, () => {
    const got = qrPath(c.text);
    assert.equal(got.size, c.size);
    assert.equal(got.path, c.path);
  });
}

test("a text that cannot fit gives null", () => {
  assert.equal(qrPath("x".repeat(3000)), null);
});
