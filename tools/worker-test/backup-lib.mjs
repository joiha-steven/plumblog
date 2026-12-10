// Shared by the weekly backup tests (backup-dump.test.mjs, backup-life.test.mjs): switch the
// plugin, fire cron runs at chosen times, read the job's state and R2 objects, and restore a
// finished backup into a fresh SQLite to compare with the site's D1.
import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";

import { restore, rowsOf } from "./backup-fake.mjs";
import { d1File, startWorker } from "./harness.mjs";
import { r2, r2Body, r2Row } from "./r2.mjs";
import { cron, gate, gateRuns, NORMAL } from "./subreq.mjs";

export const PREFIX = "_plumblog/backups/";
export const STEP = 600_000;
export const WEEK = 7 * 86_400_000;
/** Small parts and runs, so the sample site takes many cron runs. */
export const SMALL = { PLUMBLOG_TEST_BACKUP_PART_BYTES: "6000", PLUMBLOG_TEST_BACKUP_RUN_BYTES: "12000" };

export const enable = (w, on = true) =>
  w.exec(`INSERT INTO plugins (id, enabled, updated_at) VALUES ('weekly-backup', ${on ? 1 : 0}, 1) ON CONFLICT (id) DO UPDATE SET enabled = ${on ? 1 : 0}`);
export const setKeep = (w, n) =>
  w.exec(`INSERT INTO extension_options (owner_kind, owner_id, key, value_json, updated_at) VALUES ('plugin', 'weekly-backup', 'keep', '${n}', 1) ON CONFLICT DO UPDATE SET value_json = '${n}'`);
export const state = (w) => JSON.parse(w.query("SELECT value_json v FROM settings WHERE key = 'weekly_backup'")[0]?.v ?? "null");
export const keys = (w) => r2(w, (db) => db.prepare(`SELECT key FROM _mf_objects WHERE key LIKE '${PREFIX}%' ORDER BY key`).all().map((r) => r.key), []);
export const backupLines = (w) => [...w.log().matchAll(/cron\.backup (\w+) calls=(\d+)/g)].map((m) => ({ why: m[1], calls: Number(m[2]) }));

/** A new isolate on the same D1 and R2, with `vars` (a failure on demand, small parts). */
export async function restart(w, vars) {
  await w.stop({ keepState: true });
  return startWorker({ state: w.state, vars });
}

/** Fires cron runs from `t`, 10 minutes apart, until `until(state)` holds; returns the next time. */
export async function runUntil(w, t, until, max = 300) {
  for (let i = 0; i < max; i++) {
    if (until(state(w))) return t;
    await cron(w, t);
    t += STEP;
  }
  assert.fail(`backup state never reached the goal: ${JSON.stringify(state(w))?.slice(0, 400)}`);
}
/**
 * Fires cron runs from `t` until one ran the backup job (a new isolate's first runs pre-render
 * pages in the wasm instead); returns the next time.
 */
export async function backupRun(w, t) {
  const n = backupLines(w).length;
  for (let i = 0; i < 10; i++) {
    await cron(w, t);
    t += STEP;
    for (let j = 0; j < 20 && backupLines(w).length === n; j++) await new Promise((r) => setTimeout(r, 50));
    if (backupLines(w).length > n) return t;
  }
  assert.fail("the backup job never ran");
}
/** Fires cron runs from `t` until the gate logs `idle` (the wasm had nothing to do); returns the next time. */
export async function idleRun(w, t) {
  for (let i = 0; i < 10; i++) {
    const n = gateRuns(w).length;
    await cron(w, t);
    t += STEP;
    if ((await gate(w, n + 1)).idle) return t;
  }
  assert.fail("the gate never went idle");
}
export const done = (st) => st?.phase === "done" && st.last_error === null;
export const START = NORMAL;

/** The manifest and joined text of run `run` (the newest finished one when omitted). */
export function finished(w, run) {
  run ??= keys(w).filter((k) => k.endsWith("/manifest.json")).at(-1).slice(PREFIX.length).split("/")[0];
  const manifest = JSON.parse(r2Body(w, r2Row(w, `${PREFIX}${run}/manifest.json`)));
  const text = manifest.parts.map((p) => r2Body(w, r2Row(w, `${PREFIX}${run}/${p.name}`))).join("");
  return { manifest, text };
}

/** The tables with rows in `manifest`, restored from `text` and read from the site's D1. */
export function compare(w, { manifest, text }) {
  const copy = restore(text);
  const src = new DatabaseSync(d1File(w.state), { readOnly: true });
  try {
    const tables = Object.keys(manifest.rows).filter((t) => manifest.rows[t] > 0);
    return { tables, got: rowsOf(copy, tables), want: rowsOf(src, tables), copy };
  } finally {
    src.close();
  }
}
