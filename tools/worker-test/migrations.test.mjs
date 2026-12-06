// Migrations on real local D1 (wrangler, no Worker needed):
// (a) a fresh database gets exactly the tables and indexes the migration files create;
// (b) for every sample in migration-samples/NNNN.sql (data valid right after migration NNNN),
//     applying the later migrations keeps every row: each row is found again by its key from
//     before (rowid; primary key for WITHOUT ROWID tables) with the same value in every column
//     present both before and after. New rows are allowed; row order is never relied on.
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { d1Exec, d1QueryEach, makeStateDir, wrangler } from "./harness.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const MIGRATIONS = join(ROOT, "migrations");
const SAMPLES = join(ROOT, "tools/worker-test/migration-samples");

const migrations = readdirSync(MIGRATIONS)
  .filter((f) => /^\d{4}_.*\.sql$/.test(f))
  .sort()
  .map((f) => ({ n: Number(f.slice(0, 4)), path: join(MIGRATIONS, f) }));

// FTS5 keeps its index in shadow tables named after the virtual table.
const FTS_SHADOWS = ["_data", "_idx", "_content", "_docsize", "_config"];

/** Names of tables and indexes the migration files leave behind, replayed in order. */
function expectedSchema() {
  const tables = new Set();
  const indexes = new Set();
  const virtual = new Set();
  const stmt =
    /\b(CREATE\s+(UNIQUE\s+)?INDEX|CREATE\s+(VIRTUAL\s+)?TABLE|DROP\s+(TABLE|INDEX))\s+(IF\s+(NOT\s+)?EXISTS\s+)?"?(\w+)"?|\bALTER\s+TABLE\s+"?(\w+)"?\s+RENAME\s+TO\s+"?(\w+)"?/gi;
  for (const { path } of migrations) {
    const sql = readFileSync(path, "utf8").replace(/--[^\n]*/g, "");
    for (const m of sql.matchAll(stmt)) {
      if (m[8]) {
        tables.delete(m[8]);
        tables.add(m[9]);
        continue;
      }
      const head = m[1].toUpperCase().replace(/\s+/g, " ");
      const name = m[7];
      if (head.endsWith("INDEX") && head.startsWith("CREATE")) indexes.add(name);
      else if (head === "DROP INDEX") indexes.delete(name);
      else if (head === "DROP TABLE") tables.delete(name);
      else {
        tables.add(name);
        if (m[3]) virtual.add(name);
      }
    }
  }
  return { tables, indexes, virtual };
}

/** Rows of each statement, in order, on one connection to the state dir's D1 file (reads go to SQLite directly, not through wrangler). */
const queryEach = (dir, sqls) => d1QueryEach(dir, sqls);

/** Rows of a single statement. */
const query = (dir, sql) => queryEach(dir, [sql])[0];

function executeFile(dir, path) {
  // Stays on wrangler: this is how each migration file reaches a fresh D1, and it creates the file.
  wrangler(["d1", "execute", "DB", "--local", "--persist-to", dir, "--file", path]);
}

/** Tables and indexes in the database, without SQLite, D1 and FTS5 internals. */
function actualSchema(dir, virtual) {
  const internal = (name) =>
    name.startsWith("sqlite_") ||
    name.startsWith("_cf_") ||
    name === "d1_migrations" ||
    [...virtual].some((v) => FTS_SHADOWS.some((s) => name === v + s));
  const rows = query(dir, "SELECT type, name FROM sqlite_master WHERE type IN ('table', 'index')");
  const pick = (type) => new Set(rows.filter((r) => r.type === type && !internal(r.name)).map((r) => r.name));
  return { tables: pick("table"), indexes: pick("index") };
}

/** Row count per table, as one row of scalar subqueries (D1 caps compound SELECTs). */
function counts(dir, tables) {
  const sql = `SELECT ${[...tables].map((t) => `(SELECT COUNT(*) FROM "${t}") AS "${t}"`).join(", ")}`;
  const [row] = query(dir, sql);
  return row;
}

const q = (name) => `"${name}"`;

/** Per table: columns and the SQL that names a row: rowid, or the primary key for a
 *  WITHOUT ROWID table (no rowid there). Virtual (FTS5) tables compare title and body. */
function tableShapes(dir, tables, virtual) {
  const real = [...tables].filter((t) => !virtual.has(t));
  const res = queryEach(
    dir,
    real.flatMap((t) => [
      `SELECT sql FROM sqlite_master WHERE type = 'table' AND name = '${t}'`,
      `SELECT name, pk FROM pragma_table_info('${t}')`,
    ]),
  );
  const shapes = {};
  for (const t of tables) if (virtual.has(t)) shapes[t] = { cols: ["title", "body"], key: ["rowid"] };
  real.forEach((t, i) => {
    const [{ sql }] = res[2 * i];
    const info = res[2 * i + 1];
    const pk = info.filter((c) => c.pk > 0).sort((a, b) => a.pk - b.pk).map((c) => q(c.name));
    shapes[t] = { cols: info.map((c) => c.name), key: /WITHOUT\s+ROWID/i.test(sql) ? pk : ["rowid"] };
  });
  return shapes;
}

/** Per table: rows of `cols` by key (JSON of the `key` expressions). `want` maps table -> {cols, key}. */
function keyedRowsAll(dir, want) {
  const tables = Object.keys(want);
  const res = queryEach(
    dir,
    tables.map((t) => {
      const { cols, key } = want[t];
      return `SELECT ${[...key.map((k, i) => `${k} AS "__k${i}"`), ...cols.map(q)].join(", ")} FROM ${q(t)}`;
    }),
  );
  const out = {};
  tables.forEach((t, i) => {
    const rows = new Map();
    for (const r of res[i]) rows.set(JSON.stringify(want[t].key.map((_, j) => r[`__k${j}`])), r);
    out[t] = rows;
  });
  return out;
}

/** Every table's shape and rows by key, to be compared after the later migrations. */
function contentBefore(dir, tables, virtual) {
  const shapes = tableShapes(dir, tables, virtual);
  const rows = keyedRowsAll(dir, shapes);
  return Object.fromEntries(Object.keys(shapes).map((t) => [t, { ...shapes[t], rows: rows[t] }]));
}

/** Old rows that are gone or whose surviving columns changed, found by their old key. */
function contentProblems(dir, before, virtual) {
  const problems = [];
  const nowShapes = tableShapes(dir, new Set(Object.keys(before)), virtual);
  const want = {};
  for (const [t, was] of Object.entries(before)) {
    const now = nowShapes[t];
    const cols = was.cols.filter((c) => now.cols.includes(c));
    const keyGone = was.key.filter((k) => k !== "rowid" && !now.cols.includes(k.slice(1, -1)));
    if (keyGone.length) {
      problems.push(`${t}: key column(s) ${keyGone.join(", ")} no longer exist; old rows cannot be matched`);
      continue;
    }
    want[t] = { cols, key: was.key };
  }
  const afterAll = keyedRowsAll(dir, want);
  for (const [t, was] of Object.entries(before)) {
    if (!want[t]) continue;
    const { cols } = want[t];
    const after = afterAll[t];
    const bad = [];
    for (const [k, old] of was.rows) {
      const row = after.get(k);
      const values = (r) => JSON.stringify(cols.map((c) => r[c]));
      if (!row) bad.push(`  key ${k}: row is gone\n    before: ${values(old)}`);
      else if (values(row) !== values(old)) {
        bad.push(`  key ${k}: values changed\n    before: ${values(old)}\n    after:  ${values(row)}`);
      }
    }
    if (bad.length) {
      problems.push(
        `${t}: ${bad.length} of ${was.rows.size} old rows lost or changed (key [${was.key.join(", ")}], columns [${cols.join(", ")}])\n` +
          bad.slice(0, 3).join("\n"),
      );
    }
  }
  return problems;
}

const sorted = (set) => [...set].sort();

test("fresh database has every table and index the migrations create", () => {
  const want = expectedSchema();
  assert.ok(want.tables.size > 0 && want.indexes.size > 0, "parsed no tables or indexes from migrations/");
  const db = makeStateDir();
  try {
    wrangler(["d1", "migrations", "apply", "DB", "--local", "--persist-to", db.dir]);
    const got = actualSchema(db.dir, want.virtual);
    assert.deepEqual(sorted(got.tables), sorted(want.tables), "tables");
    assert.deepEqual(sorted(got.indexes), sorted(want.indexes), "indexes");
  } finally {
    db.remove();
  }
});

const samples = readdirSync(SAMPLES)
  .filter((f) => /^\d{4}\.sql$/.test(f))
  .sort();

test("there is a sample for the first migration", () => {
  assert.ok(samples.includes("0001.sql"), "tools/worker-test/migration-samples/0001.sql is missing");
});

for (const sample of samples) {
  const at = Number(sample.slice(0, 4));
  test(`sample ${sample}: later migrations keep every row`, () => {
    assert.ok(migrations.some((m) => m.n === at), `no migration numbered ${sample.slice(0, 4)}`);
    const { virtual } = expectedSchema();
    const db = makeStateDir();
    try {
      for (const m of migrations.filter((m) => m.n <= at)) executeFile(db.dir, m.path);
      executeFile(db.dir, join(SAMPLES, sample));
      const { tables } = actualSchema(db.dir, virtual);
      const before = counts(db.dir, tables);
      const content = contentBefore(db.dir, tables, virtual);
      const empty = Object.entries(before).filter(([, n]) => n === 0).map(([t]) => t);
      assert.deepEqual(empty, [], `the sample must put rows in every table`);

      // 0026 forgets the limiter rows made before their keys were HMACs (bare hashes of
      // addresses, on purpose): every row but `global` leaves the comparison.
      if (at < 26 && content.login_failures) {
        for (const [k, row] of [...content.login_failures.rows]) if (row.key_hash !== "global") content.login_failures.rows.delete(k);
        before.login_failures = content.login_failures.rows.size;
      }
      for (const m of migrations.filter((m) => m.n > at)) executeFile(db.dir, m.path);
      const now = actualSchema(db.dir, virtual).tables;
      const gone = sorted(tables).filter((t) => !now.has(t));
      assert.deepEqual(gone, [], "tables dropped by a later migration");
      const after = counts(db.dir, tables);
      const lost = Object.keys(before).filter((t) => after[t] < before[t]).map((t) => `${t}: ${before[t]} -> ${after[t]}`);
      assert.deepEqual(lost, [], "tables that lost rows");
      assert.deepEqual(contentProblems(db.dir, content, virtual), [], "tables whose content changed");
    } finally {
      db.remove();
    }
  });
}

// api_tokens was rebuilt by 0005 and 0030 (scope CHECK): the rebuilt table must keep every
// constraint and trigger of the original, not only its rows.
test("api_tokens after every migration: scopes, unique hash, user cascade, index", () => {
  const db = makeStateDir();
  try {
    wrangler(["d1", "migrations", "apply", "DB", "--local", "--persist-to", db.dir]);
    const run = (sql) => d1Exec(db.dir, sql);
    run(`INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) VALUES
      (1, 'a', 'a', 'A', 'owner', 1, 1), (2, 'b', 'b', 'B', 'writer', 1, 1)`);
    run(`INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at) VALUES
      (1, 'r', 'h-read', 'read', 1), (1, 'w', 'h-writer', 'writer', 1), (2, 'o', 'h-owner', 'owner', 1), (1, 'c', 'h-clean', 'media_clean', 1)`);
    const refused = (sql, why) => assert.throws(() => run(sql), /constraint|CHECK|UNIQUE|FOREIGN/i, why);
    refused(`INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at) VALUES (1, 'x', 'h-x', 'admin', 1)`, "unknown scope");
    refused(`INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at) VALUES (1, 'x', 'h-read', 'read', 1)`, "duplicate hash");
    refused(`INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at) VALUES (99, 'x', 'h-y', 'read', 1)`, "missing user");
    // 0030 rebuilt the table again: the anonymity trigger of 0027 must still delete a token revoked
    // while the mode is on, and running 0030 a second time must keep every row and the trigger.
    const triggers = () => query(db.dir, "SELECT name FROM sqlite_master WHERE type = 'trigger' AND tbl_name = 'api_tokens'");
    assert.deepEqual(triggers(), [{ name: "api_tokens_anonymity" }]);
    const rows = () => query(db.dir, "SELECT id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at FROM api_tokens ORDER BY id");
    const before = rows();
    executeFile(db.dir, join(ROOT, "migrations/0030_token_media_clean_scope.sql"));
    assert.deepEqual(rows(), before, "a second run of 0030 changes no row");
    assert.deepEqual(triggers(), [{ name: "api_tokens_anonymity" }], "a second run keeps the trigger");
    run(`INSERT INTO settings (key, value_json, updated_at) VALUES ('anonymity', 'true', 1)`);
    run("UPDATE api_tokens SET revoked_at = 2 WHERE token_hash = 'h-clean'");
    assert.equal(query(db.dir, "SELECT COUNT(*) AS n FROM api_tokens WHERE token_hash = 'h-clean'")[0].n, 0, "revoked while on: deleted");
    run("DELETE FROM settings WHERE key = 'anonymity'");
    run("DELETE FROM users WHERE id = 1");
    assert.deepEqual(query(db.dir, "SELECT user_id, scope FROM api_tokens ORDER BY id"), [{ user_id: 2, scope: "owner" }]);
    assert.deepEqual(query(db.dir, "SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = 'api_tokens' AND name NOT LIKE 'sqlite_autoindex%'"), [{ name: "api_tokens_user" }]);
    assert.equal(query(db.dir, "SELECT COUNT(*) AS n FROM sqlite_master WHERE name LIKE 'api_tokens_new%'")[0].n, 0, "scratch table left behind");
  } finally {
    db.remove();
  }
});

// 0007 (media dedupe): sha256 is unique per uploader; NULL hashes and NULL uploaders never collide.
test("media after every migration: sha256 unique per uploader, NULLs distinct, lookup on the index", () => {
  const db = makeStateDir();
  try {
    wrangler(["d1", "migrations", "apply", "DB", "--local", "--persist-to", db.dir]);
    const run = (sql) => d1Exec(db.dir, sql);
    const h = "a".repeat(64);
    run(`INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) VALUES
      (1, 'a', 'a', 'A', 'owner', 1, 1), (2, 'b', 'b', 'B', 'writer', 1, 1)`);
    const media = (key, user, hash) =>
      `INSERT INTO media (r2_key, mime, bytes, width, height, uploaded_by, created_at, sha256) VALUES ('${key}', 'image/png', 1, 1, 1, ${user}, 1, ${hash === null ? "NULL" : `'${hash}'`})`;
    run(media("k1", 1, h));
    run(media("k2", 2, h));
    run(media("k3", 1, null));
    run(media("k4", 1, null));
    run(media("k5", "NULL", h));
    run(media("k6", "NULL", h));
    assert.throws(() => run(media("k7", 1, h)), /UNIQUE/i, "same uploader, same sha256");
    // Deleting an uploader clears uploaded_by; their hashed rows then collide with nothing.
    run("DELETE FROM users WHERE id = 2");
    run(media("k8", 1, "b".repeat(64)));
    assert.equal(query(db.dir, "SELECT COUNT(*) AS n FROM media")[0].n, 7);
    const plan = query(db.dir, `EXPLAIN QUERY PLAN SELECT id FROM media WHERE uploaded_by = 1 AND sha256 = '${h}'`);
    assert.ok(plan.some((r) => /media_uploader_sha256/.test(r.detail)), JSON.stringify(plan));
  } finally {
    db.remove();
  }
});

// 0014 (rate limits): applied and recorded like every migration (`blog deploy` tracks them
// the way wrangler does); upload_usage has one row per day, never negative; log_claims takes a
// caller's minute once (INSERT OR IGNORE writes nothing the second time); a re-run changes nothing.
test("upload_usage and log_claims after every migration: recorded, one row per day or claim, bytes >= 0", () => {
  const db = makeStateDir();
  try {
    wrangler(["d1", "migrations", "apply", "DB", "--local", "--persist-to", db.dir]);
    const names = query(db.dir, "SELECT name FROM d1_migrations").map((r) => r.name);
    assert.ok(names.includes("0014_rate_limits.sql"), JSON.stringify(names));
    assert.deepEqual(
      query(db.dir, "PRAGMA table_info(upload_usage)").map((c) => [c.name, c.type, c.pk]),
      [["day", "INTEGER", 1], ["bytes", "INTEGER", 0]],
    );
    const run = (sql) => d1Exec(db.dir, sql);
    run("INSERT INTO upload_usage (day, bytes) VALUES (20000, 5)");
    assert.throws(() => run("INSERT INTO upload_usage (day, bytes) VALUES (20000, 6)"), /UNIQUE|PRIMARY/i);
    assert.throws(() => run("INSERT INTO upload_usage (day, bytes) VALUES (20001, -1)"), /CHECK/i);
    run("INSERT OR IGNORE INTO log_claims (key, minute) VALUES ('write:token:1', 7)");
    run("INSERT OR IGNORE INTO log_claims (key, minute) VALUES ('write:token:1', 7)");
    run("INSERT OR IGNORE INTO log_claims (key, minute) VALUES ('write:token:2', 7)");
    assert.throws(() => run("INSERT INTO log_claims (key, minute) VALUES ('write:token:1', 7)"), /UNIQUE|PRIMARY/i);
    assert.equal(query(db.dir, "SELECT COUNT(*) AS n FROM log_claims")[0].n, 2);
    executeFile(db.dir, join(MIGRATIONS, "0014_rate_limits.sql"));
    assert.deepEqual(query(db.dir, "SELECT day, bytes FROM upload_usage"), [{ day: 20000, bytes: 5 }], "a re-run keeps the rows");
    assert.equal(query(db.dir, "SELECT COUNT(*) AS n FROM log_claims")[0].n, 2, "a re-run keeps the claims");
  } finally {
    db.remove();
  }
});

// 0018 (D1 write counters, issue #197): applied and recorded; one row per caller; the Worker's
// upsert (crates/worker/src/d1/log.rs, count_write) counts to the minute's limit and the day's
// row cap, then writes nothing (changes 0) and leaves the row; a later minute or day restarts
// its count; a re-run keeps the rows.
test("rate_counts after every migration: one row per caller, the upsert stops at either limit, a re-run keeps rows", () => {
  const db = makeStateDir();
  try {
    wrangler(["d1", "migrations", "apply", "DB", "--local", "--persist-to", db.dir]);
    const names = query(db.dir, "SELECT name FROM d1_migrations").map((r) => r.name);
    assert.ok(names.includes("0018_rate_counts.sql"), JSON.stringify(names));
    assert.deepEqual(
      query(db.dir, "PRAGMA table_info(rate_counts)").map((c) => [c.name, c.type, c.notnull, c.pk]),
      [["key", "TEXT", 1, 1], ["minute", "INTEGER", 1, 0], ["n", "INTEGER", 1, 0], ["day", "INTEGER", 1, 0], ["day_rows", "INTEGER", 1, 0]],
    );
    // count_write's statement with a minute limit of 2 and a day cap of 10.
    const count = (key, minute, day) =>
      d1Exec(db.dir, `INSERT INTO rate_counts (key, minute, n, day, day_rows) SELECT '${key}', ${minute}, 1, ${day}, 0 WHERE 10 IS NULL OR 10 > 0
        ON CONFLICT (key) DO UPDATE SET n = CASE WHEN excluded.minute > minute THEN 1 ELSE n + 1 END,
        minute = max(minute, excluded.minute), day_rows = CASE WHEN excluded.day > day THEN 0 ELSE day_rows END,
        day = max(day, excluded.day)
        WHERE (excluded.minute > minute OR n < 2) AND (10 IS NULL OR (CASE WHEN excluded.day > day THEN 0 ELSE day_rows END) < 10)`);
    const rows = () => query(db.dir, "SELECT key, minute, n, day, day_rows FROM rate_counts ORDER BY key");
    count("write:token:1", 7, 1);
    count("write:token:1", 7, 1);
    count("write:token:1", 7, 1);
    count("write:user:2", 7, 1);
    assert.deepEqual(rows(), [{ key: "write:token:1", minute: 7, n: 2, day: 1, day_rows: 0 }, { key: "write:user:2", minute: 7, n: 1, day: 1, day_rows: 0 }]);
    count("write:token:1", 8, 1);
    assert.deepEqual(rows()[0], { key: "write:token:1", minute: 8, n: 1, day: 1, day_rows: 0 });
    d1Exec(db.dir, "UPDATE rate_counts SET day_rows = day_rows + 10 WHERE key = 'write:token:1' AND day = 1");
    count("write:token:1", 9, 1);
    assert.deepEqual(rows()[0], { key: "write:token:1", minute: 8, n: 1, day: 1, day_rows: 10 }, "at the day's cap: unchanged");
    count("write:token:1", 9, 2);
    assert.deepEqual(rows()[0], { key: "write:token:1", minute: 9, n: 1, day: 2, day_rows: 0 }, "a new day");
    assert.throws(() => d1Exec(db.dir, "INSERT INTO rate_counts (key, minute, n, day, day_rows) VALUES ('write:user:2', 9, 1, 1, 0)"), /UNIQUE|PRIMARY/i);
    assert.throws(() => d1Exec(db.dir, "INSERT INTO rate_counts (key, minute, n, day, day_rows) VALUES ('write:user:3', 9, 0, 1, 0)"), /CHECK/i);
    assert.throws(() => d1Exec(db.dir, "INSERT INTO rate_counts (key, minute, n, day, day_rows) VALUES ('write:user:3', 9, 1, 1, -1)"), /CHECK/i);
    executeFile(db.dir, join(MIGRATIONS, "0018_rate_counts.sql"));
    assert.equal(rows().length, 2, "a re-run keeps the rows");
  } finally {
    db.remove();
  }
});

// The default theme was renamed `minimal` -> `spring` after schema 8: a site that saved theme
// options under `minimal` must find them under `spring` once the later migrations ran.
test("theme options saved under minimal are under spring after the upgrade", () => {
  const db = makeStateDir();
  try {
    for (const m of migrations.filter((m) => m.n <= 8)) executeFile(db.dir, m.path);
    d1Exec(db.dir, `INSERT INTO extension_options (owner_kind, owner_id, key, value_json, updated_at) VALUES
      ('theme', 'minimal', 'accent', '"#336699"', 10),
      ('theme', 'minimal', 'excerpt_words', '25', 11),
      ('theme', 'minimal', 'style', '"writer"', 12),
      ('plugin', 'minimal', 'accent', '"#000000"', 13)`);
    for (const m of migrations.filter((m) => m.n > 8)) executeFile(db.dir, m.path);
    const rows = (id, kind = "theme") =>
      query(db.dir, `SELECT key, value_json, updated_at FROM extension_options WHERE owner_kind = '${kind}' AND owner_id = '${id}' ORDER BY key`);
    const saved = [
      { key: "accent", value_json: '"#336699"', updated_at: 10 },
      { key: "excerpt_words", value_json: "25", updated_at: 11 },
      { key: "style", value_json: '"writer"', updated_at: 12 },
    ];
    assert.deepEqual(rows("spring"), saved, "options the site saved for the default theme");
    assert.deepEqual(rows("minimal"), saved, "the old rows stay for the Worker that was live during the upgrade");
    assert.deepEqual(rows("spring", "plugin"), [], "plugin options are not theme options");
  } finally {
    db.remove();
  }
});

// 0020 (spring width became a px number): old choices map to px, Standard and anything that is
// not a whole number from 480 to 1280 is deleted (the default), a valid number and every other
// option row stay, and a re-run changes nothing.
test("spring width rows after 0020: narrow 532, wide 684, the rest valid or gone, a re-run changes nothing", () => {
  const db = makeStateDir();
  try {
    const before = migrations.filter((m) => m.n < 20);
    for (const m of before) executeFile(db.dir, m.path);
    const seeds = {
      narrow: `'"narrow"'`,
      standard: `'"standard"'`,
      wide: `'"wide"'`,
      garbage: `'"garbage"'`,
      notjson: `'garbage'`,
      fraction: `'600.5'`,
      text900: `'"900"'`,
      n900: `'900'`,
      n480: `'480'`,
      n1280: `'1280'`,
      n2000: `'2000'`,
      n479: `'479'`,
    };
    // One theme option row per case: the primary key allows one `width` per theme, so each case
    // is a theme id here, and the real spring row is added below.
    const row = (id, v) => `('theme', '${id}', 'width', ${v}, 7)`;
    d1Exec(
      db.dir,
      `INSERT INTO extension_options (owner_kind, owner_id, key, value_json, updated_at) VALUES ${Object.entries(seeds)
        .map(([id, v]) => row(id, v))
        .join(", ")}, ('theme', 'spring', 'accent', '"#123456"', 7), ('plugin', 'spring', 'width', '"wide"', 7), ('theme', 'other', 'width', '"wide"', 7)`,
    );
    const m20 = migrations.find((m) => m.n === 20);
    assert.ok(m20, "no migration 0020");
    const all = () => query(db.dir, "SELECT owner_kind, owner_id, key, value_json, updated_at FROM extension_options ORDER BY owner_kind, owner_id, key");
    // Each case in turn as the spring row: 0020 touches only theme/spring/width.
    const want = { narrow: "532", standard: null, wide: "684", garbage: null, notjson: null, fraction: null, text900: null, n900: "900", n480: "480", n1280: "1280", n2000: null, n479: null };
    for (const [id, v] of Object.entries(seeds)) {
      d1Exec(db.dir, `DELETE FROM extension_options WHERE owner_kind = 'theme' AND owner_id = 'spring' AND key = 'width'`);
      d1Exec(db.dir, `INSERT INTO extension_options (owner_kind, owner_id, key, value_json, updated_at) VALUES ${row("spring", v)}`);
      const others = all().filter((r) => !(r.owner_kind === "theme" && r.owner_id === "spring" && r.key === "width"));
      executeFile(db.dir, m20.path);
      const spring = () => query(db.dir, "SELECT value_json, updated_at FROM extension_options WHERE owner_kind = 'theme' AND owner_id = 'spring' AND key = 'width'");
      assert.deepEqual(spring(), want[id] === null ? [] : [{ value_json: want[id], updated_at: 7 }], `${id}: spring width after 0020`);
      const rest = () => all().filter((r) => !(r.owner_kind === "theme" && r.owner_id === "spring" && r.key === "width"));
      assert.deepEqual(rest(), others, `${id}: rows other than spring's width are untouched`);
      const once = all();
      executeFile(db.dir, m20.path);
      assert.deepEqual(all(), once, `${id}: a re-run changes nothing`);
    }
    // Applied through wrangler like every migration, it is recorded as 0020.
    const fresh = makeStateDir();
    try {
      wrangler(["d1", "migrations", "apply", "DB", "--local", "--persist-to", fresh.dir]);
      const names = query(fresh.dir, "SELECT name FROM d1_migrations").map((r) => r.name);
      assert.ok(names.includes("0020_spring_width_px.sql"), JSON.stringify(names));
    } finally {
      fresh.remove();
    }
  } finally {
    db.remove();
  }
});
