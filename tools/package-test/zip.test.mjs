// Runs every case of crates/cli/tests/package-fixtures/manifest.json through
// crates/worker/js/packages-zip.mjs: the JS twin of the Rust rules (crates/cli/src/package/),
// which crates/cli/tests/package_fixtures.rs holds to the same manifest
// (docs/decisions/2026-12-08-package-zip.md).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { readPackage } from "../../crates/worker/js/packages-zip.mjs";

const dir = new URL("../../crates/cli/tests/package-fixtures/", import.meta.url);
const { cases } = JSON.parse(readFileSync(new URL("manifest.json", dir), "utf8"));

async function answer(bytes) {
  const r = await readPackage(bytes);
  if (r.error) return { error: r.error };
  const p = r.ok;
  return { ok: { id: p.id, version: p.version, files: p.files.size, signer: p.signer?.keyId ?? null, kind: p.kind } };
}

test("the manifest has cases", () => assert.ok(cases.length > 30));

for (const c of cases) {
  test(c.name, async () => {
    const bytes = new Uint8Array(readFileSync(new URL(c.file, dir)));
    assert.deepEqual(await answer(bytes), c.expect);
  });
}
