// POST /api/v1/plugins/jobs/deploy against a blog whose plugin Worker is bound (jobs-fake.mjs)
// and a Cloudflare fake that takes the upload: a leaving part's `log` lines during `uninstall`
// reach the System log under the deploy's request id, and anonymity mode turns the plugin
// Worker's logs off after the upload (docs/architecture/plugin-server.md).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";

import { startFake } from "./fake-update.mjs";
import { startWorker } from "./harness.mjs";
import { wrapperSource } from "./jobs-fake.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const OUT = process.env.WORKER_TEST_OUT ?? join(ROOT, "target/worker-test");
const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
// Test values: the owner's API token and the Cloudflare token the fake accepts.
const OWNER = `plb_${randomBytes(32).toString("base64url")}`;
const CF_TOKEN = `cfut_${randomBytes(24).toString("hex")}`;
const LOGS_OFF = { logpush: false, observability: { enabled: false, logs: { enabled: false, invocation_logs: false }, traces: { enabled: false } } };

const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 'cli', '${sha(OWNER)}', 'owner', ${T}, NULL, NULL);`,
].join("\n");

let fake, w;
before(async () => {
  fake = await startFake();
  Object.assign(fake.state.cf, { token: CF_TOKEN, jobs: true, jobsUpload: true });
  const dir = mkdtempSync(join(process.env.WORKER_TEST_RUN_DIR ?? tmpdir(), "plumblog-jobs-lines-"));
  const main = join(dir, "jobs-wrapper.mjs");
  writeFileSync(main, wrapperSource(join(OUT, "entry.mjs")));
  w = await startWorker({ seedSql, main, vars: { PLUMBLOG_TEST_UPDATE_BASE: fake.url } });
});
after(async () => {
  await w?.stop();
  await fake?.close();
});

async function deploy() {
  const headers = { origin: w.url, "content-type": "application/json", authorization: `Bearer ${OWNER}` };
  const res = await fetch(`${w.url}/api/v1/plugins/jobs/deploy`, { method: "POST", headers, body: JSON.stringify({ token: CF_TOKEN }) });
  const text = await res.text();
  return { status: res.status, text };
}
/** The plugin Worker still holds `gone` (installed, its package since deleted): its `uninstall` logs `calls`. */
const leaving = (calls) =>
  fetch(`${w.url}/__jobs/config`, { method: "POST", body: JSON.stringify({ stale: ["gone"], installed: { gone: "1.0.0" }, calls }) });
const rows = (kind) => w.query(`SELECT request_id, detail FROM system_log WHERE kind = '${kind}' ORDER BY id`);
const anonymity = (on) =>
  w.exec(
    on
      ? "INSERT INTO settings (key, value_json, updated_at) VALUES ('anonymity', 'true', 0) ON CONFLICT (key) DO UPDATE SET value_json = 'true';"
      : "DELETE FROM settings WHERE key = 'anonymity';",
  );

test("a leaving part's lines during uninstall reach the System log; a bad one and the 11th do not", async () => {
  const lines = [{ op: "log", level: "info", code: "bye.now", detail: "kept out" }, { op: "log", level: "shout", code: "bad.level" }];
  for (let i = 0; i < 10; i++) lines.push({ op: "log", level: "warn", code: `n.${i}` });
  await leaving(lines);
  const before = rows("plugin.log").length;
  const r = await deploy();
  assert.equal(r.status, 200, r.text);
  const got = rows("plugin.log").slice(before);
  // The module takes 10 `log` calls a part: the bad level is one of them, so 8 `warn` remain.
  assert.equal(got.length, 1 + 8, JSON.stringify(got));
  assert.match(got[0].detail, /gone/);
  assert.match(got[0].detail, /bye\.now/);
  assert.ok(got.every((l) => !l.detail.includes("kept out") && !l.detail.includes("bad.level")), JSON.stringify(got));
  assert.ok(got.every((l) => l.request_id.startsWith("jobs-")), "the deploy's request id");
  assert.equal(fake.state.cf.jobsSettings.length, 0, "anonymity off: the plugin Worker's logs are left as they are");
});

test("anonymity mode: the plugin Worker's logs and traces are switched off after the upload", async () => {
  anonymity(true);
  try {
    await leaving([]);
    const r = await deploy();
    assert.equal(r.status, 200, r.text);
    assert.deepEqual(fake.state.cf.jobsSettings, [LOGS_OFF]);
    const put = fake.calls.findLastIndex((c) => c.method === "PUT" && c.path.endsWith("-jobs"));
    const patch = fake.calls.findLastIndex((c) => c.method === "PATCH" && c.path.endsWith("-jobs/script-settings"));
    assert.ok(put >= 0 && patch > put, "the PATCH follows the upload");
  } finally {
    anonymity(false);
  }
});

test("an anonymity setting that does not read deploys nothing and gives the lease back", async () => {
  // A BLOB is no text: the read fails, as a broken row would.
  w.exec("INSERT INTO settings (key, value_json, updated_at) VALUES ('anonymity', X'74727565', 0) ON CONFLICT (key) DO UPDATE SET value_json = X'74727565';");
  try {
    await leaving([]);
    const from = fake.calls.length;
    const r = await deploy();
    assert.notEqual(r.status, 200, r.text);
    assert.match(r.text, /update\.cloudflare_error/);
    assert.ok(!fake.calls.slice(from).some((c) => c.method !== "GET"), JSON.stringify(fake.calls.slice(from).map((c) => `${c.method} ${c.path}`)));
  } finally {
    anonymity(false);
  }
  // The lease went back: the next deploy runs instead of answering update.run_busy.
  const again = await deploy();
  assert.equal(again.status, 200, again.text);
});
