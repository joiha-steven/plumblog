// The weekly backup plugin's life cycle (crates/worker/js/backup-run.mjs; decision
// 2026-12-10-weekly-backup): the gate's calls, a failed cron run resumed, three failures in a row
// abandoned (objects deleted, system log row, next try the next day), the plugin turned off
// mid-backup, retention, and a failed state read or start (logged once a day). Failures come from
// a test build var (backup-run.mjs `bindings`).
import assert from "node:assert/strict";
import { after, before, describe, test } from "node:test";

import { backupLines, backupRun, compare, done, enable, finished, idleRun, keys, PREFIX, restart, runUntil, setKeep, SMALL, START, state, STEP, WEEK } from "./backup-lib.mjs";
import { seedSample, startWorker } from "./harness.mjs";
import { seed } from "./r2.mjs";
import { cron, gate, gateRuns } from "./subreq.mjs";

const FAIL = { ...SMALL, PLUMBLOG_TEST_BACKUP_FAIL: "put" };
const DAY = 86_400_000;

describe("weekly backup: life cycle", () => {
  let w;
  before(async () => {
    w = await startWorker({ vars: SMALL });
    await seedSample(w);
  });
  after(async () => await w?.stop());

  test("off: the gate makes no extra call and the job never runs", async () => {
    // The seeded pages are pre-rendered first (wasm runs), then the gate goes idle.
    for (let i = 0; i < 8 && !gateRuns(w).at(-1)?.idle; i++) await cron(w, START);
    const n = gateRuns(w).length;
    await cron(w, START);
    assert.deepEqual(await gate(w, n + 1), { idle: true, why: "", calls: 2 });
    assert.equal(backupLines(w).length, 0);
    assert.equal(state(w), null);
  });

  test("a failed cron run is retried and the backup resumes where it stopped", async () => {
    enable(w);
    let t = await runUntil(w, START, (s) => s?.part_no >= 2);
    const before = state(w);
    w = await restart(w, FAIL);
    t = await backupRun(w, t);
    const failed = state(w);
    assert.equal(failed.attempts, 1, "one failure recorded");
    assert.deepEqual({ ...failed, attempts: 0 }, before, "nothing else moved");
    assert.match(w.log(), /backup\.failed run=\S+ attempt=1 reason=backup\.failed/);
    w = await restart(w, SMALL);
    t = await runUntil(w, t, done);
    const st = state(w);
    assert.equal(st.attempts, 0);
    const { tables, got, want } = compare(w, finished(w));
    for (const x of tables) assert.deepEqual(got[x], want[x], x);
    assert.ok(backupLines(w).every((l) => l.calls + 2 <= 40), "each run within 40 subrequests, the gate's 2 included");
  });

  test("three failures in a row abandon the backup: objects gone, system log row, next try tomorrow", async () => {
    const first = state(w);
    // A week later, at 04:12 UTC.
    let t = START + WEEK;
    w = await restart(w, FAIL);
    for (let i = 0; i < 3; i++) t = await backupRun(w, t);
    const st = state(w);
    assert.equal(st.phase, "done");
    assert.deepEqual({ code: st.last_error.code, reason: st.last_error.reason }, { code: "backup.failed", reason: "backup.failed" });
    assert.equal(st.last_ok_at, first.last_ok_at, "the last good backup is still the last good one");
    assert.equal(keys(w).filter((k) => k.includes(st.run)).length, 0, "the abandoned run's objects are deleted");
    const log = w.query("SELECT kind, error_code, detail FROM system_log WHERE error_code = 'backup.failed'");
    assert.equal(log.length, 1);
    assert.match(log[0].detail, new RegExp(`weekly-backup run=${st.run} reason=backup.failed`));
    // Same day: no new try. The next day after 03:20 UTC: a new start.
    w = await restart(w, SMALL);
    const n = backupLines(w).length;
    t = await idleRun(w, t);
    assert.equal(backupLines(w).length, n, "no try the same day");
    t = await backupRun(w, START + WEEK + DAY);
    assert.equal(state(w).phase, "dump", "the next day starts again");
    t = await runUntil(w, t, done);
    assert.equal(state(w).last_error, null);
  });

  test("turning the plugin off mid-backup stops it and deletes what it wrote", async () => {
    let t = START + 3 * WEEK;
    t = await runUntil(w, t, (s) => s?.phase === "dump" && s.part_no >= 1);
    const run = state(w).run;
    assert.ok(keys(w).some((k) => k.includes(run)));
    enable(w, false);
    t = await backupRun(w, t);
    const st = state(w);
    assert.equal(st.phase, "done");
    assert.equal(st.last_error, null);
    assert.equal(keys(w).filter((k) => k.includes(run)).length, 0);
    assert.ok(keys(w).some((k) => k.endsWith("manifest.json")), "finished backups stay");
    // Off and idle: the job is not loaded again.
    const n = backupLines(w).length;
    await idleRun(w, t);
    assert.equal(backupLines(w).length, n);
  });

  test("retention keeps the newest `keep` backups and drops unfinished runs over 2 days old", async () => {
    enable(w);
    setKeep(w, 2);
    seed(w, [`${PREFIX}20260101T000000Z/part-00001.sql`]);
    let t = START + 5 * WEEK;
    for (let i = 0; i < 2; i++, t += WEEK) await runUntil(w, t, (s) => done(s) && s.last_ok_at * 1000 >= t);
    const manifests = keys(w).filter((k) => k.endsWith("manifest.json"));
    assert.equal(manifests.length, 2, manifests.join());
    assert.ok(!keys(w).some((k) => k.includes("20260101T000000Z")), "the old unfinished run is gone");
    assert.equal(finished(w).manifest.keep_applied, 2);
  });

  test("a failed state read or start is recorded: last_error and one system log row a day", async () => {
    const logs = () => w.query("SELECT detail FROM system_log WHERE error_code = 'backup.failed' ORDER BY id").map((r) => r.detail);
    const n = logs().length;
    const lastOk = state(w).last_ok_at;
    // The state read fails: recorded, then the gate waits for the next day.
    let t = START + 9 * WEEK;
    w = await restart(w, { ...SMALL, PLUMBLOG_TEST_BACKUP_FAIL: "read" });
    t = await backupRun(w, t);
    let st = state(w);
    assert.equal(st.phase, "done");
    assert.equal(st.last_ok_at, lastOk, "the rest of the state is kept");
    assert.deepEqual({ code: st.last_error.code, reason: st.last_error.reason }, { code: "backup.failed", reason: "backup.read_failed" });
    assert.equal(logs().length, n + 1);
    assert.match(logs().at(-1), /weekly-backup reason=backup\.read_failed: test: state read refused/);
    const runs = backupLines(w).length;
    await idleRun(w, t);
    assert.equal(backupLines(w).length, runs, "no try the same day");
    // The next day the start's first write fails: recorded the same way, nothing written to R2.
    w = await restart(w, { ...SMALL, PLUMBLOG_TEST_BACKUP_FAIL: "start" });
    const objects = keys(w).length;
    t = await backupRun(w, START + 9 * WEEK + DAY);
    st = state(w);
    assert.equal(st.phase, "done", "no backup under way");
    assert.equal(st.last_error.reason, "backup.start_failed");
    assert.equal(st.last_error.at * 1000, t - STEP, "the time of the failed run");
    assert.equal(logs().length, n + 2);
    assert.match(logs().at(-1), /reason=backup\.start_failed/);
    assert.equal(keys(w).length, objects);
    // Neither readable nor writable: still one log row that day, and only one.
    w = await restart(w, { ...SMALL, PLUMBLOG_TEST_BACKUP_FAIL: "state" });
    const before = JSON.stringify(state(w));
    t = await backupRun(w, START + 9 * WEEK + 2 * DAY);
    assert.equal(JSON.stringify(state(w)), before, "the state could not be written");
    assert.equal(logs().length, n + 3);
    assert.match(logs().at(-1), /reason=backup\.read_failed/);
    t = await backupRun(w, t);
    assert.equal(logs().length, n + 3, "one row a day");
    assert.match(w.log(), /backup\.state_unwritable/);
    // Working again: the next backup clears last_error.
    w = await restart(w, SMALL);
    await runUntil(w, t, done);
  });
});
