// Encrypted weekly backups (crates/worker/js/backup-seal.mjs; decision 2026-12-11-encrypted-backups):
// with the owner's public key on the site every part is sealed, the manifest says so and records
// the ciphertext's hashes, and the copy opens (here with WebCrypto, in crates/cli/tests/seal with
// RustCrypto) to a dump that restores the same tables. A file the CLI wrote opens here too, so
// both sides are pinned to one format. The key never leaves through the settings API.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { after, describe, test } from "node:test";

import { compare, done, enable, keys, PREFIX, runUntil, SMALL, START, state } from "./backup-lib.mjs";
import { open, TEST_PUBLIC } from "./backup-open.mjs";
import { CHUNK } from "../../crates/worker/js/backup-seal.mjs";
import { r2Bytes, r2Row } from "./r2.mjs";
import { seedSample, startWorker } from "./harness.mjs";

const sha = (b) => createHash("sha256").update(b).digest("hex");
const FINGERPRINT = createHash("sha256").update(Buffer.from(TEST_PUBLIC.split(":")[1], "base64url")).digest("hex").slice(0, 16);
const setKey = (w, text) =>
  w.exec(`INSERT INTO settings (key, value_json, updated_at) VALUES ('backup_recipient', '${JSON.stringify(text)}', 1) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json`);

/** The newest finished run: manifest and each stored part's bytes. */
function stored(w) {
  const run = keys(w).filter((k) => k.endsWith("/manifest.json")).at(-1).slice(PREFIX.length).split("/")[0];
  const manifest = JSON.parse(r2Bytes(w, r2Row(w, `${PREFIX}${run}/manifest.json`)).toString("utf8"));
  return { manifest, parts: manifest.parts.map((p) => r2Bytes(w, r2Row(w, `${PREFIX}${run}/${p.name}`))) };
}

test("a file the CLI sealed (crates/cli/tests/seal, BLESS=1) opens with WebCrypto, and a changed byte does not", async () => {
  const file = readFileSync(new URL("./fixtures/sealed-by-rust.bin.enc", import.meta.url));
  // The same bytes as `sample` there: (i * 7 + i / 251) mod 256.
  const want = Buffer.from(Array.from({ length: CHUNK + 1234 }, (_, i) => (i * 7 + Math.floor(i / 251)) & 255));
  assert.deepEqual(await open(file), want);
  const bad = Buffer.from(file);
  bad[bad.length - 1] ^= 1;
  await assert.rejects(open(bad));
  await assert.rejects(open(file.subarray(0, file.length - 100)));
});

describe("weekly backup with a backup key on the site", () => {
  const workers = [];
  after(async () => {
    for (const w of workers) await w.stop();
  });
  const site = async () => {
    const w = await startWorker({ vars: SMALL });
    workers.push(w);
    await seedSample(w);
    enable(w);
    return w;
  };

  test("every part sealed, the manifest records the ciphertext, the copy opens and restores", async () => {
    const w = await site();
    setKey(w, TEST_PUBLIC);
    await runUntil(w, START, done);
    const { manifest, parts } = stored(w);
    assert.equal(manifest.encrypted, true);
    assert.equal(manifest.recipient, FINGERPRINT);
    assert.deepEqual(manifest.verified, { at: manifest.verified.at, ok: true, scope: "stored" });
    assert.ok(parts.length >= 3, `several parts: ${parts.length}`);
    let text = "";
    for (const [i, p] of manifest.parts.entries()) {
      assert.equal(p.name, `part-${String(i + 1).padStart(5, "0")}.sql.enc`);
      assert.equal(parts[i].length, p.bytes);
      assert.equal(sha(parts[i]), p.sha256, "the hash is the stored ciphertext's");
      assert.ok(Number.isInteger(p.statements), p.name);
      text += (await open(parts[i])).toString("utf8");
    }
    assert.ok(manifest.parts.reduce((a, p) => a + p.statements, 0) > 10);
    assert.equal(manifest.bytes, parts.reduce((a, p) => a + p.length, 0));
    assert.doesNotMatch(parts.map((p) => p.toString("latin1")).join(""), /INSERT INTO|plumblog database dump/);
    assert.doesNotMatch(text, /backup_recipient/, "the key belongs to the live site, never to a copy");
    const { tables, got, want } = compare(w, { manifest, text });
    for (const t of tables) assert.deepEqual(got[t], want[t], t);
    assert.equal(state(w).last_ok.encrypted, true);
    // crates/cli/tests/seal and restore/site_backup.rs open this very copy; `BLESS=1` writes it.
    if (process.env.BLESS) bless(manifest, parts);
  });

  // Not a public key, or not even JSON: the run is abandoned, never written plain instead.
  for (const [what, put] of [
    ["not a public key", (w) => setKey(w, "not a key")],
    ["not JSON", (w) => w.exec("INSERT INTO settings (key, value_json, updated_at) VALUES ('backup_recipient', '{broken', 1)")],
  ]) {
    test(`a key on the site that is ${what}: the run is abandoned, nothing plain is left, the log names the key`, async () => {
      const w = await site();
      put(w);
      await runUntil(w, START, (s) => s?.phase === "done" && s.last_error);
      assert.equal(state(w).last_error.reason, "backup.key_invalid");
      assert.equal(state(w).last_ok, null);
      assert.deepEqual(keys(w).filter((k) => /part-\d+\.sql$/.test(k)), []);
      const logged = w.query("SELECT detail FROM system_log WHERE error_code = 'backup.failed'").map((r) => r.detail);
      assert.match(logged.join("\n"), /reason=backup\.key_invalid: .*backup_recipient is not a public key/);
    });
  }

  test("the key is never shown or written through the settings API", async () => {
    const w = await site();
    setKey(w, TEST_PUBLIC);
    const token = `plb_${randomBytes(32).toString("base64url")}`;
    w.exec(`INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at) SELECT id, 'o', '${sha(token)}', 'owner', 1 FROM users WHERE role = 'owner' LIMIT 1`);
    const auth = { authorization: `Bearer ${token}`, "content-type": "application/json" };
    const list = await fetch(new URL("/api/v1/settings", w.url), { headers: auth });
    assert.equal(list.status, 200);
    assert.doesNotMatch(await list.text(), /backup_recipient|plumblog-backup-public/);
    const put = await fetch(new URL("/api/v1/settings/backup_recipient", w.url), { method: "PUT", headers: auth, body: JSON.stringify({ value: "plumblog-backup-public-1:x" }) });
    assert.equal(put.status, 400, await put.text());
    assert.equal(JSON.parse(w.query("SELECT value_json v FROM settings WHERE key = 'backup_recipient'")[0].v), TEST_PUBLIC);
  });
});

function bless(manifest, parts) {
  const dir = new URL("./fixtures/site-backup-sealed/", import.meta.url);
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  manifest.parts.forEach((p, i) => writeFileSync(new URL(p.name, dir), parts[i]));
  writeFileSync(new URL("manifest.json", dir), JSON.stringify(manifest, null, 1) + "\n");
}
