// GET /api/v1/backup (crates/worker/js/backup-api.mjs; decision 2026-12-10-weekly-backup): the
// weekly backup's status for the owner. Each state is written straight into the internal setting
// the job keeps, as the job writes it, and read back through the route: off, on and never run, in
// progress (dump and verify), healthy, failed, stale; and who may not read it.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, describe, test } from "node:test";

import { startWorker } from "./harness.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const S = Math.floor(T / 1000);
const sha = (s) => createHash("sha256").update(s).digest("hex");
const OWNER = randomBytes(32).toString("base64url");
const WRITER_SESSION = randomBytes(32).toString("base64url");
const OWNER_TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const READ_TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const WRITER_TOKEN = `plb_${randomBytes(32).toString("base64url")}`;

let w;
before(async () => {
  w = await startWorker({
    seedSql: [
      `INSERT INTO users (id, login, slug, display_name, bio, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', '', 'owner', NULL, NULL, ${T}, ${T}),
        (2, 'will', 'will', 'Will', '', 'writer', NULL, NULL, ${T}, ${T});`,
      `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES
        ('${sha(OWNER)}', 1, ${T}, ${T + 20 * DAY}), ('${sha(WRITER_SESSION)}', 2, ${T}, ${T + 20 * DAY});`,
      `INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (12, 2, 'writer', '${sha(WRITER_TOKEN)}', 'writer', ${T}, NULL, NULL),
        (13, 1, 'owner', '${sha(OWNER_TOKEN)}', 'owner', ${T}, NULL, NULL),
        (14, 1, 'read', '${sha(READ_TOKEN)}', 'read', ${T}, NULL, NULL);`,
    ].join("\n"),
  });
});
after(async () => {
  await w?.stop();
});

const AS = {
  owner: { cookie: `${COOKIE}=${OWNER}` },
  writer: { cookie: `${COOKIE}=${WRITER_SESSION}` },
  ownerToken: { authorization: `Bearer ${OWNER_TOKEN}` },
  readToken: { authorization: `Bearer ${READ_TOKEN}` },
  writerToken: { authorization: `Bearer ${WRITER_TOKEN}` },
  anonymous: {},
};
async function get(path, as = "owner") {
  const r = await fetch(new URL(path, w.url), { headers: AS[as] });
  return { status: r.status, body: await r.json() };
}
const status = async (as = "owner") => {
  const r = await get("/api/v1/backup", as);
  assert.equal(r.status, 200, JSON.stringify(r.body));
  return r.body;
};

/** The plugin's switch, last flipped at `since` (ms), as `plugins` stores it. */
const plugin = (on, since = T) =>
  w.exec(`INSERT INTO plugins (id, enabled, updated_at) VALUES ('weekly-backup', ${on ? 1 : 0}, ${since}) ON CONFLICT (id) DO UPDATE SET enabled = ${on ? 1 : 0}, updated_at = ${since}`);
/** The job's state (null: none), stored as backup-run.mjs stores it. */
function state(st) {
  w.exec("DELETE FROM settings WHERE key = 'weekly_backup'");
  if (st) w.exec(`INSERT INTO settings (key, value_json, updated_at) VALUES ('weekly_backup', '${JSON.stringify(st).replaceAll("'", "''")}', ${T})`);
}
const OK = { last_ok_at: S - 2 * 86_400, last_ok: { run: "20261208T032000Z", bytes: 532_000, parts: 3 }, last_error: null };
const part = (n) => ({ name: `part-0000${n}.sql`, bytes: 1000, sha256: "ab".repeat(32) });

describe("GET /api/v1/backup", () => {
  test("plugin off: enabled false, no progress, never stale, even after a failure", async () => {
    state(null);
    assert.deepEqual(await status(), { enabled: false, in_progress: null, last_ok: null, last_error: null, stale: false });
    plugin(false, T - 30 * DAY);
    state({ run: "20261101T032000Z", phase: "dump", part_no: 2, parts: [part(1), part(2)], started_at: S - 20 * 86_400, last_ok_at: null, last_ok: null, last_error: null });
    const off = await status();
    assert.equal(off.enabled, false);
    assert.equal(off.in_progress, null);
    assert.equal(off.stale, false);
  });

  test("on, never run: no copy yet, not stale until 9 days after it was turned on", async () => {
    state(null);
    plugin(true, T - DAY);
    assert.deepEqual(await status(), { enabled: true, in_progress: null, last_ok: null, last_error: null, stale: false });
    plugin(true, T - 10 * DAY);
    assert.equal((await status()).stale, true);
  });

  test("in progress: parts written while dumping, parts checked while verifying", async () => {
    plugin(true, T - DAY);
    const run = { run: "20261210T032000Z", started_at: S - 3600, attempts: 0, ...OK, cursor: ["x"], table_idx: 4, rows: { posts: 9 } };
    state({ ...run, phase: "dump", part_no: 2, parts: [part(1), part(2)] });
    const dump = await status();
    assert.deepEqual(dump.in_progress, { phase: "dump", parts: 2, checked: 0, started_at: S - 3600 });
    assert.deepEqual(dump.last_ok, { at: OK.last_ok_at, ...OK.last_ok, encrypted: false });
    state({ ...run, phase: "verify", part_no: 3, parts: [part(1), part(2), part(3)], verify: { i: 1, counts: {} } });
    assert.deepEqual((await status()).in_progress, { phase: "verify", parts: 3, checked: 1, started_at: S - 3600 });
  });

  test("healthy: the last good copy, and nothing of the job's inner state", async () => {
    plugin(true, T - 60 * DAY);
    state({ run: "20261208T032000Z", phase: "done", started_at: S - 2 * 86_400 - 9000, attempts: 0, ...OK });
    const r = await status();
    assert.deepEqual(r, { enabled: true, in_progress: null, last_ok: { at: OK.last_ok_at, run: "20261208T032000Z", bytes: 532_000, parts: 3, encrypted: false }, last_error: null, stale: false });
    assert.doesNotMatch(JSON.stringify(r), /sha256|cursor|table_idx|attempts/);
    // A copy the job encrypted for the owner's key says so (decision 2026-12-11-encrypted-backups).
    state({ run: "20261208T032000Z", phase: "done", started_at: S - 2 * 86_400 - 9000, attempts: 0, ...OK, last_ok: { ...OK.last_ok, encrypted: true } });
    assert.equal((await status()).last_ok.encrypted, true);
  });

  test("failed: the time and a known code only; an unknown reason reads backup.failed", async () => {
    plugin(true, T - 60 * DAY);
    const failed = (reason) => state({ run: "20261209T032000Z", phase: "done", started_at: S - 86_400, attempts: 0, ...OK, last_error: { code: "backup.failed", reason, at: S - 3600 } });
    failed("backup.verify_failed");
    const r = await status();
    assert.deepEqual(r.last_error, { at: S - 3600, code: "backup.verify_failed" });
    assert.equal(r.stale, false);
    assert.equal(r.in_progress, null);
    failed("something new <b>with text</b>");
    assert.deepEqual((await status()).last_error, { at: S - 3600, code: "backup.failed" });
  });

  test("stale: on, and the last good copy is over 9 days old", async () => {
    plugin(true, T - 60 * DAY);
    state({ run: "20261130T032000Z", phase: "done", started_at: S - 10 * 86_400, attempts: 0, ...OK, last_ok_at: S - 10 * 86_400 });
    assert.equal((await status()).stale, true);
    state({ run: "20261202T032000Z", phase: "done", started_at: S - 8 * 86_400, attempts: 0, ...OK, last_ok_at: S - 8 * 86_400 });
    assert.equal((await status()).stale, false);
  });

  test("an owner token may read it; a writer, a read token and anonymous may not", async () => {
    assert.equal((await get("/api/v1/backup", "ownerToken")).status, 200);
    for (const as of ["writer", "writerToken", "readToken"]) {
      const r = await get("/api/v1/backup", as);
      assert.equal(r.status, 403, as);
      assert.equal(r.body.error, "auth.forbidden", as);
      assert.doesNotMatch(JSON.stringify(r.body), /last_ok|20261/);
    }
    const anon = await get("/api/v1/backup", "anonymous");
    assert.equal(anon.status, 401);
    assert.doesNotMatch(JSON.stringify(anon.body), /last_ok|20261/);
  });

  test("the state stays out of the settings API", async () => {
    const r = await get("/api/v1/settings");
    assert.equal(r.status, 200);
    assert.doesNotMatch(JSON.stringify(r.body), /weekly_backup|20261/);
    const one = await get("/api/v1/settings/weekly_backup");
    assert.notEqual(one.status, 200);
  });
});
