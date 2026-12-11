// The core update and a package zip are verified by the same minisign code (decision
// 2026-12-10-one-signature-path): only update-minisign.mjs may touch Ed25519, and both the core's
// release check and the package zip reader call its verifyMinisig. A second verifier would be a
// second place for a signature bug.
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";

const DIR = new URL("../../crates/worker/js/", import.meta.url);
const files = readdirSync(DIR).filter((f) => f.endsWith(".mjs"));
const text = (f) => readFileSync(new URL(f, DIR), "utf8");

// backup-seal.mjs imports X25519 and AES-GCM keys (encrypted backups); it signs and verifies nothing, which the
// second test below pins, so the blunt `importKey` match skips it.
const SEAL = "backup-seal.mjs";

test("only update-minisign.mjs verifies an Ed25519 signature", () => {
  const touching = files.filter((f) => /["']Ed25519["']|subtle\s*\.\s*verify|importKey/.test(text(f))).filter((f) => f !== "update-minisign.mjs" && f !== SEAL);
  assert.deepEqual(touching, [], "signature code outside update-minisign.mjs");
});

test("the backup seal does no signature work: no Ed25519, no verify, no sign", () => {
  assert.doesNotMatch(text(SEAL), /Ed25519|subtle\s*\.\s*(verify|sign)\b/);
});

test("the core release check and the package zip both call verifyMinisig from it", () => {
  for (const f of ["update-status.mjs", "update-steps-fetch.mjs", "packages-zip.mjs"]) {
    assert.match(text(f), /import\s*\{[^}]*\bverifyMinisig\b[^}]*\}\s*from\s*"\.\/update-minisign\.mjs"/, f);
    assert.match(text(f), /await verifyMinisig\(/, f);
  }
});
