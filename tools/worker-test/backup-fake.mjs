// In-process stand-ins for the D1 and R2 bindings the weekly backup job uses (node:sqlite and
// a Map), so backup-drill.mjs can run the real job modules at 15k posts without wrangler, and
// restore a dump into a fresh SQLite. Only the calls crates/worker/js/backup-*.mjs makes.
import { createHash } from "node:crypto";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";

import { MIGRATIONS } from "./migrations-lib.mjs";

/** A fresh SQLite with every migration applied, as `wrangler d1 migrations apply` leaves it. */
export function migrated(file = ":memory:") {
  const db = new DatabaseSync(file);
  for (const f of readdirSync(MIGRATIONS).filter((f) => f.endsWith(".sql")).sort()) db.exec(readFileSync(join(MIGRATIONS, f), "utf8"));
  return db;
}

const reads = (sql) => /^\s*(SELECT|PRAGMA)/i.test(sql);

/** `env.DB` over `db`; `log.d1` counts calls and the time SQLite took (D1's side, not the Worker's CPU). */
export function fakeD1(db, log = { d1: 0, sqlMs: 0 }) {
  const timed = (f) => {
    const t0 = performance.now();
    try {
      return f();
    } finally {
      log.sqlMs += performance.now() - t0;
    }
  };
  // D1 hands results over as JSON: parse a copy so the Worker-side cost is counted.
  const run = (sql, args) => {
    const st = db.prepare(sql);
    if (reads(sql)) return JSON.parse(timed(() => JSON.stringify({ results: st.all(...args), meta: { changes: 0 } })));
    const r = timed(() => st.run(...args));
    return { results: [], meta: { changes: Number(r.changes) } };
  };
  const stmt = (sql, args = []) => ({
    sql,
    args,
    bind: (...a) => stmt(sql, a),
    first: async () => (log.d1++, run(sql, args).results[0] ?? null),
    all: async () => (log.d1++, run(sql, args)),
  });
  return {
    prepare: (sql) => stmt(sql),
    batch: async (stmts) => {
      log.d1++;
      db.exec("BEGIN");
      try {
        const out = stmts.map((s) => run(s.sql, s.args));
        db.exec("COMMIT");
        return out;
      } catch (e) {
        db.exec("ROLLBACK");
        throw e;
      }
    },
  };
}

/** `env.MEDIA` as a Map of key to bytes; `log.r2` counts calls. */
export function fakeR2(map = new Map(), log = { r2: 0 }) {
  const obj = (key, b) => ({ key, size: b.length, arrayBuffer: async () => b.buffer.slice(b.byteOffset, b.byteOffset + b.length), text: async () => Buffer.from(b).toString("utf8") });
  return {
    map,
    put: async (key, body, opts = {}) => {
      log.r2++;
      const b = typeof body === "string" ? new Uint8Array(Buffer.from(body)) : new Uint8Array(body);
      if (opts.sha256 && createHash("sha256").update(b).digest("hex") !== opts.sha256) throw new Error("put: sha256 mismatch");
      map.set(key, b);
      return obj(key, b);
    },
    get: async (key) => (log.r2++, map.has(key) ? obj(key, map.get(key)) : null),
    list: async ({ prefix = "", cursor, limit = 1000 }) => {
      log.r2++;
      const keys = [...map.keys()].filter((k) => k.startsWith(prefix)).sort();
      const from = cursor ? Number(cursor) : 0;
      const page = keys.slice(from, from + limit);
      const truncated = from + limit < keys.length;
      return { objects: page.map((k) => ({ key: k })), truncated, cursor: truncated ? String(from + limit) : undefined };
    },
    delete: async (keys) => {
      log.r2++;
      for (const k of [keys].flat()) map.delete(k);
    },
  };
}

/** The dump of the newest run with a manifest in `r2`, parts joined in order. */
export function dumpText(r2, prefix = "_plumblog/backups/") {
  const runs = [...r2.map.keys()].filter((k) => k.startsWith(prefix) && k.endsWith("/manifest.json")).sort();
  const m = JSON.parse(Buffer.from(r2.map.get(runs.at(-1))).toString("utf8"));
  return { manifest: m, text: m.parts.map((p) => Buffer.from(r2.map.get(`${prefix}${m.run}/${p.name}`)).toString("utf8")).join("") };
}

/** Runs `text` into a fresh SQLite in one transaction (D1 import checks keys at the end too). */
export function restore(text) {
  const db = new DatabaseSync(":memory:");
  db.exec("BEGIN");
  db.exec(text);
  db.exec("COMMIT");
  return db;
}

/**
 * Every row of every table `rows` names, by table, sorted, to compare two databases. The job's
 * own state row (it moves on after the dump has read it) and the backup key (a copy never
 * carries it) are left out.
 */
export function rowsOf(db, tables) {
  const out = {};
  for (const t of tables) out[t] = db.prepare(`SELECT ${t === "posts_fts" ? "rowid, *" : "*"} FROM "${t}"${t === "settings" ? " WHERE key NOT IN ('weekly_backup', 'backup_recipient')" : ""}`).all().map((r) => JSON.stringify(r, (_, v) => (typeof v === "bigint" ? String(v) : v))).sort();
  return out;
}
