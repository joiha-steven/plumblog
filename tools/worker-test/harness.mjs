// Starts the real Rust Worker under `wrangler dev` with local D1/R2, for HTTP-level tests.
// Run through scripts/worker-test: it installs the pinned tools, builds the wasm once
// (node --test runs files in parallel processes) and sets WORKER_TEST_RUN_DIR.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createHash, createHmac, randomUUID } from "node:crypto";
import { cpSync, existsSync, linkSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve, sep } from "node:path";
import { afterEach, beforeEach } from "node:test";
import { fileURLToPath } from "node:url";

// node:sqlite is unflagged from Node 22.13 (tools/package.json engines). Say so, not "ERR_UNKNOWN_BUILTIN_MODULE".
let DatabaseSync;
try {
  ({ DatabaseSync } = await import("node:sqlite"));
} catch (e) {
  throw new Error(`worker-test needs node:sqlite (Node >= 22.13); this is Node ${process.versions.node}: ${e.message}`, { cause: e });
}

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const CONFIG = join(ROOT, "tools/wrangler.dev.toml");
const WRANGLER = join(ROOT, "tools/node_modules/.bin/wrangler");
// scripts/worker-test removes this dir and kills the process groups recorded in it,
// as a second line of defence if this process dies without running its own cleanup.
const RUN_DIR = process.env.WORKER_TEST_RUN_DIR ?? tmpdir();
// The test build (scripts/worker-test), apart from target/worker-dev that the config names
// for scripts/admin-dev, so tests never replace files under a running dev server.
const OUT = process.env.WORKER_TEST_OUT ?? join(ROOT, "target/worker-test");
/** The static assets scripts/assemble-assets laid out for this build. */
export const ASSETS_DIR = join(OUT, "assets");
// Readiness and helper-process bounds. A start is migrations (or their copy) + seed + wrangler dev's
// build of the worker: about 5 s idle, 17 s under a loaded 16-core run (measured); on a CI box so loaded that its
// shard ran 504 s, three parallel starts took over 60 s (run 48637564099, harness.test.mjs). 120 s
// costs nothing when a start dies: the loop below stops at once on an early exit or a foreign Worker.
const READY_TIMEOUT_MS = 120_000;
// One wrangler helper run (`d1 migrations apply`): about 9 s idle; a hang here must fail, not stall the file.
const HELPER_TIMEOUT_MS = 60_000;
// How long SQLite itself waits for a lock held by workerd or another connection before it gives
// up (SQLITE_BUSY). The Worker's own writes are single statements or short batches, so waits are
// expected to be milliseconds (harness.test.mjs checks both directions with a lock held for
// 1.5 s); 10 s is far below the per-test timeout. It is the database's own lock wait, not a
// test-level retry: a lock held longer still fails the test.
const SQLITE_BUSY_MS = 10_000;

// Keep wrangler quiet and non-interactive; never phone home from tests.
const ENV = { ...process.env, WRANGLER_SEND_METRICS: "false", CI: "1", NO_COLOR: "1" };

function run(cmd, args) {
  const r = spawnSync(cmd, args, { cwd: ROOT, env: ENV, encoding: "utf8", timeout: HELPER_TIMEOUT_MS });
  if (r.status !== 0) {
    const why = r.error?.code === "ETIMEDOUT" ? `timed out after ${HELPER_TIMEOUT_MS} ms` : `exit ${r.status ?? r.signal}`;
    throw new Error(`${cmd} ${args.join(" ")} failed (${why})\n${r.stdout}\n${r.stderr}`);
  }
  return r.stdout;
}

// `wrangler d1 migrations apply` runs one statement batch per file and took as long as the rest
// of a start together (8.8 s for 52 files on an idle 16-core machine; a whole start on CI
// 21-25 s, #914). The first start of a run applies them once into the run dir and every later
// one copies that database. The name carries the migrations' hash, and the rename is atomic, so
// a half-built or stale copy is never used; files racing for it each build and one wins.
const MIGRATIONS = join(ROOT, "migrations");
function migratedState() {
  const hash = createHash("sha256");
  for (const f of readdirSync(MIGRATIONS).sort()) hash.update(f).update("\0").update(readFileSync(join(MIGRATIONS, f)));
  const dir = join(RUN_DIR, `plumblog-d1-template-${hash.digest("hex").slice(0, 16)}`);
  if (existsSync(dir)) return dir;
  const building = mkdtempSync(join(RUN_DIR, "plumblog-d1-building-"));
  try {
    run(WRANGLER, ["d1", "migrations", "apply", "DB", "--local", "--config", CONFIG, "--persist-to", building]);
    renameSync(building, dir);
  } catch (e) {
    if (!existsSync(dir)) throw e;
  } finally {
    rmSync(building, { recursive: true, force: true });
  }
  return dir;
}

// Ports come from a range below every OS's ephemeral range (Linux 32768+, macOS 49152+), so
// nothing that binds port 0 (workerd's own sockets, other tools) can take one. Within the range
// a lock file per port, created with O_EXCL, hands each port to one starter at a time across
// all parallel test files and concurrent runs. The old way (bind port 0, close, pass the number
// to wrangler seconds later, after migrations and seeding) left a window in which two files
// could get the same port, and one then reached the other's Worker or died with "Address
// already in use".
const PORT_LO = 20_000;
const PORT_COUNT = 10_000;
// Per user: on a shared Linux /tmp another user's directory would refuse us (EACCES).
export const PORT_DIR = join(tmpdir(), `plumblog-worker-test-ports-${process.getuid?.() ?? "u"}`);

function alive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (e) {
    return e.code === "EPERM";
  }
}

/**
 * Takes the lock file for a port. The pid is in the file from the moment the name exists
 * (written to a temp file, then link()ed: link fails if the name is taken), so nobody reads an
 * empty lock. A lock whose owner is gone is taken over by renaming it away first, never by
 * unlinking: a second process that also saw it stale cannot delete a lock another process has
 * just created, it finds a live pid in what it renamed and puts it back. Anything unreadable
 * counts as held; the caller moves on to the next port and verifies with ownsLock().
 */
export function claim(lock) {
  const tmp = `${lock}.${process.pid}.${randomUUID()}`;
  writeFileSync(tmp, String(process.pid));
  try {
    for (let attempt = 0; attempt < 2; attempt++) {
      try {
        linkSync(tmp, lock);
        return true;
      } catch (e) {
        if (e.code !== "EEXIST") throw e;
      }
      let owner;
      try {
        owner = Number(readFileSync(lock, "utf8"));
      } catch {
        return false; // released or replaced between the two calls: held by someone
      }
      if (!owner || alive(owner)) return false; // no pid at all: not ours to judge
      const aside = `${lock}.stale.${process.pid}.${randomUUID()}`;
      try {
        renameSync(lock, aside);
      } catch {
        return false; // someone else took it over first
      }
      const moved = Number(readFileSync(aside, "utf8"));
      if (!moved || alive(moved)) {
        // It was not the stale lock we read but a live one created meanwhile: give it back.
        try {
          linkSync(aside, lock);
        } catch {
          // Taken again already; the owner's ownsLock() check will notice.
        }
        rmSync(aside, { force: true });
        return false;
      }
      rmSync(aside, { force: true });
    }
    return false;
  } finally {
    rmSync(tmp, { force: true });
  }
}

/** Whether the lock file still names this process (a takeover race may have moved it). */
export function ownsLock(lock) {
  try {
    return Number(readFileSync(lock, "utf8")) === process.pid;
  } catch {
    return false;
  }
}

function bindable(port) {
  return new Promise((ok) => {
    const s = createServer();
    s.unref();
    s.on("error", () => ok(false));
    s.listen(port, "127.0.0.1", () => s.close(() => ok(true)));
  });
}

/** A port nobody else holds, with the lock file that keeps it ours until released. */
async function reservePort() {
  mkdirSync(PORT_DIR, { recursive: true });
  const first = Math.floor(Math.random() * PORT_COUNT);
  for (let i = 0; i < PORT_COUNT; i++) {
    const port = PORT_LO + ((first + i) % PORT_COUNT);
    const lock = join(PORT_DIR, String(port));
    if (!claim(lock)) continue;
    if ((await bindable(port)) && ownsLock(lock)) return { port, lock };
    if (ownsLock(lock)) rmSync(lock, { force: true }); // held by something that is not a test worker
  }
  throw new Error(`no free port in ${PORT_LO}..${PORT_LO + PORT_COUNT - 1}`);
}

// Per-test timeout that names the test. Longest test measured: about 12 s idle on 16 cores (the
// webhook timeout test waits 10 s by design); a 2-core CI runner is about 3x slower. 120 s is
// 10x the slowest test and well under the 20 min a CI cancel takes. Not node:test's `timeout`:
// that cannot be set once for every test, and `--test-timeout` bounds a whole file.
// Exiting runs the exit handler below, so the Workers die with the process.
// WORKER_TEST_TEST_TIMEOUT_MS exists for harness.test.mjs only.
const TEST_TIMEOUT_MS = Number(process.env.WORKER_TEST_TEST_TIMEOUT_MS ?? 120_000);
let testTimer = null;
beforeEach((t) => {
  testTimer = setTimeout(() => {
    console.error(`worker-test: FAIL: test "${t.fullName ?? t.name}" in ${basename(process.argv[1] ?? "?")} ran over ${TEST_TIMEOUT_MS / 1000} s; stopping this file`);
    process.exit(1);
  }, TEST_TIMEOUT_MS);
  testTimer.unref();
});
afterEach(() => {
  clearTimeout(testTimer);
  testTimer = null;
});

// Every live wrangler group and temp dir, so Ctrl-C or a crash cannot leak them.
const live = new Set();
function cleanupSync(entry) {
  if (!live.has(entry)) return; // already cleaned; never signal a pid that may be reused
  for (const db of entry.held?.values() ?? []) db.close();
  if (entry.pgid) {
    try {
      process.kill(-entry.pgid, "SIGKILL");
    } catch {
      // Group already gone.
    }
  }
  if (!entry.keepState) rmSync(entry.state, { recursive: true, force: true });
  if (entry.pgidFile) rmSync(entry.pgidFile, { force: true });
  if (entry.portLock) rmSync(entry.portLock, { force: true });
  live.delete(entry);
}
process.on("exit", () => [...live].forEach(cleanupSync));
// node:test fails the running test on a stray error and carries on, but rethrows one it cannot
// attribute to a test; that ends the process (exit code 7) without an "exit" event, and
// the Workers would outlive it. So kill them only when no test is running (testTimer is set
// between beforeEach and afterEach). Prepend: this runs before node:test's own listener.
process.prependListener("uncaughtException", () => {
  if (testTimer === null) [...live].forEach(cleanupSync);
});
for (const sig of ["SIGINT", "SIGTERM", "SIGHUP"]) {
  process.on(sig, () => {
    [...live].forEach(cleanupSync);
    process.exit(128 + ({ SIGHUP: 1, SIGINT: 2, SIGTERM: 15 })[sig]);
  });
}

/**
 * The one database file of a local D1 / R2 object under a `--persist-to` dir. miniflare names it by a hash of
 * the binding, so it is found by listing, never guessed. Returns null when the directory does not exist yet
 * (R2 has none until the first object is written); several files is an error.
 */
function sqliteFileIn(state, sub) {
  const dir = join(state, "v3", sub);
  let files;
  try {
    files = readdirSync(dir).filter((f) => f.endsWith(".sqlite") && f !== "metadata.sqlite"); // metadata.sqlite is miniflare's own bookkeeping
  } catch (e) {
    if (e.code === "ENOENT") return null;
    throw e;
  }
  if (files.length > 1) throw new Error(`expected one .sqlite file in ${dir}, found ${files.length}: ${files.join(", ")}`);
  return files.length ? join(dir, files[0]) : null;
}
export function d1File(state) {
  const f = sqliteFileIn(state, "d1/miniflare-D1DatabaseObject");
  if (!f) throw new Error(`no local D1 database under ${state}; \`wrangler d1 migrations apply\` creates it`);
  return f;
}
export const r2File = (state) => sqliteFileIn(state, "r2/miniflare-R2BucketObject");
/** The local Cache API database (table `_mf_entries`, one row per key), or null before the first put. */
export const cacheFile = (state) => sqliteFileIn(state, "cache/miniflare-CacheObject");

/**
 * Keeps one idle connection open to `file` while its Worker runs, so a test's own connection is never
 * the last to close. workerd closes a local database after 10 s without a request; SQLite then lets the
 * last connection that closes delete the WAL files, and a Worker query that reopens the database at that
 * moment fails ("internal error", or "attempt to write a readonly database"). A webhook's 10 s timeout
 * hits exactly that moment. Nothing is read through it after the first look, so it holds no lock.
 */
function holdOpen(file) {
  const entry = [...live].find((e) => e.held && file.startsWith(e.state + sep));
  if (!entry || entry.held.has(file)) return;
  const db = new DatabaseSync(file);
  entry.held.set(file, db);
  db.exec(`PRAGMA busy_timeout = ${SQLITE_BUSY_MS}`);
  db.prepare("SELECT count(*) FROM sqlite_master").all(); // SQLite opens the WAL on the first read only
}

/**
 * Runs `fn(db)` on a fresh connection to a local SQLite file, then closes it. Fresh each call: a
 * long-lived connection returned stale rows while workerd wrote through its own.
 */
function withDb(file, fn) {
  holdOpen(file);
  const db = new DatabaseSync(file);
  try {
    db.exec(`PRAGMA busy_timeout = ${SQLITE_BUSY_MS}`);
    return fn(db);
  } finally {
    db.close();
  }
}

const plain = (rows) => rows.map((r) => ({ ...r }));
// What may follow a statement without being another one: whitespace, `;`, comments.
const nothingLeft = (text) => text.replace(/--[^\n]*|\/\*[\s\S]*?\*\//g, "").replace(/[\s;]/g, "") === "";

/**
 * Runs `sql` one statement at a time (SQLite's own parser finds the end of each: `prepare` alone
 * silently drops everything after the first statement). Returns the rows of each statement that
 * returns columns, null for the others. Statements are prepared one by one, so a later one may use
 * what an earlier one created.
 */
function eachStatement(db, sql) {
  const out = [];
  for (let rest = sql; !nothingLeft(rest); ) {
    const st = db.prepare(rest);
    out.push(st.columns().length > 0 ? plain(st.all()) : (st.run(), null));
    rest = rest.slice(st.sourceSQL.length);
  }
  return out;
}

/** The same, in one transaction that takes the write lock first: the Worker never sees half a batch. */
function inTransaction(db, fn) {
  db.exec("BEGIN IMMEDIATE");
  try {
    const r = fn();
    db.exec("COMMIT");
    return r;
  } catch (e) {
    try {
      db.exec("ROLLBACK");
    } catch {
      // The failed statement already ended the transaction; the original error matters.
    }
    throw e;
  }
}

/**
 * Rows of exactly ONE statement that returns rows (SELECT, WITH, RETURNING, PRAGMA) on the local
 * D1 in `state`, which a running Worker has open. A statement that returns no rows (use d1Exec)
 * or a second statement is an error, never silently dropped. Not read-only on purpose: SQLite
 * refuses a read-only open of a WAL database whose -shm is gone.
 */
export function d1Query(state, sql) {
  return withDb(d1File(state), (db) => {
    const res = eachStatement(db, sql);
    if (res.length !== 1 || res[0] === null) throw new Error(`d1Query needs exactly one statement that returns rows (use d1Exec for writes); got ${res.length}: ${sql}`);
    return res[0];
  });
}

/** Rows of each single-statement query, in order, on one connection (migrations.test.mjs). */
export function d1QueryEach(state, sqls) {
  return withDb(d1File(state), (db) =>
    sqls.map((sql) => {
      const res = eachStatement(db, sql);
      if (res.length !== 1 || res[0] === null) throw new Error(`d1QueryEach needs one statement that returns rows per entry; got ${res.length}: ${sql}`);
      return res[0];
    }),
  );
}

/**
 * Runs write SQL (one or many statements, in one transaction) on the local D1 in `state`; SQLite
 * waits for workerd's lock. A statement that returns rows is an error: use d1Query for those.
 */
export function d1Exec(state, sql) {
  withDb(d1File(state), (db) =>
    inTransaction(db, () => {
      const res = eachStatement(db, sql);
      if (res.some((r) => r !== null)) throw new Error(`d1Exec statements must not return rows (use d1Query): ${sql}`);
    }),
  );
}

/** Runs `[{sql, params}]` (one statement each, params bound in order) in one transaction. */
export function d1Batch(state, stmts) {
  withDb(d1File(state), (db) =>
    inTransaction(db, () => {
      for (const { sql, params } of stmts) db.prepare(sql).run(...params);
    }),
  );
}

/**
 * For test helpers that take either: SQL whose first statement returns rows is a query (exactly
 * one statement, as d1Query); anything else is a write batch (d1Exec) and returns [].
 */
export function d1Sql(state, sql) {
  const first = withDb(d1File(state), (db) => db.prepare(sql).columns().length > 0);
  if (first) return d1Query(state, sql);
  d1Exec(state, sql);
  return [];
}

/** Size of an object in the Worker's local R2 bucket (from its metadata table), or null when absent. */
export function r2SizeIn(state, key) {
  const file = r2File(state);
  if (file === null) return null; // no object was ever written
  const rows = withDb(file, (db) => db.prepare("SELECT size FROM _mf_objects WHERE key = ?").all(key));
  return rows.length ? Number(rows[0].size) : null;
}

/** Runs wrangler with the dev config; throws with its output on failure. */
export function wrangler(args, config = CONFIG) {
  return run(WRANGLER, [...args, "--config", config]);
}

/**
 * A fresh directory for a local D1 (`--persist-to`), removed by remove() and, like the
 * Worker's state, on exit, Ctrl-C or a crash.
 */
export function makeStateDir() {
  const entry = { state: mkdtempSync(join(RUN_DIR, "plumblog-d1-")), pgid: null, pgidFile: null, portLock: null };
  live.add(entry);
  return { dir: entry.state, remove: () => cleanupSync(entry) };
}

/**
 * Applies migrations to a fresh local D1 and starts the Worker. Call stop() when done.
 * `seedSql` runs after the migrations, before the Worker starts (test data only); it may be a
 * function of the Worker's URL (e.g. to configure the site origin); `vars`
 * become `--var KEY:VALUE` (wrangler dev's way to set vars and secrets per run).
 * Ready means this start's own Worker answered with its own token (`/__instance`), not just
 * that something answers on the port. `port` pins the port; only the harness's own test uses it.
 * `assets` replaces the static assets directory (default: the build's, see `ASSETS_DIR`).
 */
/**
 * Empties the database and saves the sample site (settings, posts, tags, one translated pair).
 * `specimen` adds the specimen post in six languages (crates/worker/specimen/): off by default,
 * so no other test's lists and counts change.
 */
export async function seedSample(worker, { specimen = false } = {}) {
  const res = await fetch(`${worker.url}/__seed${specimen ? "?specimen=1" : ""}`, { method: "POST" });
  if (res.status !== 200) throw new Error(`/__seed: ${res.status} ${await res.text()}`);
}

/** tools/wrangler.dev.toml without the sections that bind `names`, its relative paths made absolute. */
function configWithout(names) {
  const sections = readFileSync(CONFIG, "utf8").split(/\n(?=\[)/);
  const kept = sections.filter((s) => !names.some((n) => new RegExp(`^(?:binding|name) = "${n}"$`, "m").test(s)));
  if (kept.length !== sections.length - names.length) throw new Error(`unbind: not every one of ${names} is bound in ${CONFIG}`);
  return kept.join("\n").replaceAll('"../', `"${ROOT}/`);
}

// The master of the limiter keys every test Worker gets (the real one is the LIMIT_KEY secret).
export const TEST_LIMIT_KEY = "7e".repeat(32);

/**
 * The limiter key the Worker makes of `text` (crates/worker/src/limit_key.rs): HMAC-SHA-256
 * under the key derived from the master and the epoch. `master` is the LIMIT_KEY bytes; a site
 * without one derives it from WEBHOOK_KEY (pass `{ webhookKey }`).
 */
export function limitKey(text, { epoch = 0, master = Buffer.from(TEST_LIMIT_KEY, "hex"), webhookKey = null } = {}) {
  const hmac = (key, data) => createHmac("sha256", key).update(data).digest();
  const root = webhookKey === null ? master : hmac(webhookKey.trim(), "plumblog limit key v1");
  const n = Buffer.alloc(8);
  n.writeBigUInt64BE(BigInt(epoch));
  return hmac(hmac(root, Buffer.concat([Buffer.from("plumblog limit epoch "), n])), text).toString("hex");
}

/**
 * Starts one Worker per config, one after another, and answers them in order; a failed start
 * stops the ones already up. Never start Workers with Promise.all: each cold start runs wrangler,
 * workerd and the wasm compile, and several at once on a CI runner, beside other files' Workers,
 * miss the 60 s ready window (limit-key.test.mjs after #341, theme.test.mjs, entry.test.mjs
 * "pushed theme" after #488). Each start's time is printed so the headroom shows in the log.
 */
export async function startWorkers(configs) {
  const who = basename(process.argv[1] ?? "worker-test");
  const started = [];
  try {
    for (const [i, config] of configs.entries()) {
      const t0 = Date.now();
      started.push(await startWorker(config));
      console.error(`${who}: Worker ${i + 1}/${configs.length} ready in ${((Date.now() - t0) / 1000).toFixed(1)} s`);
    }
  } catch (e) {
    await Promise.all(started.map((w) => w.stop()));
    throw e;
  }
  return started;
}

export async function startWorker({ seedSql = null, vars = {}, port: pinned = null, assets = ASSETS_DIR, state = null, main = join(OUT, "entry.mjs"), unbind = [], config: given = CONFIG } = {}) {
  // `main`: a test-only module wrapping the build's entry.mjs (stats.test.mjs fakes bindings there).
  // `config`: another wrangler config (golden-release.mjs serves a release bundle's Worker and assets).
  // `unbind`: binding names to leave out, as a deploy without them (e.g. ["STATS"]).
  // `state`: the dir a previous worker left (stop({ keepState: true })): same D1 and cache, new isolate.
  const entry = { state: state ?? mkdtempSync(join(RUN_DIR, "plumblog-wrangler-")), pgid: null, pgidFile: null, portLock: null, keepState: false };
  live.add(entry);
  let config = given;
  if (unbind.length > 0) writeFileSync((config = join(entry.state, "wrangler.toml")), configWithout(unbind));
  const common = ["--config", config, "--persist-to", entry.state];
  const who = basename(process.argv[1] ?? "worker-test");
  const token = randomUUID();
  let port;
  try {
    if (pinned === null) {
      const r = await reservePort();
      port = r.port;
      entry.portLock = r.lock;
    } else {
      port = pinned;
    }
    const url = `http://127.0.0.1:${port}`;
    entry.url = url;
    // Only under scripts/worker-test (its run dir is removed afterwards) and for the dev config:
    // another config names its own migrations (golden-release.mjs).
    if (state === null) {
      if (process.env.WORKER_TEST_RUN_DIR && given === CONFIG) cpSync(migratedState(), entry.state, { recursive: true });
      else run(WRANGLER, ["d1", "migrations", "apply", "DB", "--local", ...common]);
    }
    const sql = typeof seedSql === "function" ? seedSql(url) : seedSql;
    if (sql) {
      // No Worker runs yet and nothing else has this file open: nothing to lock against.
      d1Exec(entry.state, sql);
    }
  } catch (e) {
    cleanupSync(entry);
    throw e;
  }
  const url = entry.url;

  // detached: wrangler starts workerd children; killing the group stops them all.
  // The inspector port 0 lets the OS pick: nothing here connects to it.
  const child = spawn(
    WRANGLER,
    ["dev", main, "--assets", assets, ...common, "--ip", "127.0.0.1", "--port", String(port), "--inspector-port", "0",
      "--show-interactive-dev-session=false", "--log-level", "log",
      // Serves /__scheduled so tests can fire the cron trigger.
      "--test-scheduled",
      // A var set to null is left out: a site without that secret.
      ...Object.entries({ LIMIT_KEY: TEST_LIMIT_KEY, ...vars, PLUMBLOG_TEST_INSTANCE: token }).filter(([, v]) => v !== null).flatMap(([k, v]) => ["--var", `${k}:${v}`])],
    { cwd: ROOT, env: ENV, detached: true, stdio: ["ignore", "pipe", "pipe"] },
  );
  // A suite that fails (or a hook that throws before stop() is reachable) must not keep node
  // alive on these handles; the exit handler above then kills the group.
  child.unref();
  child.stdout.unref();
  child.stderr.unref();
  entry.pgid = child.pid;
  entry.pgidFile = join(RUN_DIR, `${child.pid}.pgid`);
  writeFileSync(entry.pgidFile, "");
  let log = "";
  child.stdout.on("data", (d) => (log += d));
  child.stderr.on("data", (d) => (log += d));
  let exited = null;
  child.on("exit", (code, signal) => (exited = code ?? signal));

  const stop = ({ keepState = false } = {}) =>
    new Promise((ok) => {
      entry.keepState = keepState;
      // Waiting for the exit needs a live handle, or node sees an empty loop and cancels the test.
      child.ref();
      if (exited !== null) {
        cleanupSync(entry);
        return ok();
      }
      const fallback = setTimeout(() => {
        cleanupSync(entry);
        ok();
      }, 5_000);
      child.once("exit", () => {
        clearTimeout(fallback);
        cleanupSync(entry);
        ok();
      });
      try {
        process.kill(-child.pid, "SIGTERM");
      } catch {
        // Already gone between the check and the kill.
      }
    });

  const deadline = Date.now() + READY_TIMEOUT_MS;
  let last = "no response yet";
  let foreign = null;
  while (Date.now() < deadline) {
    if (exited !== null) {
      await stop();
      throw new Error(`${who}: wrangler dev on ${url} exited early (${exited}):\n${log}`);
    }
    try {
      // A restart on kept state is ready on /healthz, which the JS entry answers without loading
      // wasm; /__instance would load it and defeat entry.test.mjs. The port is ours (lock held).
      const res = await fetch(`${url}${state === null ? "/__instance" : "/healthz"}`, { signal: AbortSignal.timeout(2_000) });
      const body = state === null ? await res.text() : (await res.text(), token);
      last = `HTTP ${res.status} ${JSON.stringify(body.slice(0, 80))}`;
      if (res.status === 200 && body === token && exited === null) {
        entry.held = new Map();
        holdOpen(d1File(entry.state));
        // Read the running Worker's local D1 / R2 (test assertions only), straight from the files.
        const query = (sql) => d1Query(entry.state, sql);
        const exec = (sql) => d1Exec(entry.state, sql);
        const r2Size = (key) => r2SizeIn(entry.state, key);
        // The Worker's console output reaches us a moment after the response (waitUntil work, pipe
      // flush): wait for the line with a deadline instead of reading the log right away.
      const waitLog = async (want, { from = 0, ms = 10_000 } = {}) => {
        const seen = () => (typeof want === "string" ? log.slice(from).includes(want) : want.test(log.slice(from)));
        for (const end = Date.now() + ms; !seen() && Date.now() < end; ) await new Promise((r) => setTimeout(r, 25));
        assert.ok(seen(), `the Worker never logged ${want}\n${log.slice(from).slice(-2000)}`);
        return log.slice(from);
      };
      return { url, instance: token, stop, state: entry.state, log: () => log, exited: () => exited, waitLog, query, exec, r2Size };
      }
      if (res.status === 200 && body !== "") foreign = body;
    } catch (e) {
      last = `${e.name}: ${e.message}`;
    }
    if (foreign !== null) {
      // Another start's Worker owns this port: no amount of waiting makes it ours.
      await stop();
      throw new Error(`${who}: ${url} is answered by another Worker (instance ${JSON.stringify(foreign)}, expected ${token}); wrangler log:\n${log}`);
    }
    await new Promise((r) => setTimeout(r, 200));
  }
  await stop();
  throw new Error(`${who}: wrangler dev on ${url} not ready after ${READY_TIMEOUT_MS} ms; last response: ${last}\n${log}`);
}

/**
 * Waits for the page URL to match after a client-side route change (history.pushState or
 * replaceState, as the editor does when a draft becomes a post). That is no new document, so no
 * `load` follows it, yet Playwright's default `waitUntil: "load"` still waits for the frame's load
 * state; on CI that state was once missing and the wait timed out on the right URL (#259; why it
 * was missing is not known, it never happened locally). The URL is the signal; callers then wait
 * for what the page shows.
 */
export const waitForRoute = (page, url, options = {}) => page.waitForURL(url, { ...options, waitUntil: "commit" });

/**
 * A browser whose pages drop their `route` handlers before closing. A handler still holding a
 * request (a test's held or rerouted fetch, or a background request the page sent meanwhile) would
 * otherwise reject with "Request context disposed" after the test ended, failing an unrelated
 * test at random (#164, #165).
 */
export function quietRoutes(browser) {
  const quiet = async (page) => page.unrouteAll({ behavior: "ignoreErrors" }).catch(() => undefined);
  const wrapPage = (page) => {
    const close = page.close.bind(page);
    page.close = async (...a) => (await quiet(page), close(...a));
    return page;
  };
  const wrapContext = (context) => {
    const close = context.close.bind(context);
    const newPage = context.newPage.bind(context);
    context.newPage = async (...a) => wrapPage(await newPage(...a));
    context.close = async (...a) => {
      for (const p of context.pages()) await quiet(p);
      await context.unrouteAll({ behavior: "ignoreErrors" }).catch(() => undefined);
      return close(...a);
    };
    return context;
  };
  const newContext = browser.newContext.bind(browser);
  const newPage = browser.newPage.bind(browser);
  const close = browser.close.bind(browser);
  browser.newContext = async (...a) => wrapContext(await newContext(...a));
  browser.newPage = async (...a) => wrapPage(await newPage(...a));
  browser.close = async (...a) => {
    for (const c of browser.contexts()) for (const p of c.pages()) await quiet(p);
    return close(...a);
  };
  return browser;
}
