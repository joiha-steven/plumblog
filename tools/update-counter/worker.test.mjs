// The counter's own test: the real worker.mjs with a SQLite stand-in for D1, a fake Cache API
// and a fake GitHub. Run: node --test tools/update-counter/*.test.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { afterEach, beforeEach, mock, test } from "node:test";

import worker, { normalizeVersion } from "./worker.mjs";

const RELEASE = { tag_name: "v0.1.2", published_at: "2026-12-20T10:00:00Z", body: "## New", html_url: "https://x.example/r", assets: [{ name: "a", browser_download_url: "https://evil.example/a" }] };
let db, store, github, pending;

// D1's prepare/bind/run over node:sqlite.
const d1 = () => ({
  prepare: (sql) => ({ bind: (...args) => ({ run: async () => db.prepare(sql).run(...args) }) }),
});
const ctx = () => ({ waitUntil: (p) => pending.push(p) });
const ask = async (path, headers = {}) => {
  const res = await worker.fetch(new Request(`https://updates-plumblog.stevensdesk.com${path}`, { headers }), { DB: d1() }, ctx());
  await Promise.all(pending.splice(0));
  return res;
};
const rows = () => db.prepare("SELECT day, version, via, n FROM hits ORDER BY day, version, via").all().map((r) => ({ ...r }));

afterEach(() => mock.timers.reset());
beforeEach(() => {
  mock.timers.enable({ apis: ["Date"], now: Date.parse("2026-12-20T15:30:00Z") });
  db = new DatabaseSync(":memory:");
  db.exec(readFileSync(new URL("./schema.sql", import.meta.url), "utf8"));
  store = new Map();
  pending = [];
  github = { status: 200, calls: 0 };
  globalThis.caches = {
    default: {
      match: async (k) => (store.has(k) ? new Response(store.get(k)) : undefined),
      put: async (k, res) => void store.set(k, await res.text()),
    },
  };
  globalThis.fetch = async () => {
    github.calls++;
    return new Response(JSON.stringify(RELEASE), { status: github.status });
  };
});

test("answers the trimmed release, counts after answering, and keeps GitHub's answer ten minutes", async () => {
  const res = await ask("/v1/latest?v=0.1.1&via=cron");
  assert.equal(res.status, 200);
  assert.deepEqual(await res.json(), { tag_name: "v0.1.2", published_at: "2026-12-20T10:00:00Z", body: "## New" });
  assert.deepEqual(rows(), [{ day: "2026-12-20", version: "0.1.1", via: "cron", n: 1 }]);
  await ask("/v1/latest?v=0.1.1&via=cron");
  await ask("/v1/latest?v=0.1.1&via=admin");
  assert.equal(github.calls, 1, "one GitHub call for three asks");
  assert.deepEqual(rows().map((r) => `${r.version} ${r.via} ${r.n}`), ["0.1.1 admin 1", "0.1.1 cron 2"]);
});

test("a new day starts a new row", async () => {
  await ask("/v1/latest?v=0.1.1&via=update");
  mock.timers.setTime(Date.parse("2026-12-21T00:00:01Z"));
  await ask("/v1/latest?v=0.1.1&via=update");
  assert.deepEqual(rows().map((r) => `${r.day} ${r.n}`), ["2026-12-20 1", "2026-12-21 1"]);
});

test("a version that is not a real release (X.Y.Z from 0.1.0 up to the latest tag) or dev is counted as other", async () => {
  // The latest is v0.1.2: older ones and the latest are kept; above it, malformed, padded and pre-0.1.0 are other.
  for (const v of ["0.1.2", "0.1.1", "0.1.0", "dev", "0.1.3", "0.2.0", "1.0.0", "999.999.999", "0.0.9", "0.1.02", "1.2", "1.2.3-rc1", "<script>", "99999.0.0", ""]) await ask(`/v1/latest?v=${encodeURIComponent(v)}&via=cron`);
  await ask("/v1/latest?via=cron");
  assert.deepEqual(rows().map((r) => `${r.version} ${r.n}`), ["0.1.0 1", "0.1.1 1", "0.1.2 1", "dev 1", "other 12"]);
  assert.equal(normalizeVersion(null, "v0.1.2"), "other");
  assert.equal(normalizeVersion("0.1.1", "v0.1.2"), "0.1.1");
});

test("GitHub unreachable and nothing cached: every version but dev is other", async () => {
  github.status = 503;
  for (const v of ["0.1.1", "0.1.2", "dev"]) await ask(`/v1/latest?v=${v}&via=cron`);
  assert.deepEqual(rows().map((r) => `${r.version} ${r.n}`), ["dev 1", "other 2"]);
});

test("a bad or missing via is a 400 and nothing is counted", async () => {
  for (const q of ["via=cronx", "via=", "v=0.1.1", "via=CRON", "via=cron,admin"]) {
    const res = await ask(`/v1/latest?v=0.1.1&${q}`);
    assert.equal(res.status, 400, q);
  }
  assert.deepEqual(rows(), []);
  assert.equal(github.calls, 0);
});

test("anything else is a 404 and nothing is counted", async () => {
  for (const path of ["/", "/v1/latest/x", "/v2/latest?via=cron", "/v1/count?via=cron"]) assert.equal((await ask(path)).status, 404, path);
  const post = await worker.fetch(new Request("https://updates-plumblog.stevensdesk.com/v1/latest?via=cron", { method: "POST" }), { DB: d1() }, ctx());
  assert.equal(post.status, 404);
  assert.deepEqual(rows(), []);
});

test("stores no address, user agent or hostname: the table has four columns and the request's identity is nowhere in it", async () => {
  await ask("/v1/latest?v=0.1.1&via=cron", { "cf-connecting-ip": "203.0.113.77", "user-agent": "blog-of-someone/1.0", host: "someone.example.com", "x-forwarded-for": "198.51.100.9" });
  assert.deepEqual(db.prepare("SELECT name FROM pragma_table_info('hits')").all().map((c) => c.name), ["day", "version", "via", "n"]);
  const dump = JSON.stringify(db.prepare("SELECT * FROM hits").all());
  for (const secret of ["203.0.113.77", "198.51.100.9", "blog-of-someone", "someone.example.com"]) assert.ok(!dump.includes(secret), secret);
});

test("GitHub down: 502 and the ask is still counted; no release: 404", async () => {
  github.status = 503;
  assert.equal((await ask("/v1/latest?v=0.1.1&via=cron")).status, 502);
  github.status = 404;
  assert.equal((await ask("/v1/latest?v=0.1.1&via=cron")).status, 404);
  assert.deepEqual(rows().map((r) => r.n), [2]);
});

test("the config keeps logs off and the schema is idempotent", () => {
  const cfg = readFileSync(new URL("./wrangler.jsonc", import.meta.url), "utf8");
  assert.match(cfg, /"observability": \{ "enabled": false, "logs": \{ "enabled": false, "invocation_logs": false \} \}/);
  assert.match(cfg, /"pattern": "updates-plumblog\.stevensdesk\.com", "custom_domain": true/);
  db.exec(readFileSync(new URL("./schema.sql", import.meta.url), "utf8"));
});
