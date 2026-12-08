// Shared by the migration tests (migrations.test.mjs, migration-0020.test.mjs): the migration
// files, reads through SQLite, and databases migrated up to a point, made once per file run.
import { copyFileSync, cpSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { after, before } from "node:test";
import { fileURLToPath } from "node:url";
import { d1QueryEach, makeStateDir, wrangler } from "./harness.mjs";

export const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
export const MIGRATIONS = join(ROOT, "migrations");

export const migrations = readdirSync(MIGRATIONS)
  .filter((f) => /^\d{4}_.*\.sql$/.test(f))
  .sort()
  .map((f) => ({ n: Number(f.slice(0, 4)), path: join(MIGRATIONS, f) }));

/** Rows of each statement, in order, on one connection to the state dir's D1 file (reads go to SQLite directly, not through wrangler). */
export const queryEach = (dir, sqls) => d1QueryEach(dir, sqls);

/** Rows of a single statement. */
export const query = (dir, sql) => queryEach(dir, [sql])[0];

export function executeFile(dir, path, config) {
  wrangler(["d1", "execute", "DB", "--local", "--persist-to", dir, "--file", path], config);
}

/**
 * Migrations applied in steps on one local D1, the way a deploy applies them (`wrangler d1
 * migrations apply`: each file on its own, so a `PRAGMA defer_foreign_keys` in one never covers
 * the next). `upTo(n)` applies every migration numbered n or less not yet applied, in one wrangler
 * run. Why not a `d1 execute --file` per migration: about 32 wrangler starts per sample, 405 s for
 * this file on CI (#526); this is 3. The config is the dev one's D1 with migrations_dir pointing at
 * a folder in the state dir that holds only the migrations staged so far.
 */
export function stagedMigrations(dir) {
  const staged = join(dir, "staged-migrations");
  mkdirSync(staged);
  const config = join(dir, "wrangler.toml");
  const dev = readFileSync(join(ROOT, "tools/wrangler.dev.toml"), "utf8");
  const d1 = /\[\[d1_databases\]\][^[]*/.exec(dev)[0].replace(/migrations_dir = .*/, `migrations_dir = ${JSON.stringify(staged)}`);
  writeFileSync(config, `name = "plumblog-migrations-test"\ncompatibility_date = "2026-11-01"\n\n${d1}`);
  return {
    config,
    upTo(n) {
      for (const m of migrations.filter((m) => m.n <= n)) copyFileSync(m.path, join(staged, basename(m.path)));
      wrangler(["d1", "migrations", "apply", "DB", "--local", "--persist-to", dir], config);
    },
  };
}

/**
 * Databases migrated up to each of `points` (Infinity: all), made once before the file's tests
 * in one chain of steps and copied per test: a `migrations apply` costs ~6 s however few files it
 * applies (#526). Returns migratedTo(n): a fresh state dir holding that database.
 */
export function stages(points) {
  const made = new Map();
  before(() => {
    const chain = makeStateDir();
    try {
      const steps = stagedMigrations(chain.dir);
      for (const n of [...new Set(points)].sort((a, b) => a - b)) {
        steps.upTo(n);
        const stage = makeStateDir();
        cpSync(chain.dir, stage.dir, { recursive: true, filter: (src) => !/staged-migrations|wrangler\.toml$/.test(src) });
        made.set(n, stage);
      }
    } finally {
      chain.remove();
    }
  });
  after(() => {
    for (const stage of made.values()) stage.remove();
  });
  return (n) => {
    const stage = made.get(n);
    if (!stage) throw new Error(`no stage ${n}: list it in stages()`);
    const db = makeStateDir();
    cpSync(stage.dir, db.dir, { recursive: true });
    return db;
  };
}
