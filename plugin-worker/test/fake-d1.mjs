// A stand-in for a D1 binding over node:sqlite: prepare().bind().run()/all()/first().
import { DatabaseSync } from "node:sqlite";

export function fakeD1() {
  const sql = new DatabaseSync(":memory:");
  // D1 enforces foreign keys; so does the stand-in.
  sql.exec("PRAGMA foreign_keys = ON");
  const statement = (text, args = []) => ({
    bind: (...a) => statement(text, a),
    async run() {
      sql.prepare(text).run(...args);
      return { success: true };
    },
    async all() {
      return { results: sql.prepare(text).all(...args).map((r) => ({ ...r })) };
    },
    async first() {
      return sql.prepare(text).get(...args) ?? null;
    },
  });
  return { prepare: (text) => statement(text), sql };
}

/** Table and view names of `db`, sorted, without SQLite's own. */
export function tableNames(db) {
  return db.sql
    .prepare("SELECT name FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' ORDER BY name")
    .all()
    .map((r) => r.name);
}
