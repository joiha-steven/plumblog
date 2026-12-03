// Test-only Analytics Engine for the Worker tests (docs/ARCHITECTURE.md, Analytics): local
// writeDataPoint is a no-op that cannot be read back, and the SQL API is Cloudflare's. Two parts:
// - `wrapperSource(entry)`: a main module (never shipped) handing the build's entry a recording
//   STATS binding that enforces Analytics Engine's limits, `request.cf` from a test header, a
//   clock the test can shift, and a `fetch` that sends SQL API calls to the fake below with every
//   recorded or injected point. Used by stats.test.mjs and stats-rollup.test.mjs.
// - `startAeFake()`: the SQL API on loopback. It checks the bearer token and account, refuses
//   (400) any function or clause the reader may not use (crates/worker/src/stats/sql.rs), runs the
//   SQL on SQLite over the points and answers `{meta, data, rows}` with 64-bit integer columns
//   (count, sum of integers) as strings, as ClickHouse does.
import { createServer } from "node:http";
import { DatabaseSync } from "node:sqlite";

/** The wrapper module's source, importing the Worker entry at `entry`. */
export const wrapperSource = (entry) => `
import Entry from ${JSON.stringify(entry)};
import { WorkerEntrypoint } from "cloudflare:workers";
const points = [];
// Every point as Analytics Engine keeps it (time, sample interval 1), plus those a test injects:
// what the fake SQL API (stats-fake.mjs) answers from. Never emptied by /__stats/points.
const ae = [];
// The fake SQL API's loopback URL (var PLUMBLOG_TEST_AE_URL) and env names a test removed.
let aeUrl;
let dropped = [];
const bad = [];
let shift = 0;
const now = Date.now;
Date.now = () => now() + shift;
// The wasm reads the time as new Date(), which Date.now does not move. A test that needs its
// Worker clock moved too (the reads, whose "today" is the clock's) asks for it: ?wasm=1.
let wasmShift = 0;
globalThis.Date = new Proxy(Date, {
  construct: (t, a, nt) => (a.length === 0 ? new t(now() + wasmShift) : Reflect.construct(t, a, nt)),
});
// Analytics Engine limits: 20 blobs, 20 doubles, one index of at most 96 bytes, 16 KB of blobs.
const bytes = (s) => new TextEncoder().encode(s).length;
function check(p) {
  const { indexes, blobs, doubles } = p;
  if (!Array.isArray(indexes) || indexes.length !== 1 || typeof indexes[0] !== "string" || bytes(indexes[0]) > 96) return "index";
  if (!Array.isArray(blobs) || blobs.length > 20 || !blobs.every((b) => typeof b === "string")) return "blobs";
  if (blobs.reduce((n, b) => n + bytes(b), 0) > 16384) return "blob bytes";
  if (!Array.isArray(doubles) || doubles.length > 20 || !doubles.every((d) => typeof d === "number" && Number.isFinite(d))) return "doubles";
}
const STATS = {
  writeDataPoint(p) {
    const why = check(p);
    if (why) {
      bad.push({ why, p });
      throw new Error("writeDataPoint: " + why);
    }
    points.push(structuredClone(p));
    ae.push({ t: Date.now(), si: 1, index: p.indexes[0], blobs: [...p.blobs], doubles: [...p.doubles] });
  },
};
// Subrequests of one hit, by kind (every D1, R2, Cache API and fetch call; Analytics Engine
// writes apart). Tests send hits one at a time when they read these.
let calls;
const reset = () => (calls = { d1: 0, r2: 0, cache: 0, fetch: 0, ae: 0 });
reset();
// Two hits racing on a corrupt salt: the "hold" hit stops at its ETag-conditioned put until the
// "release" hit (sent once the holder is waiting) has finished, then puts with its stale ETag.
// Flags polled, not shared promises: workerd does not let one request wake another.
let race;
const until = async (f) => {
  for (let i = 0; !f(); i++) {
    if (i > 500) throw new Error("test: race hook timed out");
    await new Promise((ok) => setTimeout(ok, 10));
  }
};
// Counts every method call on a binding; \`fail\` ("1", or a comma list of method names) makes
// those throw instead; \`hold\`: see race.
const counted = (obj, kind, fail, hold) => new Proxy(obj, {
  get(t, k) {
    const v = t[k];
    if (typeof v !== "function") return v;
    return (...a) => {
      if (hold && k === "put" && a[2]?.onlyIf?.etagMatches) {
        return (async () => {
          const mine = calls;
          race.waiting = true;
          await until(() => race.open);
          calls = mine;
          calls[kind]++;
          return v.apply(t, a);
        })();
      }
      calls[kind]++;
      if (fail === "1" || fail?.split(",").includes(k)) throw new Error("test: " + kind + " unavailable");
      return v.apply(t, a);
    };
  },
});
// Moves the clock by this much right after the next salt lookup in the Cache API (a hit whose
// day ends between its start and its salt create).
let shiftAfterCache = 0;
const C = Object.getPrototypeOf(caches.default);
for (const m of ["match", "put", "delete"]) {
  const f = C[m];
  C[m] = function (...a) {
    calls.cache++;
    const r = f.apply(this, a);
    if (m === "match" && shiftAfterCache && String(a[0].url ?? a[0]).includes("/__pb_salt/")) (shift += shiftAfterCache), (shiftAfterCache = 0);
    return r;
  };
}
const realFetch = globalThis.fetch;
const AE_SQL = /^https:\\/\\/api\\.cloudflare\\.com\\/client\\/v4\\/accounts\\/([^/]+)\\/analytics_engine\\/sql$/;
globalThis.fetch = (...a) => {
  calls.fetch++;
  const m = AE_SQL.exec(a[0] instanceof Request ? a[0].url : String(a[0]));
  if (!m || !aeUrl) return realFetch(...a);
  const req = new Request(...a);
  return req.text().then((sql) => realFetch(aeUrl, {
    method: "POST",
    headers: { authorization: req.headers.get("authorization") ?? "", "content-type": "application/json" },
    body: JSON.stringify({ account: m[1], sql, now: Date.now(), points: ae }),
  }));
};
const hex = (b) => [...new Uint8Array(b)].map((x) => x.toString(16).padStart(2, "0")).join("");
// The entry counts a feed in ctx.waitUntil, after its answer: the points and a counted
// request's call totals wait for that work, so they see it.
const pending = new Set();
const tracked = (ctx) => new Proxy(ctx, {
  get(t, k) {
    if (k !== "waitUntil") return typeof t[k] === "function" ? t[k].bind(t) : t[k];
    return (p) => {
      const q = Promise.resolve(p).catch(() => {}).finally(() => pending.delete(q));
      pending.add(q);
      t.waitUntil(p);
    };
  },
});
const settled = async () => {
  while (pending.size) await Promise.all([...pending]);
};
export default class extends WorkerEntrypoint {
  async fetch(req) {
    const u = new URL(req.url);
    aeUrl = this.env.PLUMBLOG_TEST_AE_URL;
    // Points injected as given ([{ t, si, index, blobs, doubles }]); DELETE forgets every point.
    if (u.pathname === "/__stats/ae") return req.method === "DELETE" ? ((ae.length = 0), new Response("ok")) : (ae.push(...(await req.json())), new Response("ok"));
    if (u.pathname === "/__stats/env") return (dropped = (u.searchParams.get("drop") ?? "").split(",").filter(Boolean)), new Response("ok");
    if (u.pathname === "/__stats/points") return await settled(), Response.json({ points: points.splice(0), bad: bad.splice(0) });
    if (u.pathname === "/__stats/clock") return (shift = Number(u.searchParams.get("shift"))), (wasmShift = u.searchParams.has("wasm") ? shift : 0), new Response("ok");
    // An R2 object's bytes as hex (GET), or one written unconditionally from hex (PUT).
    if (u.pathname === "/__stats/r2") {
      const key = u.searchParams.get("key");
      if (req.method === "PUT") return await this.env.MEDIA.put(key, Uint8Array.from((await req.text()).match(/../g), (x) => parseInt(x, 16))), new Response("ok");
      if (req.method === "DELETE") return await this.env.MEDIA.delete(key), new Response("ok");
      const o = await this.env.MEDIA.get(key);
      return o ? new Response(hex(await o.arrayBuffer())) : new Response("", { status: 404 });
    }
    const h = req.headers;
    const stats = { writeDataPoint: (p) => (calls.ae++, STATS.writeDataPoint(p)) };
    const env = { ...this.env, STATS: h.has("x-test-unbound") ? undefined : stats };
    for (const k of dropped) delete env[k];
    const cf = JSON.parse(h.get("x-test-cf") ?? "{}");
    // Hits only: the wasm side (feeds, pages) gets the real bindings.
    // A feed GET opts in to counting with x-test-count (its render's own calls are counted too).
    if (u.pathname !== "/_pb/hit" && !h.has("x-test-count")) return new Entry(tracked(this.ctx), env).fetch(new Request(req, { cf }));
    env.DB = counted(this.env.DB, "d1", h.has("x-test-d1-fail") ? "1" : null);
    const role = h.get("x-test-race");
    env.MEDIA = counted(this.env.MEDIA, "r2", h.get("x-test-r2-fail"), role === "hold");
    if (role === "hold") race = { waiting: false, open: false };
    if (role === "release") await until(() => race?.waiting);
    shiftAfterCache = Number(h.get("x-test-shift-after-cache") ?? 0);
    reset();
    const res = await new Entry(tracked(this.ctx), env).fetch(new Request(req, { cf }));
    const atAnswer = JSON.stringify(calls);
    await settled();
    const out = new Response(res.body, res);
    out.headers.set("x-test-calls-at-answer", atAnswer);
    out.headers.set("x-test-calls", JSON.stringify(calls));
    if (role === "release") race.open = true;
    return out;
  }
  scheduled(e) {
    aeUrl = this.env.PLUMBLOG_TEST_AE_URL;
    const env = { ...this.env };
    for (const k of dropped) delete env[k];
    return new Entry(this.ctx, env).scheduled(e);
  }
}
`;

// What the reader may send (crates/worker/src/stats/sql.rs): the functions and clauses the SQL
// API documents. Anything else is refused, so a query that real Analytics Engine might reject
// fails here first.
const FUNCTIONS = new Set(["count", "sum", "min", "max", "countIf", "sumIf", "if", "quantileExactWeighted", "argMax", "toStartOfInterval", "toDateTime", "now"]);
const WORDS = new Set(["SELECT", "AS", "FROM", "WHERE", "AND", "OR", "NOT", "DISTINCT", "GROUP", "BY", "HAVING", "ORDER", "DESC", "ASC", "LIMIT", "INTERVAL", "SECOND", "MINUTE", "HOUR", "DAY", "FORMAT", "JSON"]);
const UNIT = { SECOND: 1, MINUTE: 60, HOUR: 3600, DAY: 86400 };

class Refused extends Error {}

/** The parenthesised list at `s[open]`: its top-level arguments and the index after `)`. */
function argsAt(s, open) {
  const args = [];
  let depth = 0;
  let from = open + 1;
  for (let i = open; i < s.length; i++) {
    const c = s[i];
    if (c === "'") {
      for (i++; i < s.length && !(s[i] === "'" && s[i + 1] !== "'"); i += s[i] === "'" || s[i] === "\\" ? 2 : 1);
      continue;
    }
    if (c === "(") depth++;
    else if (c === ")" && --depth === 0) {
      args.push(s.slice(from, i).trim());
      return [args.filter((a, k) => a !== "" || k > 0), i + 1];
    } else if (c === "," && depth === 1) {
      args.push(s.slice(from, i).trim());
      from = i + 1;
    }
  }
  throw new Refused("unbalanced parentheses");
}

const epoch = (lit) => {
  const ms = Date.parse(`${lit.replace(" ", "T")}Z`);
  if (!/^'\d{4}-\d\d-\d\d \d\d:\d\d:\d\d'$/.test(`'${lit}'`) || Number.isNaN(ms)) throw new Refused(`toDateTime('${lit}')`);
  return ms / 1000;
};

/** AE SQL (ClickHouse dialect) to SQLite, over the `points` table. */
function translate(src, now) {
  let out = "";
  for (let i = 0; i < src.length; ) {
    const c = src[i];
    if (c === "'") {
      let j = i + 1;
      while (j < src.length && !(src[j] === "'" && src[j + 1] !== "'")) j += src[j] === "'" || src[j] === "\\" ? 2 : 1;
      out += src.slice(i, j + 1).replaceAll("\\\\", "\\");
      i = j + 1;
      continue;
    }
    const word = /^[A-Za-z_][A-Za-z0-9_]*/.exec(src.slice(i))?.[0];
    if (!word) {
      out += c;
      i++;
      continue;
    }
    let end = i + word.length;
    if (src[end] !== "(") {
      if (/^[A-Z]{2,}$/.test(word) && !WORDS.has(word)) throw new Refused(`clause ${word}`);
      if (word === "INTERVAL") {
        const m = /^INTERVAL '(\d+)' (SECOND|MINUTE|HOUR|DAY)\b/.exec(src.slice(i));
        if (!m) throw new Refused("INTERVAL form");
        out += String(Number(m[1]) * UNIT[m[2]]);
        i += m[0].length;
        continue;
      }
      out += word;
      i = end;
      continue;
    }
    if (!FUNCTIONS.has(word)) throw new Refused(`function ${word}`);
    let [args, after] = argsAt(src, end);
    const t = (k) => translate(args[k], now);
    let sql;
    switch (word) {
      case "count":
        sql = args.length === 0 ? "COUNT(*)" : `COUNT(${t(0)})`;
        break;
      case "sum":
      case "min":
      case "max":
        sql = `COALESCE(${word.toUpperCase()}(${t(0)}), 0)`;
        break;
      case "countIf":
        sql = `COALESCE(SUM(CASE WHEN ${t(0)} THEN 1 ELSE 0 END), 0)`;
        break;
      case "sumIf":
        sql = `COALESCE(SUM(CASE WHEN ${t(1)} THEN ${t(0)} ELSE 0 END), 0)`;
        break;
      case "if":
        sql = `(CASE WHEN ${t(0)} THEN ${t(1)} ELSE ${t(2)} END)`;
        break;
      case "argMax":
        sql = `argmax(${t(0)}, ${t(1)})`;
        break;
      case "quantileExactWeighted": {
        const level = Number(args[0]);
        if (src[after] !== "(" || !(level >= 0 && level <= 1)) throw new Refused("quantileExactWeighted(level)(value, weight)");
        [args, after] = argsAt(src, after);
        sql = `qew(${level}, ${t(0)}, ${t(1)})`;
        break;
      }
      case "toStartOfInterval": {
        const n = Number(t(1));
        if (!(n > 0)) throw new Refused("toStartOfInterval(ts, INTERVAL ...)");
        sql = `strftime('%Y-%m-%d %H:%M:%S', (CAST(${t(0)} AS INTEGER) / ${n}) * ${n}, 'unixepoch')`;
        break;
      }
      case "toDateTime":
        if (!/^'[^']*'$/.test(args[0])) throw new Refused("toDateTime takes a literal");
        sql = String(epoch(args[0].slice(1, -1)));
        break;
      case "now":
        sql = String(now / 1000);
        break;
    }
    out += sql;
    i = after;
  }
  return out;
}

/** The top-level SELECT items: [alias, expression]. */
function selectItems(sql) {
  const m = /^SELECT (.*?) FROM /s.exec(sql);
  if (!m) throw new Refused("not a SELECT ... FROM");
  const [items] = argsAt(`(${m[1]})`, 0);
  return items.map((e) => {
    const a = / AS ([A-Za-z_][A-Za-z0-9_]*)$/.exec(e);
    return [a ? a[1] : e, a ? e.slice(0, a.index) : e];
  });
}

/** Whether ClickHouse types the expression UInt64 (JSON: a string): counts and integer sums. */
const uint64 = (e) => /^(count|countIf)\(/.test(e) || (/^(sum|sumIf)\(/.test(e) && !/double/.test(argsAt(e, e.indexOf("("))[0][0]));

function answer(body, dataset) {
  let sql = body.sql;
  if (typeof sql !== "string" || !sql.endsWith(" FORMAT JSON")) throw new Refused("no FORMAT JSON");
  sql = sql.slice(0, -" FORMAT JSON".length);
  if (/[;`"]/.test(sql) || /\b(UNION|JOIN|WITH)\b/i.test(sql)) throw new Refused("UNION, JOIN, WITH or a second statement");
  const from = / FROM ([a-z0-9_]+) /.exec(sql)?.[1];
  if (from !== dataset) throw new Refused(`dataset ${from}, expected ${dataset}`);
  const items = selectItems(sql);
  const db = new DatabaseSync(":memory:");
  const cols = Array.from({ length: 20 }, (_, i) => `blob${i + 1} TEXT, double${i + 1} REAL`).join(", ");
  db.exec(`CREATE TABLE points (timestamp REAL, _sample_interval INTEGER, index1 TEXT, ${cols})`);
  const ins = db.prepare(`INSERT INTO points VALUES (${Array(43).fill("?").join(", ")})`);
  for (const p of body.points) {
    const v = [p.t / 1000, p.si, p.index];
    for (let i = 0; i < 20; i++) v.push(p.blobs[i] ?? "", p.doubles[i] ?? 0);
    ins.run(...v);
  }
  // ClickHouse's quantileExactWeighted: values by weight, the first whose running weight reaches
  // ceil(total * level); 0 weights count for nothing.
  db.aggregate("qew", {
    start: () => new Map(),
    step: (m, level, v, w) => (m.set(v, (m.get(v) ?? 0) + w), (m.level = level), m),
    result: (m) => {
      const all = [...m].filter(([, w]) => w > 0).sort((a, b) => a[0] - b[0]);
      const need = Math.ceil(all.reduce((s, [, w]) => s + w, 0) * m.level);
      let acc = 0;
      for (const [v, w] of all) if ((acc += w) >= need) return v;
      return 0;
    },
  });
  db.aggregate("argmax", {
    start: () => null,
    step: (best, a, v) => (best === null || v > best[1] ? [a, v] : best),
    result: (best) => best?.[0] ?? 0,
  });
  const rows = db.prepare(translate(`${sql} `, body.now ?? Date.now()).replace(` FROM ${dataset} `, " FROM points ")).all();
  db.close();
  const ints = new Set(items.filter(([, e]) => uint64(e)).map(([a]) => a));
  const data = rows.map((r) => Object.fromEntries(Object.entries(r).map(([k, v]) => [k, ints.has(k) && typeof v === "number" ? String(Math.round(v)) : v])));
  return { meta: items.map(([name, e]) => ({ name, type: ints.has(name) ? "UInt64" : /^blob|^toStart/.test(e) ? "String" : "Float64" })), data, rows: data.length };
}

/**
 * The SQL API on loopback. `requests` lists every call ({ sql, status }); set `token` or
 * `status` to make it refuse (status: every answer that code, e.g. 500).
 */
export function startAeFake({ account, token, dataset }) {
  const fake = { account, token, dataset, status: 0, requests: [] };
  const server = createServer((req, res) => {
    let raw = "";
    req.on("data", (d) => (raw += d));
    req.on("end", () => {
      const send = (status, out, type = "application/json") => {
        fake.requests.push({ sql: body?.sql, status });
        res.writeHead(status, { "content-type": type }).end(out);
      };
      let body;
      try {
        body = JSON.parse(raw);
      } catch {
        return send(400, "fake: body is not the wrapper's JSON", "text/plain");
      }
      if (req.headers.authorization !== `Bearer ${fake.token}`) return send(401, JSON.stringify({ success: false, errors: [{ code: 10000, message: "Authentication error" }] }));
      if (body.account !== fake.account) return send(403, JSON.stringify({ success: false, errors: [{ message: "account" }] }));
      if (fake.status) return send(fake.status, "fake: failing on purpose", "text/plain");
      try {
        send(200, JSON.stringify(answer(body, fake.dataset)));
      } catch (e) {
        send(400, `fake: ${e instanceof Refused ? "refused: " : ""}${e.message}`, "text/plain");
      }
    });
  });
  return new Promise((ok) =>
    server.listen(0, "127.0.0.1", () => {
      fake.url = `http://127.0.0.1:${server.address().port}/sql`;
      fake.close = () => new Promise((done) => (server.closeAllConnections(), server.close(done)));
      ok(fake);
    }),
  );
}

export { translate as translateForTests, Refused };
