// The daily check for installed themes' updates (docs/decisions/2026-12-08-package-updates.md),
// through the real Worker: an installed theme names an `update_url`; the daily cron run asks it
// for its index (a local stand-in here: the test build moves each checked address onto
// PLUMBLOG_TEST_PACKAGE_BASE, after the production address rules ran on it) and caches what a
// site may update to in R2 `_plumblog/package-updates/cache.json`.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { createServer } from "node:http";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";
import { themeDoc } from "./package-theme.mjs";
import { r2Body, r2Row } from "./r2.mjs";
import { DAILY, assertWithinBudget, cron, jobRuns, subrequests } from "./subreq.mjs";

const DAY = 86_400_000;
const T = Date.now();
const INDEX = "https://themes.example.com/paper/index.json";
const sha = (b) => createHash("sha256").update(b).digest("hex");
const owner = `plb_${randomBytes(32).toString("base64url")}`;
const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 'boss', '${sha(owner)}', 'owner', ${T}, NULL, NULL);`,
];

/** A publisher's server: `routes[path](req, res)`; every request is kept in `hits`. */
async function publisher() {
  const hits = [];
  const routes = {};
  const server = createServer((req, res) => {
    hits.push({ path: req.url, method: req.method, headers: req.headers });
    const handler = routes[req.url.split("?")[0]];
    if (handler) handler(req, res);
    else res.writeHead(404).end("no");
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  return {
    hits,
    routes,
    url: `http://127.0.0.1:${server.address().port}`,
    close: () => new Promise((done) => (server.closeAllConnections(), server.close(done))),
  };
}

const offer = (version, extra = {}) => ({
  version,
  url: `https://themes.example.com/paper/${version}.zip`,
  sha256: "b".repeat(64),
  size: 4096,
  api: { min: 1, max: 9 },
  changelog: `Notes for ${version}.`,
  ...extra,
});
const json = (doc) => (_req, res) => res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify(doc));
const index = (...versions) => ({ id: "test/paper", versions });

/** A Worker with `test/paper` 1.0.0 installed, naming the index, and a publisher it can reach. */
async function site({ anonymity = false } = {}) {
  const pub = await publisher();
  const sql = [...seedSql, ...(anonymity ? [`INSERT INTO settings (key, value_json, updated_at) VALUES ('anonymity', 'true', ${T});`] : [])];
  const w = await startWorker({ seedSql: sql.join("\n"), vars: { PLUMBLOG_TEST_PACKAGE_BASE: pub.url } });
  const res = await fetch(`${w.url}/api/v1/packages/themes`, {
    method: "POST",
    headers: { authorization: `Bearer ${owner}`, "content-type": "application/octet-stream" },
    body: Buffer.from(JSON.stringify(themeDoc("1.0.0", { updateUrl: INDEX }))),
  });
  assert.equal(res.status, 201, await res.text());
  let runs = 0;
  const check = async (day) => {
    await cron(w, DAILY + day * DAY);
    await subrequests(w, ++runs);
  };
  const cached = () => {
    const row = r2Row(w, "_plumblog/package-updates/cache.json");
    return row ? JSON.parse(r2Body(w, row)) : null;
  };
  const entry = () => cached()?.packages["test/paper"];
  const stop = async () => {
    await w.stop();
    await pub.close();
  };
  return { w, pub, check, cached, entry, stop };
}

let s;
before(async () => {
  s = await site();
});
after(async () => {
  await s?.stop();
});

test("a newer offer is cached as the update; older, equal and out-of-range ones are logged and left out", async () => {
  s.pub.routes["/paper/index.json"] = json(index(offer("0.9.0"), offer("1.0.0"), offer("1.1.0"), offer("1.2.0", { api: { min: 3, max: 4 } }), { version: 5 }));
  await s.check(0);
  assert.deepEqual(s.entry(), {
    from: "1.0.0",
    checked_at: s.cached().checked_at,
    update: { version: "1.1.0", url: "https://themes.example.com/paper/1.1.0.zip", sha256: "b".repeat(64), size: 4096, changelog: "Notes for 1.1.0." },
    error: null,
  });
  const log = await s.w.waitLog("package_updates checked=1 updates=1");
  for (const line of ["version=0.9.0 why=not_newer", "version=1.0.0 why=not_newer", "version=1.2.0 why=api", "offer=#4 why=shape"]) assert.ok(log.includes(`package_updates skip id=test/paper ${line}`), line);
  assert.ok(log.includes("package_updates checked=1 updates=1"));
  {
    const w = s.w;
    assertWithinBudget(jobRuns(w, "package_updates.daily"), "package_updates.daily");
  }
});

test("the request is a plain GET: no cookie, referer, origin or token, nothing of the site", async () => {
  assert.equal(s.pub.hits.length, 1);
  const [hit] = s.pub.hits;
  assert.equal(hit.method, "GET");
  assert.equal(hit.path, "/paper/index.json");
  for (const name of ["cookie", "referer", "origin", "authorization"]) assert.equal(hit.headers[name], undefined, name);
  assert.equal(hit.headers["user-agent"], "plumblog-package-check");
  const sent = JSON.stringify(hit.headers);
  assert.ok(!sent.includes(new URL(s.w.url).host) && !sent.includes(owner), sent);
});

test("a second daily run the same day fetches nothing and keeps the cache", async () => {
  const before = s.cached();
  const day = JSON.parse(r2Body(s.w, r2Row(s.w, "_plumblog/package-updates/day.json")));
  assert.equal(day.day, "2026-11-28");
  await s.check(0);
  assert.equal(s.pub.hits.length, 1, "no second request");
  assert.deepEqual(s.cached(), before);
  await s.w.waitLog("package_updates skipped day");
  {
    const w = s.w;
    assertWithinBudget(jobRuns(w, "package_updates.daily"), "package_updates.daily");
  }
});

test("the next day an index with nothing newer replaces the update with none", async () => {
  s.pub.routes["/paper/index.json"] = json(index(offer("1.0.0"), offer("0.5.0")));
  await s.check(1);
  assert.equal(s.pub.hits.length, 2);
  assert.equal(s.entry().update, null);
  assert.equal(s.entry().error, null);
});

test("an index over 64 KiB is refused, by its length before any byte is read, or by the count when none is sent", async () => {
  // Headers promising 70 KB, then silence: reading the body would wait out the timeout.
  s.pub.routes["/paper/index.json"] = (_req, res) => res.writeHead(200, { "content-length": "70000" }).flushHeaders();
  const started = Date.now();
  await s.check(2);
  assert.equal(s.entry().error, "too_big");
  assert.ok(Date.now() - started < 8000, "refused without reading the body");
  s.pub.routes["/paper/index.json"] = (_req, res) => {
    res.writeHead(200, { "content-type": "application/json" });
    res.write(`{"id":"test/paper","pad":"${"x".repeat(40_000)}`);
    res.end(`${"x".repeat(40_000)}","versions":[]}`);
  };
  await s.check(3);
  assert.equal(s.entry().error, "too_big");
  assert.equal(s.entry().update, null);
});

test("a redirect to a refused host is not followed; one to a good host is", async () => {
  s.pub.routes["/paper/index.json"] = (_req, res) => res.writeHead(302, { location: "https://127.0.0.1/secret.json" }).end();
  s.pub.routes["/secret.json"] = json(index(offer("9.0.0")));
  const seen = s.pub.hits.length;
  await s.check(4);
  assert.equal(s.entry().error, "url_not_public");
  assert.equal(s.pub.hits.length, seen + 1, "only the first address was fetched");
  await s.w.waitLog("package_updates failed id=test/paper why=url_not_public");

  s.pub.routes["/paper/index.json"] = (_req, res) => res.writeHead(301, { location: "https://cdn.example.org/moved/index.json" }).end();
  s.pub.routes["/moved/index.json"] = json(index(offer("1.4.0")));
  await s.check(5);
  assert.equal(s.entry().error, null);
  assert.equal(s.entry().update.version, "1.4.0");
});

// The webhook policy's cases (crates/model/src/ssrf.rs): the update check shares it, so every
// address it refuses for a webhook is refused as a redirect target, and never fetched.
test("a redirect to any address the shared host policy refuses is never fetched", async () => {
  const refused = [
    ["https://metadata.google.internal/x", "url_not_public"],
    ["https://intranet/x", "url_not_public"],
    ["https://[2002:7f00:1::]/", "url_not_public"],
    ["https://[fec0::1]/", "url_not_public"],
    ["https://[ff02::1]/", "url_not_public"],
    ["https://224.0.0.1/", "url_not_public"],
    ["https://255.255.255.255/", "url_not_public"],
    ["https://198.18.0.1/", "url_not_public"],
    ["https://192.0.0.1/", "url_not_public"],
    ["https://a.example:8080/", "url_port"],
  ];
  let day = 20;
  for (const [to, code] of refused) {
    s.pub.routes["/paper/index.json"] = (_req, res) => res.writeHead(302, { location: to }).end();
    const seen = s.pub.hits.length;
    await s.check(day++);
    assert.equal(s.entry().error, code, to);
    assert.equal(s.pub.hits.length, seen + 1, `${to} was not fetched`);
  }
});

test("a body that drips one byte a second is cut by the timer, a timeout, in about 10 s", async () => {
  s.pub.routes["/paper/index.json"] = (req, res) => {
    res.writeHead(200, { "content-type": "application/json" });
    const tick = setInterval(() => res.write(" "), 1000);
    req.on("close", () => clearInterval(tick));
    setTimeout(() => (clearInterval(tick), res.end()), 20_000).unref();
  };
  const started = Date.now();
  await s.check(40);
  const took = Date.now() - started;
  assert.equal(s.entry().error, "timeout");
  assert.ok(took < 15_000, `took ${took} ms`);
});

test("a loop of redirects, a missing index and text that is not an index each end as a named error", async () => {
  s.pub.routes["/paper/index.json"] = (_req, res) => res.writeHead(302, { location: "https://themes.example.com/paper/index.json" }).end();
  await s.check(6);
  assert.equal(s.entry().error, "redirects");
  delete s.pub.routes["/paper/index.json"];
  await s.check(7);
  assert.equal(s.entry().error, "status_404");
  s.pub.routes["/paper/index.json"] = (_req, res) => res.writeHead(200).end("<html>");
  await s.check(8);
  assert.equal(s.entry().error, "index_json");
  s.pub.routes["/paper/index.json"] = json({ id: "someone/else", versions: [] });
  await s.check(9);
  assert.equal(s.entry().error, "index_id");
  {
    const w = s.w;
    assertWithinBudget(jobRuns(w, "package_updates.daily"), "package_updates.daily");
  }
});

test("with anonymity on, nothing is fetched and the day is not marked", async () => {
  const anon = await site({ anonymity: true });
  try {
    anon.pub.routes["/paper/index.json"] = json(index(offer("2.0.0")));
    await anon.check(0);
    assert.equal(anon.pub.hits.length, 0);
    assert.equal(anon.cached(), null);
    assert.equal(r2Row(anon.w, "_plumblog/package-updates/day.json"), undefined);
    await anon.w.waitLog("package_updates skipped anonymity");
    {
      const w = anon.w;
      assertWithinBudget(jobRuns(w, "package_updates.daily"), "package_updates.daily");
    }
  } finally {
    await anon.stop();
  }
});

test("anonymity switched on after an update was found: the list stops showing it", async () => {
  const late = await site();
  try {
    late.pub.routes["/paper/index.json"] = json(index(offer("1.1.0")));
    await late.check(0);
    const list = async () => (await (await fetch(`${late.w.url}/api/v1/packages`, { headers: { authorization: `Bearer ${owner}` } })).json()).packages;
    assert.equal((await list())[0].update?.version, "1.1.0");
    await late.w.exec(`INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('anonymity', 'true', ${T});`);
    assert.equal((await list())[0].update, undefined, "no stored update while anonymity is on");
    await late.w.exec("DELETE FROM settings WHERE key = 'anonymity';");
    assert.equal((await list())[0].update?.version, "1.1.0", "back when it is off again");
  } finally {
    await late.stop();
  }
});
