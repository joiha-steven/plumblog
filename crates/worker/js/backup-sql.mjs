// The weekly backup's SQL (docs/decisions/2026-12-10-weekly-backup.md): the same file format as
// the CLI dump (crates/cli/src/dump.rs, ARCHITECTURE "The dump"), built here because the dump
// runs inside the Worker across many cron runs. SQLite makes every literal (`quote()` in the
// page query); this file only orders, concatenates and splits. Keep it in step with dump.rs.
// scripts/worker-entry ships this file with whole-line comments stripped.

/** D1's limit on one SQL statement; every statement in the file stays under it. */
export const MAX_STATEMENT = 100_000;
/** Literal bytes a page carries before the rest waits for the next page (dump.rs PAGE_BYTES). */
const PAGE_BYTES = 512 * 1024;
export const MAX_PAGE_ROWS = 1000;
export const FIRST_PAGE_ROWS = 100;
export const END = "-- end of plumblog dump";
export const RECONCILE = "-- reconcile";
const SHADOW = ["data", "idx", "content", "docsize", "config"];
/** Tables whose rows never travel (dump.rs NO_ROWS): sign-in state, limiters, uploads, keys. */
export const NO_ROWS = ["sessions", "login_failures", "media_uploads", "media_upload_parts", "generated_keys", "two_step_challenges"];
/** `(virtual table, base table)`: search rows ride with their post's page (dump.rs FTS_OF). */
const FTS_OF = [["posts_fts", "posts"]];
// Single rows that never travel: this job's own state, read mid-run (restored, it would make the
// job resume a run that already finished and write over that run's parts), and the backup key,
// which belongs to the live site (a copy must never swap or remove it; restore.rs keeps it).
const SKIP_ROWS = { settings: "key NOT IN ('weekly_backup', 'backup_recipient')" };

const enc = new TextEncoder();
export const bytes = (s) => enc.encode(s).length;
export const ident = (name) => `"${name.replaceAll('"', '""')}"`;

/** `c` as an exact SQL literal computed by SQLite, a finite REAL as itself (dump.rs `literal`). */
const literal = (c) =>
  `CASE WHEN typeof(${c}) = 'real' AND ${c} - ${c} = 0.0 THEN ${c} WHEN typeof(${c}) = 'text' AND instr(${c}, char(0)) > 0 ` +
  `THEN 'CAST(X''' || hex(${c}) || ''' AS TEXT)' ELSE quote(${c}) END`;

/** A finite REAL as SQL any SQLite evaluates to exactly these bits (dump.rs `real`). */
export function real(v) {
  if (v === 0) return "0.0";
  const dv = new DataView(new ArrayBuffer(8));
  dv.setFloat64(0, v);
  const bits = dv.getBigUint64(0);
  const biased = Number((bits >> 52n) & 0x7ffn);
  const frac = bits & ((1n << 52n) - 1n);
  let m = biased === 0 ? frac : frac | (1n << 52n);
  let e = biased === 0 ? -1074 : biased - 1075;
  while ((m & 1n) === 0n) [m, e] = [m >> 1n, e + 1];
  let sql = `CAST(${v < 0 ? "-" : ""}${m} AS REAL)`;
  if (e === 0) return sql;
  const op = e > 0 ? " * " : " / ";
  for (let left = Math.abs(e); left > 0; left -= Math.min(left, 62)) sql += `${op}${1n << BigInt(Math.min(left, 62))}`;
  return `(${sql})`;
}

const isVirtual = (sql) => /^\s*CREATE\s+VIRTUAL\s+TABLE/i.test(sql);
const withoutRowid = (sql) => /\bWITHOUT\s+ROWID\b/i.test(sql.slice(sql.lastIndexOf(")")));

/** The objects query (one call); `objects` filters it as dump.rs does. */
export const OBJECTS_SQL = "SELECT type, name, tbl_name, sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY rowid";

/** Schema objects a dump writes, and whether `sqlite_sequence` exists. */
export function objects(rows) {
  const own = rows.filter((o) => !o.name.startsWith("sqlite_") && !o.name.startsWith("_cf_"));
  const shadows = new Set(own.filter((o) => o.type === "table" && isVirtual(o.sql)).flatMap((o) => SHADOW.map((s) => `${o.name}_${s}`)));
  return { list: own.filter((o) => !shadows.has(o.name) && !shadows.has(o.tbl_name)), seq: rows.some((o) => o.name === "sqlite_sequence") };
}

/** Two PRAGMA statements per table, read as one or more D1 batches. */
export const pragmas = (list) => list.filter((o) => o.type === "table").flatMap((o) => [`PRAGMA table_info(${ident(o.name)})`, `PRAGMA foreign_key_list(${ident(o.name)})`]);

/** One table's plan from its two PRAGMA replies (dump.rs `tables`). */
function table(o, info, fkl) {
  const virt = isVirtual(o.sql);
  info = [...info].sort((a, b) => a.cid - b.cid);
  const names = info.map((c) => c.name);
  if (!names.length || names.some((n) => !n)) throw new Error(`no columns for table ${o.name}`);
  const pk = info.filter((c) => c.pk > 0).sort((a, b) => a.pk - b.pk).map((c) => c.name);
  let cols = names.map(ident), keys;
  if (!virt && withoutRowid(o.sql)) {
    if (!pk.length) throw new Error(`no primary key for table ${o.name}`);
    keys = pk.map(ident);
  } else {
    const rowid = ["rowid", "_rowid_", "oid"].find((a) => !names.some((c) => c.toLowerCase() === a));
    if (!rowid) throw new Error(`no rowid name free in table ${o.name}`);
    keys = [rowid];
    const alias = pk.length === 1 && info.some((c) => c.name === pk[0] && /^INTEGER$/i.test(c.type));
    if (virt || !alias) cols = [rowid, ...cols];
  }
  const groups = new Map();
  for (const f of [...fkl].sort((a, b) => a.id - b.id || a.seq - b.seq)) groups.set(f.id, [...(groups.get(f.id) ?? []), f]);
  const fks = [...groups.values()].map((g) => ({ parent: g[0].table, from: g.map((f) => f.from), to: g.map((f) => f.to ?? "") }));
  return { name: o.name, sql: o.sql, virt, cols, keys, pk, fks, parents: new Set(fkl.map((f) => f.table)) };
}

/** Parents before children, virtual tables last (dump.rs `ordered`). */
function ordered(tables) {
  const names = new Set(tables.map((t) => t.name));
  const left = tables.filter((t) => !t.virt), out = [], done = new Set();
  while (left.length) {
    const i = left.findIndex((t) => [...t.parents].every((p) => p === t.name || done.has(p) || !names.has(p)));
    const [t] = left.splice(Math.max(i, 0), 1);
    done.add(t.name);
    out.push(t);
  }
  return [...out, ...tables.filter((t) => t.virt)];
}

/** The plan: tables in file order, each with `dump` (its rows are read on their own) and `fts`. */
export function plan(list, replies) {
  const tl = list.filter((o) => o.type === "table");
  const tables = ordered(tl.map((o, i) => table(o, replies[2 * i], replies[2 * i + 1])));
  const pks = new Map(tables.map((t) => [t.name, t.pk]));
  for (const t of tables) for (const fk of t.fks) if (fk.to.some((c) => !c)) fk.to = pks.get(fk.parent) ?? [];
  const at = new Map(tables.map((t, i) => [t.name, i]));
  for (const [v, b] of FTS_OF) {
    const [vi, bi] = [at.get(v), at.get(b)];
    if (vi !== undefined && bi !== undefined && tables[vi].virt && !tables[bi].virt && tables[vi].keys.length === 1 && tables[bi].keys.length === 1) {
      tables[bi].fts = vi;
      tables[vi].paired = true;
    }
  }
  for (const t of tables) t.dump = !t.paired && !NO_ROWS.includes(t.name);
  return tables;
}

/** The key and value literal columns of a select over `t`. */
const literalColumns = (t) => [t.keys.map((k, i) => `${literal(k)} AS _pb_k${i}`), t.cols.map((c, i) => `${literal(c)} AS _pb_v${i}`)];

/** The row filter after `cursor` (key literals), as dump.rs pages. */
function after(t, cursor) {
  const conds = [SKIP_ROWS[t.name], cursor === null ? null : cursor.length === 1 ? `${t.keys[0]} > ${cursor[0]}` : `(${t.keys.join(", ")}) > (${cursor.join(", ")})`];
  const c = conds.filter(Boolean);
  return c.length ? `WHERE ${c.join(" AND ")}` : "";
}

/**
 * The page query of `t` after `cursor`, at most `n` rows, cut after the row crossing PAGE_BYTES
 * (dump.rs `page`), and the search rows of those posts when `v` (its FTS table) is given. The
 * size column counts TEXT literal bytes only: a finite REAL comes back as a number, written by
 * `real`, whose length the caller adds.
 */
export function pageSql(t, cursor, n, v) {
  const [keys, vals] = literalColumns(t);
  const raw = t.keys.map((k, i) => `${k} AS _pb_o${i}`);
  const size = textBytes(t);
  const orderRaw = t.keys.join(", ");
  const orderOut = t.keys.map((_, i) => `_pb_o${i}`).join(", ");
  const pick = [...t.keys.map((_, i) => `_pb_k${i}`), ...t.cols.map((_, i) => `_pb_v${i}`)].join(", ");
  const filter = after(t, cursor);
  const sql =
    `SELECT ${pick}, _pb_s, _pb_n FROM (SELECT *, sum(_pb_s) OVER (ORDER BY ${orderOut} ROWS UNBOUNDED PRECEDING) AS _pb_run, ` +
    `count(*) OVER () AS _pb_n FROM (SELECT *, ${size} AS _pb_s FROM (SELECT ${keys.join(", ")}, ${raw.join(", ")}, ${vals.join(", ")} ` +
    `FROM ${ident(t.name)} ${filter} ORDER BY ${orderRaw} LIMIT ${n}))) WHERE _pb_run - _pb_s < ${PAGE_BYTES} ORDER BY ${orderOut}`;
  if (!v) return [sql];
  const [vk, vv] = literalColumns(v);
  const fts = `SELECT ${vk.join(", ")}, ${vv.join(", ")} FROM ${ident(v.name)} WHERE ${v.keys[0]} IN (SELECT ${t.keys[0]} FROM ${ident(t.name)} ${filter} ORDER BY ${orderRaw} LIMIT ${n})`;
  return [sql, `SELECT *, ${textBytes(v)} AS _pb_s FROM (${fts})`];
}

/** The bytes of a row's TEXT literals (`_pb_v<i>` columns). */
const textBytes = (t) => t.cols.map((_, i) => `CASE WHEN typeof(_pb_v${i}) = 'text' THEN length(CAST(_pb_v${i} AS BLOB)) ELSE 0 END`).join(" + ");

const lit = (x, where) => {
  if (typeof x === "string") return x;
  if (typeof x === "number" && Number.isFinite(x)) return real(x);
  throw new Error(`${where} is not a literal`);
};

/** One page row as `[keys, vals, bytes]`: literals, and the bytes of `(v1,v2,..)` as written. */
export function rowOf(t, r) {
  let size = Number(r._pb_s) + t.cols.length + 1;
  const vals = t.cols.map((_, i) => {
    const x = r[`_pb_v${i}`];
    const s = lit(x, `column ${i} of ${t.name}`);
    if (typeof x === "number") size += s.length;
    return s;
  });
  return [t.keys.map((_, i) => lit(r[`_pb_k${i}`], `key ${i} of ${t.name}`)), vals, size];
}

/** The file's first lines: no Time Travel bookmark, the Worker has none. */
export const header = (tables) =>
  "-- plumblog database dump, format 1\n-- source: weekly-backup plugin\n-- Read page by page across cron runs while the site ran, so not one instant.\n" +
  "PRAGMA defer_foreign_keys = true;\n" +
  tables.map((t) => `${t.sql};\n`).join("");

/**
 * Deletes, parents first, every row whose parent the dump lacks: a row added after its parent's
 * table was read. Before indexes and triggers, so no trigger fires on them.
 */
export function reconcile(tables) {
  const names = new Set(tables.map((t) => t.name));
  let out = `${RECONCILE}\n`;
  for (const t of tables.filter((t) => !t.virt)) {
    for (const fk of t.fks) {
      if (!names.has(fk.parent) || fk.to.length !== fk.from.length || !fk.to.length) continue;
      const from = fk.from.map(ident), to = fk.to.map(ident);
      const set = from.length === 1 ? from[0] : `(${from.join(", ")})`;
      out += `DELETE FROM ${ident(t.name)} WHERE ${from.map((c) => `${c} IS NOT NULL`).join(" AND ")} AND ${set} NOT IN (SELECT ${to.join(", ")} FROM ${ident(fk.parent)});\n`;
    }
  }
  return out;
}

/** Indexes, views and triggers in sqlite_master order, by type (dump.rs). */
export const extras = (list) => ["index", "view", "trigger"].flatMap((ty) => list.filter((o) => o.type === ty).map((o) => `${o.sql};\n`)).join("");

/** `-- sequence` and `-- rows` lines, then the end marker. */
export const trailer = (tables, rows, seqs) =>
  seqs.map(([n, s]) => `-- sequence ${ident(n)} ${s}\n`).join("") + tables.map((t) => `-- rows ${ident(t.name)} ${rows[t.name] ?? 0}\n`).join("") + `${END}\n`;
