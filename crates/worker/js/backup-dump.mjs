// The weekly backup's dump phase: reads tables page by page (one D1 call each) into parts of
// about PART_BYTES, puts each part (one R2 call) and then moves the state past it, so a run
// that dies anywhere resumes after the last part it saved. A part always ends on a whole
// statement. When the last table is done the tail goes in and the phase becomes "verify".
// scripts/worker-entry ships this file with whole-line comments stripped.

import { FIRST_PAGE_ROWS, MAX_PAGE_ROWS, OBJECTS_SQL, extras, header, objects, pageSql, plan, pragmas, reconcile, rowOf, trailer } from "./backup-sql.mjs";
import { Writer } from "./backup-rows.mjs";
import { recipient, seal } from "./backup-seal.mjs";
import { Fatal, partKey, partName, save, sha256 } from "./backup-state.mjs";
import { scan, trailerRows } from "./backup-verify.mjs";

/** About this much SQL per part (spec: parts of at most ~1 MiB). */
export const PART_BYTES = 1024 * 1024;
// Work one cron run does at most, in SQL bytes plus ROW_COST per row: about 5 ms of CPU (the
// Free plan allows 10 ms; measured by tools/worker-test/backup-drill.mjs, see the decision).
export const RUN_BYTES = 512 * 1024;
/** What a row costs beyond its bytes (parsing, arrays): many small rows are not free. */
const ROW_COST = 256;
const PRAGMAS_PER_BATCH = 50;
const enc = new TextEncoder();

/** The schema now (1 call plus one per 50 PRAGMAs), its plan and a hash of its SQL. */
export async function schema(ctx) {
  const { env, calls } = ctx;
  const rows = (await calls.do(() => env.DB.prepare(OBJECTS_SQL).all())).results;
  const { list, seq } = objects(rows);
  const sqls = pragmas(list);
  const replies = [];
  for (let i = 0; i < sqls.length; i += PRAGMAS_PER_BATCH) {
    const res = await calls.do(() => env.DB.batch(sqls.slice(i, i + PRAGMAS_PER_BATCH).map((s) => env.DB.prepare(s))));
    replies.push(...res.map((r) => r.results));
  }
  const hash = await sha256(enc.encode(list.map((o) => `${o.type}\u0000${o.name}\u0000${o.sql}`).join("\u0001")));
  return { list, seq, tables: plan(list, replies), hash: hash.slice(0, 32) };
}

const sum = (a, b) => {
  const out = { ...a };
  for (const [k, n] of Object.entries(b)) out[k] = (out[k] ?? 0) + n;
  return out;
};

/** Reads one page of table `ti` after `cur.cursor` into `w`; returns the SQL bytes read. */
async function page(ctx, tables, w, cur) {
  const { env, calls } = ctx;
  const t = tables[cur.ti];
  const v = t.fts === undefined ? null : tables[t.fts];
  const sqls = pageSql(t, cur.cursor, cur.n, v);
  const res = await calls.do(() => env.DB.batch(sqls.map((s) => env.DB.prepare(s))));
  const rows = res[0].results;
  const total = rows[0]?._pb_n ?? 0;
  const emitted = new Set();
  let read = 0;
  for (const r of rows) {
    const [keys, vals, n] = rowOf(t, r);
    const k = keys.join("\u0000");
    if (cur.cursor && cur.cursor.join("\u0000") === k) throw new Fatal("backup.failed", `table ${t.name} repeats a key`);
    cur.cursor = keys;
    w.row(t, keys, vals, n);
    emitted.add(k);
    read += n + ROW_COST;
  }
  for (const r of v ? res[1].results : []) {
    const [keys, vals, n] = rowOf(v, r);
    if (emitted.has(keys.join("\u0000"))) (w.row(v, keys, vals, n), (read += n + ROW_COST));
  }
  if (rows.length === 0 || (rows.length === total && total < cur.n)) [cur.ti, cur.cursor, cur.n] = [cur.ti + 1, null, FIRST_PAGE_ROWS];
  else cur.n = rows.length < cur.n ? Math.max(rows.length, 1) : Math.min(cur.n * 2, MAX_PAGE_ROWS);
  return read;
}

/**
 * A part sealed for the owner's key (`st.seal`), and what the end-of-run check needs since the
 * Worker cannot read it back: the INSERT rows and statements counted on the plaintext now, and
 * the last part's trailer.
 */
async function sealed(st, text, body, last) {
  const to = recipient(st.seal);
  // Its own reason, so the system log names the key; the admin words it as a plain failure.
  if (!to) throw new Fatal("backup.key_invalid", "backup_recipient is not a public key");
  const sc = { counts: { ...st.scan?.counts }, reconciled: st.scan?.reconciled ?? false };
  const tally = { statements: 0 };
  if (!sc.reconciled) sc.reconciled = scan(text, sc.counts, tally);
  if (last) sc.trailer = trailerRows(text);
  return { body: await seal(body, to), scan: sc, statements: tally.statements };
}

/** Puts `text` as the next part and saves the state past it (2 calls). */
async function flush(ctx, st, w, cur, more = {}) {
  const text = w.text();
  let body = enc.encode(text);
  const name = partName(st.part_no + 1, Boolean(st.seal));
  let extra = {};
  if (st.seal) {
    const s = await sealed(st, text, body, more.phase === "verify");
    [body, extra] = [s.body, { statements: s.statements }];
    more = { ...more, scan: s.scan };
  }
  const sha = await sha256(body);
  const type = st.seal ? "application/octet-stream" : "application/sql; charset=utf-8";
  await ctx.calls.do(() => ctx.env.MEDIA.put(partKey(st.run, name), body, { sha256: sha, httpMetadata: { contentType: type } }));
  const parts = [...st.parts, { name, bytes: body.length, sha256: sha, ...extra }];
  const next = { ...st, table_idx: cur.ti, cursor: cur.cursor, n: cur.n, part_no: st.part_no + 1, rows: sum(st.rows, w.rows), parts, attempts: 0, ...more };
  return save(ctx, next);
}

/** One cron run of the dump phase. */
export async function dump(ctx, st) {
  const lim = ctx.limits;
  // A sealed part is also scanned and encrypted in the run that writes it: half the reading.
  const runBytes = st.seal ? lim.run / 2 : lim.run;
  const s = await schema(ctx);
  if (st.part_no === 0) st = { ...st, schema: s.hash };
  else if (st.schema !== s.hash) throw new Fatal("backup.schema_changed");
  const { tables } = s;
  const skip = (cur) => {
    while (cur.ti < tables.length && !tables[cur.ti].dump) [cur.ti, cur.cursor] = [cur.ti + 1, null];
  };
  const cur = { ti: st.table_idx, cursor: st.cursor, n: st.n ?? FIRST_PAGE_ROWS };
  let w = new Writer();
  if (st.part_no === 0) w.add(header(tables));
  let read = 0;
  skip(cur);
  // Each page needs its call, then a flush (put, save) and the spare call a failure records with.
  while (cur.ti < tables.length && ctx.calls.left >= 4 && read < runBytes) {
    read += await page(ctx, tables, w, cur);
    skip(cur);
    if (w.size >= lim.part) [st, w] = [await flush(ctx, st, w, cur), new Writer()];
  }
  if (cur.ti >= tables.length && ctx.calls.left >= 4) {
    const seqs = s.seq ? (await ctx.calls.do(() => ctx.env.DB.prepare("SELECT name, seq FROM sqlite_sequence ORDER BY name").all())).results : [];
    const rows = sum(st.rows, w.rows);
    const sequences = Object.fromEntries(seqs.map((r) => [r.name, r.seq]));
    w.close();
    w.add(reconcile(tables) + extras(s.list) + trailer(tables, rows, Object.entries(sequences)));
    return flush(ctx, st, w, cur, { phase: "verify", sequences, verify: { i: 0, counts: {} } });
  }
  if (w.size > 0) return flush(ctx, st, w, cur);
  return st;
}
