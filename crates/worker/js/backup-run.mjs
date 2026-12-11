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
import { CALLS, Calls, Fatal, KEY, Lost, READ, inProgress, load, remove, runId, save } from "./backup-state.mjs";
import { verify } from "./backup-verify.mjs";

const TRIES = 3;
const LOG =
  "INSERT INTO system_log (at_ms, request_id, kind, actor_id, error_code, detail) " +
  "SELECT ?1, ?2, 'job.run', NULL, 'backup.failed', ?3 WHERE EXISTS (SELECT 1 FROM settings WHERE key = 'weekly_backup' AND value_json = ?4)";

// A run that cannot read, start or record the backup: one log row a UTC day, and `last_error`
// set (a missing or in-progress state keeps its other fields), so the gate waits for tomorrow.
const LOG_ONCE =
  "INSERT INTO system_log (at_ms, request_id, kind, actor_id, error_code, detail) SELECT ?1, ?2, 'job.run', NULL, 'backup.failed', ?3 " +
  "WHERE NOT EXISTS (SELECT 1 FROM system_log WHERE kind = 'job.run' AND at_ms >= ?4 AND error_code = 'backup.failed')";
const MARK =
  `INSERT INTO settings (key, value_json, updated_at) VALUES ('${KEY}', json_object('phase', 'done', 'attempts', 0, 'last_ok_at', NULL, 'last_ok', NULL, 'last_error', json(?1)), ?2) ` +
  "ON CONFLICT (key) DO UPDATE SET value_json = json_set(value_json, '$.last_error', json(?1)), updated_at = ?2";

/** Test builds only: smaller parts and runs, and a failure on demand (tools/worker-test/backup-*.test.mjs). */
function limits(env) {
  const n = (k, d) => (env.PLUMBLOG_CONTRACT_TESTS && Number(env[k]) > 0 ? Number(env[k]) : d);
  return { part: n("PLUMBLOG_TEST_BACKUP_PART_BYTES", PART_BYTES), run: n("PLUMBLOG_TEST_BACKUP_RUN_BYTES", RUN_BYTES) };
}

/**
 * The bindings, failing on demand in a test build (`PLUMBLOG_TEST_BACKUP_FAIL`): `put` every R2
 * put, `read` the state read, `start` the first D1 batch (a new backup's first state), `state`
 * the state read and every batch.
 */
function bindings(env) {
  const fail = env.PLUMBLOG_CONTRACT_TESTS ? env.PLUMBLOG_TEST_BACKUP_FAIL : undefined;
  const no = (what) => () => Promise.reject(new Error(`test: ${what} refused`));
  const wrap = (o, over) => new Proxy(o, { get: (b, k) => (k in over ? over[k] : typeof b[k] === "function" ? b[k].bind(b) : b[k]) });
  if (fail === "put") return { ...env, MEDIA: wrap(env.MEDIA, { put: no("R2 put") }) };
  if (!["read", "start", "state"].includes(fail)) return env;
  let batches = 0;
  const prepare = (sql) => (fail !== "start" && sql === READ ? wrap(env.DB.prepare(sql), { first: no("state read") }) : env.DB.prepare(sql));
  const batch = (stmts) => (fail === "state" || (fail === "start" && batches++ === 0) ? no("D1 batch")() : env.DB.batch(stmts));
  return { ...env, DB: wrap(env.DB, { prepare, batch }) };
}

/**
 * Takes a run id and saves the first state of a new backup. `seal`: the owner's public key when
 * one is set (`backup_recipient`), kept for the whole run so a key pushed mid-run never mixes.
 */
function start(ctx, st) {
  const fresh = { run: runId(ctx.t), phase: "dump", table_idx: 0, cursor: null, n: null, part_no: 0, rows: {}, parts: [], started_at: Math.floor(ctx.t / 1000), attempts: 0, seal: ctx.to ?? null };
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
 * Records a run that failed outside a dump or verify step (`step`: reading the state, starting a
 * backup, or recording a failure), when the state may be unreadable: never silent. Up to 2 calls
 * past the run's budget, which CALLS leaves room for under the 50 subrequests.
 */
async function trouble(ctx, step, e) {
  const reason = `backup.${step}_failed`;
  console.error(`backup.failed reason=${reason}: ${e?.stack ?? e}`);
  const db = ctx.env.DB;
  const detail = `weekly-backup reason=${reason}: ${String(e?.message ?? e).slice(0, 300)}`;
  const log = db.prepare(LOG_ONCE).bind(ctx.t, `cron-${ctx.t}`, detail, ctx.t - (ctx.t % 86_400_000));
  ctx.calls.n++;
  try {
    const mark = db.prepare(MARK).bind(JSON.stringify({ code: "backup.failed", reason, at: Math.floor(ctx.t / 1000) }), ctx.t);
    await db.batch([log, mark]);
    return;
  } catch (err) {
    console.error(`backup.state_unwritable: ${err?.stack ?? err}`);
  }
  ctx.calls.n++;
  await log.run().catch((err) => console.error(`backup.log_failed: ${err?.stack ?? err}`));
}

/**
 * One cron run's share of the backup. `why` is the gate's verdict: "start", "run" (under way)
 * or "stop" (under way, plugin off); `gateCalls` the calls the gate already made.
 */
export async function backup(env, t, gateCalls, why) {
  const calls = new Calls(CALLS - gateCalls);
  const ctx = { env: bindings(env), t, calls, limits: limits(env) };
  let step = "read";
  try {
    const { old, st, on, keep, site, to } = await load(ctx.env, calls);
    Object.assign(ctx, { old, keep, site, to });
    step = "run";
    if (!on) return inProgress(st) && (await stop(ctx, st));
    let cur = st;
    if (!inProgress(cur)) {
      if (why !== "start") return;
      step = "start";
      cur = await start(ctx, cur);
      step = "run";
    }
    try {
      if (cur.phase === "dump") await dump(ctx, cur);
      else await verify(ctx, cur);
    } catch (e) {
      if (e instanceof Lost) throw e;
      await failed(ctx, e);
    }
  } catch (e) {
    if (e instanceof Lost) console.error(`backup.run_failed: ${e.message}`);
    else await trouble(ctx, step, e);
  } finally {
    console.log(`cron.backup ${why} calls=${calls.n}`);
  }
}
