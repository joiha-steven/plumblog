// The weekly backup plugin's job (plugins/weekly-backup, docs/decisions/2026-12-10-weekly-backup.md),
// `import()`ed by entry.mjs `scheduled()` only when its gate names it, never with the wasm: a
// run of the cron makes at most CALLS subrequests, the gate's included. One backup takes many
// cron runs: start, dump (backup-dump.mjs), verify and retention (backup-verify.mjs). A failed
// run of the cron leaves the state for the next one; after 3 in a row the backup is abandoned,
// its objects deleted, `last_error` set and a system log row written, and the next try is the
// next day. Turning the plugin off mid-backup deletes what it wrote.
// scripts/worker-entry ships this file with whole-line comments stripped.

import { dump, PART_BYTES, RUN_BYTES } from "./backup-dump.mjs";
import { RowTooLarge } from "./backup-rows.mjs";
import { CALLS, Calls, Fatal, Lost, inProgress, load, remove, runId, save } from "./backup-state.mjs";
import { verify } from "./backup-verify.mjs";

const TRIES = 3;
const LOG =
  "INSERT INTO system_log (at_ms, request_id, kind, actor_id, error_code, detail) " +
  "SELECT ?1, ?2, 'job.run', NULL, 'backup.failed', ?3 WHERE EXISTS (SELECT 1 FROM settings WHERE key = 'weekly_backup' AND value_json = ?4)";

/** Test builds only: smaller parts and runs, and a failure on demand (tools/worker-test/backup-*.test.mjs). */
function limits(env) {
  const n = (k, d) => (env.PLUMBLOG_CONTRACT_TESTS && Number(env[k]) > 0 ? Number(env[k]) : d);
  return { part: n("PLUMBLOG_TEST_BACKUP_PART_BYTES", PART_BYTES), run: n("PLUMBLOG_TEST_BACKUP_RUN_BYTES", RUN_BYTES) };
}

/** The bindings, with R2 puts failing when a test build asks (`PLUMBLOG_TEST_BACKUP_FAIL=put`). */
function bindings(env) {
  if (!env.PLUMBLOG_CONTRACT_TESTS || env.PLUMBLOG_TEST_BACKUP_FAIL !== "put") return env;
  const put = () => Promise.reject(new Error("test: R2 put refused"));
  return { ...env, DB: env.DB, MEDIA: new Proxy(env.MEDIA, { get: (b, k) => (k === "put" ? put : typeof b[k] === "function" ? b[k].bind(b) : b[k]) }) };
}

/** Takes a run id and saves the first state of a new backup. */
function start(ctx, st) {
  const fresh = { run: runId(ctx.t), phase: "dump", table_idx: 0, cursor: null, n: null, part_no: 0, rows: {}, parts: [], started_at: Math.floor(ctx.t / 1000), attempts: 0 };
  return save(ctx, { ...fresh, last_ok_at: st?.last_ok_at ?? null, last_ok: st?.last_ok ?? null, last_error: st?.last_error ?? null });
}

/** What is kept of the state once no backup is under way. */
const idle = (st, more = {}) => ({ run: st.run, phase: "done", started_at: st.started_at, attempts: 0, last_ok_at: st.last_ok_at ?? null, last_ok: st.last_ok ?? null, last_error: st.last_error ?? null, ...more });

/** The plugin was turned off mid-backup: delete what it wrote, then stop. */
async function stop(ctx, st) {
  await save(ctx, idle(st));
  const gone = await remove(ctx, st.run);
  console.log(`backup.stopped run=${st.run} removed=${gone}`);
}

/** Records a failed run of the cron; the third in a row (or a fatal one) abandons the backup. */
async function failed(ctx, e) {
  const st = JSON.parse(ctx.old);
  const reason = e instanceof Fatal ? e.reason : e instanceof RowTooLarge ? e.code : "backup.failed";
  const attempts = (st.attempts ?? 0) + 1;
  console.error(`backup.failed run=${st.run} attempt=${attempts} reason=${reason}: ${e?.stack ?? e}`);
  if (!(e instanceof Fatal || e instanceof RowTooLarge) && attempts < TRIES) return save(ctx, { ...st, attempts });
  const next = idle(st, { last_error: { code: "backup.failed", reason, at: Math.floor(ctx.t / 1000) } });
  const json = JSON.stringify(next);
  const log = ctx.env.DB.prepare(LOG).bind(ctx.t, `cron-${ctx.t}`, `weekly-backup run=${st.run} reason=${reason}: ${String(e?.message ?? e).slice(0, 300)}`, json);
  await save(ctx, next, [log]);
  // With no calls left the objects stay; retention deletes unfinished runs after 2 days.
  await remove(ctx, st.run).catch((err) => console.error(`backup.cleanup_failed run=${st.run}: ${err}`));
}

/**
 * One cron run's share of the backup. `why` is the gate's verdict: "start", "run" (under way)
 * or "stop" (under way, plugin off); `gateCalls` the calls the gate already made.
 */
export async function backup(env, t, gateCalls, why) {
  const calls = new Calls(CALLS - gateCalls);
  const ctx = { env: bindings(env), t, calls, limits: limits(env) };
  try {
    const { old, st, on, keep, site } = await load(env, calls);
    Object.assign(ctx, { old, keep, site });
    if (!on) return inProgress(st) && (await stop(ctx, st));
    let cur = st;
    if (!inProgress(cur)) {
      if (why !== "start") return;
      cur = await start(ctx, cur);
    }
    try {
      if (cur.phase === "dump") await dump(ctx, cur);
      else await verify(ctx, cur);
    } catch (e) {
      if (e instanceof Lost) throw e;
      await failed(ctx, e);
    }
  } catch (e) {
    console.error(`backup.run_failed: ${e instanceof Lost ? e.message : (e?.stack ?? e)}`);
  } finally {
    console.log(`cron.backup ${why} calls=${calls.n}`);
  }
}
