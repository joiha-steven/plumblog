// The plugin Worker's runtime (`<name>-jobs`): runs plugins' server parts for the blog Worker.
// Contract: docs/architecture/plugin-server.md; types: plumblog_model::plugin_server. Pure ES
// module with no Cloudflare import, so Node tests run it on a fake D1; the generated index
// (modules.mjs) wraps it in a WorkerEntrypoint.

/** Mirrors of plumblog_model::plugin_server; runtime.test.mjs reads the Rust file to keep them equal. */
export const SERVER_API = 1;
export const MAX_FETCHES_PER_EVENT = 20;
export const MAX_CALLS_PER_EVENT = 20;
export const EVENT_TIMEOUT_MS = 15_000;

/** Install state, outside every plugin prefix (those start with `p<digits>_`). */
export const INSTALLED_TABLE = "_runtime_installed";

const CODE = /^[a-z0-9._-]{1,64}$/;

/** `plumblog_model::plugin_server::table_prefix`: prefix-free, so `a` never matches `a-b`. */
export function tablePrefix(name) {
  return `p${name.length}_${name.replaceAll("-", "_")}_`;
}

/** An error the runtime throws into plugin code; `code` is what the System log shows. */
export class RuntimeError extends Error {
  constructor(code) {
    super(code);
    this.code = code;
  }
}

/** The global `fetch` once the runtime runs: code that skips `ctx.fetch` fails loudly. */
function refusedFetch() {
  return Promise.reject(new RuntimeError("plugin.global_fetch"));
}

/** At most this many redirects one `ctx.fetch` follows, each checked and counted like a fetch. */
const MAX_REDIRECTS = 5;

// Replaced when this module loads: the generated index imports it before any plugin module, so
// a plugin that keeps `globalThis.fetch` at its top level keeps the refusing one.
const REAL_FETCH = globalThis.fetch.bind(globalThis);
globalThis.fetch = refusedFetch;

/**
 * The runtime over `parts` (from the generated index: `{name, version, hosts, handle}` each).
 * `fetch` is the real one, kept before the global was replaced; tests pass a stand-in.
 */
export function createRuntime(parts, { fetch: realFetch = REAL_FETCH, now = Date.now, timeoutMs = EVENT_TIMEOUT_MS } = {}) {
  const byName = new Map(parts.map((p) => [p.name, p]));
  return {
    info: (db) => info(db, parts),
    dispatch: (db, event, api) => dispatch(db, byName, event, api, { realFetch, now, timeoutMs }),
    dump: (db) => dump(db),
  };
}

async function ensureTable(db) {
  await db
    .prepare(`CREATE TABLE IF NOT EXISTS ${INSTALLED_TABLE} (name TEXT PRIMARY KEY, version TEXT NOT NULL, at INTEGER NOT NULL)`)
    .run();
}

async function installedMap(db) {
  await ensureTable(db);
  const { results } = await db.prepare(`SELECT name, version FROM ${INSTALLED_TABLE}`).all();
  return new Map(results.map((r) => [r.name, r.version]));
}

/**
 * `RuntimeInfo`: what this Worker carries and what its D1 says was installed; `stale` names the
 * parts installed here whose code is gone, so the blog's reconcile can send them `uninstall`.
 */
async function info(db, parts) {
  const installed = await installedMap(db);
  const plugins = parts.map((p) => {
    const row = { name: p.name, version: p.version };
    if (installed.has(p.name)) row.installed = installed.get(p.name);
    return row;
  });
  const carried = new Set(parts.map((p) => p.name));
  const stale = [...installed]
    .filter(([name]) => !carried.has(name))
    .sort(([a], [b]) => (a < b ? -1 : 1))
    .map(([name, version]) => ({ name, installed: version }));
  return stale.length ? { api: SERVER_API, plugins, stale } : { api: SERVER_API, plugins };
}

/** The counted `ctx` one event gets. `onlyLog` is uninstall's: the blog answers only `log`. */
function makeCtx(db, part, api, onlyLog, realFetch) {
  const used = { fetches: 0, calls: 0, over: null };
  const hosts = new Set(part.hosts);
  const ctx = {
    prefix: tablePrefix(part.name),
    db,
    async call(request) {
      if (onlyLog && request?.op !== "log") return { result: "error", code: "plugin.permission_denied" };
      if (used.calls >= MAX_CALLS_PER_EVENT) {
        used.over ??= "calls";
        return { result: "error", code: "plugin.over_budget" };
      }
      used.calls += 1;
      return api.call(request);
    },
    async fetch(input, init) {
      const count = () => {
        if (used.fetches >= MAX_FETCHES_PER_EVENT) {
          used.over ??= "fetches";
          throw new RuntimeError("plugin.over_budget");
        }
        used.fetches += 1;
      };
      const asked = input instanceof Request ? input : null;
      const url = checkedUrl(asked ? asked.url : input, hosts);
      const mode = init?.redirect ?? asked?.redirect ?? "follow";
      count();
      // Never the platform's own following: every hop must pass the checks above.
      const answer = await realFetch(input, { ...init, redirect: "manual" });
      if (mode === "manual") return answer;
      if (mode === "error") {
        if (!isRedirect(answer)) return answer;
        await answer.body?.cancel();
        throw new TypeError("fetch: a redirect, and redirect is \"error\"");
      }
      const method = String(init?.method ?? asked?.method ?? "GET").toUpperCase();
      // A body cannot be sent twice; such a redirect goes back to the plugin unfollowed.
      if (method !== "GET" && method !== "HEAD") return answer;
      return follow(answer, url, method, new Headers(init?.headers ?? asked?.headers), { hosts, count, realFetch });
    },
  };
  return { ctx, used };
}

function isRedirect(answer) {
  return answer.status >= 300 && answer.status <= 399 && answer.headers.has("location");
}

/** Headers standard fetch drops when a redirect leaves the origin they were meant for. */
const CROSS_ORIGIN_DROPPED = ["authorization", "cookie", "proxy-authorization"];

/**
 * Follows `answer`'s redirects like standard fetch, each hop checked like the first and
 * counted. Headers go along within one origin; credentials stay behind when it changes.
 */
async function follow(answer, url, method, headers, { hosts, count, realFetch }) {
  for (let hop = 0; hop < MAX_REDIRECTS && isRedirect(answer); hop++) {
    const to = checkedUrl(new URL(answer.headers.get("location"), url).href, hosts);
    if (to.origin !== url.origin) for (const h of CROSS_ORIGIN_DROPPED) headers.delete(h);
    // An unread body holds its connection, and a Worker gets 6 at once.
    await answer.body?.cancel();
    count();
    url = to;
    answer = await realFetch(url.href, { method, headers: new Headers(headers), redirect: "manual" });
  }
  return answer;
}

/** `input` as a URL `ctx.fetch` may reach: https, no port or credentials, a declared host. */
function checkedUrl(input, hosts) {
  let url;
  try {
    url = new URL(String(input));
  } catch {
    throw new RuntimeError("plugin.fetch_bad_url");
  }
  if (url.protocol !== "https:" || url.port !== "" || url.username || url.password) {
    throw new RuntimeError("plugin.fetch_not_https");
  }
  if (!hosts.has(url.hostname)) throw new RuntimeError("plugin.fetch_undeclared_host");
  return url;
}

function entryOf(part) {
  return typeof part.handle === "function" ? part.handle : part.handle?.handle?.bind(part.handle);
}

/** Runs the plugin's handler under the event's time; resolves to a `DispatchReport`. */
async function run(db, part, event, api, onlyLog, { realFetch, timeoutMs }) {
  const { ctx, used } = makeCtx(db, part, api, onlyLog, realFetch);
  const report = (outcome, code) => {
    const r = { outcome, fetches: used.fetches, calls: used.calls };
    if (code) r.code = code;
    return r;
  };
  const handle = entryOf(part);
  if (!handle) return report("failed", "plugin.no_handle");
  let timer;
  const late = new Promise((resolve) => {
    timer = setTimeout(() => resolve("late"), timeoutMs);
  });
  try {
    const done = await Promise.race([Promise.resolve().then(() => handle(event, ctx)).then(() => "done"), late]);
    if (done === "late") return report("over_budget", "plugin.time");
    if (used.over) return report("over_budget", `plugin.over_budget.${used.over}`);
    return report("ok");
  } catch (e) {
    if (used.over) return report("over_budget", `plugin.over_budget.${used.over}`);
    const code = typeof e?.code === "string" && CODE.test(e.code) ? e.code : "plugin.threw";
    return report("failed", code);
  } finally {
    clearTimeout(timer);
  }
}

/**
 * Drops every table and view of `name`, matched by plain string compare on the prefix (never
 * LIKE). Foreign keys stay on in D1, so a parent goes only after the tables that point at it:
 * each pass drops what it can, until a pass drops nothing. Returns the names left behind.
 */
export async function dropTables(db, name) {
  const prefix = tablePrefix(name);
  const { results } = await db.prepare("SELECT type, name FROM sqlite_master WHERE type IN ('table', 'view')").all();
  // Views first: a view never blocks a drop, but it names tables that are about to go.
  let left = results.filter((r) => r.name.startsWith(prefix)).sort((a, b) => (a.type === "view" ? -1 : 0) - (b.type === "view" ? -1 : 0));
  while (left.length) {
    const failed = [];
    for (const r of left) {
      const kind = r.type === "view" ? "VIEW" : "TABLE";
      try {
        await db.prepare(`DROP ${kind} IF EXISTS "${r.name.replaceAll('"', '""')}"`).run();
      } catch {
        failed.push(r);
      }
    }
    if (failed.length === left.length) break;
    left = failed;
  }
  return left.map((r) => r.name);
}

async function dispatch(db, byName, event, api, opts) {
  const part = byName.get(event?.plugin);
  const kind = event?.kind;
  if (kind === "uninstall") return uninstall(db, part, event, api, opts);
  if (!part) return { outcome: "not_bundled", fetches: 0, calls: 0, code: "plugin.not_bundled" };
  const report = await run(db, part, event, api, false, opts);
  if (kind === "install" && report.outcome === "ok") {
    await ensureTable(db);
    await db
      .prepare(`INSERT INTO ${INSTALLED_TABLE} (name, version, at) VALUES (?1, ?2, ?3) ON CONFLICT(name) DO UPDATE SET version = ?2, at = ?3`)
      .bind(part.name, part.version, opts.now())
      .run();
  }
  return report;
}

/**
 * `uninstall`: the part's own handler (when this Worker still carries it), then, whatever it
 * answered, its tables dropped and its install state forgotten, so switching it on again sends
 * `install` and starts from empty tables.
 */
async function uninstall(db, part, event, api, opts) {
  const report = part
    ? await run(db, part, event, api, true, opts)
    : { outcome: "not_bundled", fetches: 0, calls: 0, code: "plugin.not_bundled" };
  const name = part?.name ?? event.plugin;
  let left = [];
  try {
    left = await dropTables(db, name);
  } catch (e) {
    // The table list itself could not be read: nothing is known to be gone.
    console.error(`plugin.uninstall_drop ${name}: ${e}`);
    left = ["?"];
  }
  // Forgotten whatever happened above, so a later switch-on sends `install` again.
  await ensureTable(db);
  await db.prepare(`DELETE FROM ${INSTALLED_TABLE} WHERE name = ?1`).bind(name).run();
  if (!left.length) return report;
  // Both failures are named: the plugin's own, then the tables left behind.
  const dropped = `plugin.uninstall_drop:${left.join(",")}`;
  const code = report.outcome === "failed" && report.code ? `${report.code} ${dropped}` : dropped;
  return { ...report, outcome: "failed", code };
}

/** Every table of this D1 with its rows, for the weekly backup (the blog Worker has no binding here). */
async function dump(db) {
  const all = await db.prepare("SELECT type, name, sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY type = 'table' DESC, name").all();
  // SQLite's and D1's own tables are not this Worker's data.
  const results = all.results.filter((r) => !r.name.startsWith("sqlite_") && !r.name.startsWith("_cf_"));
  const tables = [];
  for (const r of results.filter((x) => x.type === "table")) {
    const rows = await db.prepare(`SELECT * FROM "${r.name.replaceAll('"', '""')}"`).all();
    tables.push({ name: r.name, rows: rows.results });
  }
  return { schema: results.map(({ type, name, sql }) => ({ type, name, sql })), tables };
}

/**
 * The WorkerEntrypoint class over `parts`. `Base` is `WorkerEntrypoint` from `cloudflare:workers`
 * in the generated index and a stand-in in tests. The blog Worker calls these over its `JOBS`
 * service binding; `api` is the RPC handle bound to the event's plugin.
 */
export function entrypoint(Base, parts, options) {
  let runtime;
  const rt = () => (runtime ??= createRuntime(parts, options));
  return class PluginWorker extends Base {
    // Cloudflare refuses an upload with no event handler (10068, drill 2026-12-13), and RPC
    // methods do not count. It has no route or address, so nothing should ever reach this.
    fetch() {
      return new Response(null, { status: 404 });
    }
    info() {
      return rt().info(this.env.DB);
    }
    dispatch(event, api) {
      return rt().dispatch(this.env.DB, event, api);
    }
    uninstall(event, api) {
      return rt().dispatch(this.env.DB, { ...event, kind: "uninstall" }, api);
    }
    dump() {
      return rt().dump(this.env.DB);
    }
  };
}
