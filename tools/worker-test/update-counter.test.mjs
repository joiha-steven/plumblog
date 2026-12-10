// The release counter (decision 2026-12-08-update-site-count) as the site sees it: the update
// check asks tools/update-counter first, sends only the running version and `via`, and falls
// back to GitHub on any failure (down, slow past 5 s, non-200, junk, wrong shape), after which
// every existing check still runs and an update still starts. The daily cron checks at most once
// a UTC day, across runs and restarts. The fake is fake-update.mjs; the counter's own code is
// tested in tools/update-counter/.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { bump, makeKey, makeRelease, startFake } from "./fake-update.mjs";
import { startWorker } from "./harness.mjs";
import { DAILY, NORMAL, cron } from "./subreq.mjs";

const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const SESSION = randomBytes(32).toString("base64url");
const CF_TOKEN = `cfut_${randomBytes(24).toString("hex")}`;
const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(SESSION)}', 1, ${T}, ${T + 86_400_000});`,
  `INSERT INTO settings (key, value_json, updated_at) VALUES ('admin_updates', 'true', ${T});`,
].join("\n");

const key = makeKey();
let fake, w, vars, running, next;

before(async () => {
  fake = await startFake();
  vars = { PLUMBLOG_TEST_UPDATE_BASE: fake.url, PLUMBLOG_TEST_RELEASE_KEY: key.pub };
  w = await startWorker({ seedSql, vars });
  running = (await call("GET", "/update")).json.running.version;
  next = bump(running, 1);
  fake.state.cf.token = CF_TOKEN;
});
after(async () => {
  await w?.stop();
  await fake?.close();
});

async function call(method, path, body) {
  const headers = { cookie: `__Host-plumblog_session=${SESSION}`, origin: w.url };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(`${w.url}/api/v1${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}

/** A fresh scene: the counter in `mode`, GitHub offering `next`, no counted requests yet. */
function scene(mode) {
  fake.state.counter.mode = mode;
  fake.state.counter.tag = null;
  fake.state.counter.calls.length = 0;
  fake.state.release = makeRelease(key, next);
}
const counted = () => fake.state.counter.calls;
const githubReads = () => fake.calls.filter((c) => c.path.endsWith("/releases/latest")).length;

test("an answering counter is counted; the request carries only the version and via", async () => {
  scene("ok");
  const before = githubReads();
  const r = await call("GET", "/update?refresh=true");
  assert.equal(r.status, 200, r.text);
  assert.equal(r.json.available, true);
  assert.equal(r.json.latest.version, next);
  assert.equal(githubReads(), before + 1, "an owner's visit asks GitHub too, for the newer of the two");
  assert.equal(counted().length, 1);
  const q = new URL(counted()[0].url, "http://x");
  assert.deepEqual([...q.searchParams.keys()].sort(), ["v", "via"]);
  assert.equal(q.searchParams.get("v"), running);
  assert.equal(q.searchParams.get("via"), "admin");
  // Nothing that names the site or its owner: no cookie, token, origin, site host or Worker URL anywhere in the request.
  const seen = JSON.stringify(counted()[0]);
  for (const secret of [SESSION, w.url, new URL(w.url).host, "authorization", "cookie"]) assert.ok(!seen.includes(secret), `${secret} in ${seen}`);
  assert.equal(counted()[0].method, "GET");
});

test("the files still come from GitHub and every check still runs on the counter's answer", async () => {
  scene("ok");
  // A counter that lies about the release: the signed list GitHub serves for that tag decides.
  fake.state.release = makeRelease(key, next, { tamper: true });
  const r = await call("GET", "/update?refresh=true");
  assert.equal(r.json.available, false);
  assert.equal(r.json.error, "signature_invalid");
  assert.ok(fake.calls.some((c) => c.path.includes(`/releases/download/v${next}/SHA256SUMS`)), "SUMS fetched from GitHub's release URL");
});

for (const [mode, why] of [["down", "answers 503"], ["off", "answers 404"], ["junk", "answers a body that is not JSON"], ["shape", "answers JSON of the wrong shape"]]) {
  test(`counter ${why}: the check falls back to GitHub and an update still starts`, async () => {
    scene(mode);
    const before = githubReads();
    const r = await call("GET", "/update?refresh=true");
    assert.equal(r.status, 200, r.text);
    assert.deepEqual([r.json.available, r.json.latest.version, r.json.blocked], [true, next, null]);
    assert.equal(counted().length, 1, "asked once");
    assert.equal(githubReads(), before + 1, "then GitHub");
    await startsAndCancels();
  });
}

test("counter slower than 5 s: the check falls back to GitHub, and an update still starts", async () => {
  scene("slow");
  const t = Date.now();
  const before = githubReads();
  const r = await call("GET", "/update?refresh=true");
  const took = Date.now() - t;
  assert.deepEqual([r.status, r.json.available, r.json.latest.version], [200, true, next], r.text);
  assert.ok(took >= 4_900 && took < fake.state.counter.slowMs, `gave up at the 5 s timeout, not before and not after the answer (${took} ms)`);
  assert.equal(githubReads(), before + 1);
  await startsAndCancels();
});

test("counter slow in the body only (200 and headers at once): the 5 s timeout still cuts the read and GitHub answers", async () => {
  scene("slowbody");
  const t = Date.now();
  const before = githubReads();
  const r = await call("GET", "/update?refresh=true");
  const took = Date.now() - t;
  assert.deepEqual([r.status, r.json.available, r.json.latest.version], [200, true, next], r.text);
  assert.ok(took >= 4_900 && took < fake.state.counter.slowMs, `gave up at the 5 s timeout, not at the end of the body (${took} ms)`);
  assert.equal(githubReads(), before + 1);
});

test("a counter stuck on an old release cannot hide a newer one from an owner's visit", async () => {
  scene("ok");
  fake.state.counter.tag = `v${running}`;
  const before = githubReads();
  const r = await call("GET", "/update?refresh=true");
  assert.deepEqual([r.status, r.json.available, r.json.latest.version], [200, true, next], r.text);
  assert.equal(counted().length, 1, "the counter was still asked (and counted)");
  assert.equal(githubReads(), before + 1, "GitHub was asked too");
});

test("an owner's visit with GitHub down uses the counter's answer", async () => {
  scene("ok");
  fake.state.release = "down";
  fake.state.counter.tag = `v${next}`;
  const r = await call("GET", "/update?refresh=true");
  assert.deepEqual([r.status, r.json.latest.version], [200, next], r.text);
  fake.state.release = makeRelease(key, next);
});

/** An update run starts (the counter, whatever it does, is not in the way) and is cancelled again. */
async function startsAndCancels() {
  const s = await call("POST", "/update/run", { action: "start", version: next, token: CF_TOKEN });
  assert.equal(s.status, 200, s.text);
  assert.equal(s.json.version, next);
  assert.equal(counted().at(-1) && new URL(counted().at(-1).url, "http://x").searchParams.get("via"), "update", "the start is counted as via=update");
  const c = await call("POST", "/update/run", { action: "cancel" });
  assert.equal(c.status, 200, c.text);
  await call("POST", "/update/run", { action: "dismiss" });
}

test("the daily cron checks once a day: twice the same day, and after a restart, is one counter request", async () => {
  scene("ok");
  const day = (n) => DAILY + n * 86_400_000;
  await cron(w, day(0));
  assert.equal(counted().length, 1);
  assert.equal(new URL(counted()[0].url, "http://x").searchParams.get("via"), "cron");
  await cron(w, day(0) + 600_000 - 1);
  await cron(w, day(0));
  assert.equal(counted().length, 1, "a second run the same day checks nothing");
  // Durable: a new isolate on the same R2 knows the day was done.
  await w.stop({ keepState: true });
  w = await startWorker({ state: w.state, vars });
  await cron(w, day(0));
  assert.equal(counted().length, 1, "a restart does not check again");
  await cron(w, NORMAL);
  assert.equal(counted().length, 1, "a normal run never checks");
  await cron(w, day(1));
  assert.equal(counted().length, 2, "the next day checks again");
  assert.equal(new URL(counted()[1].url, "http://x").searchParams.get("via"), "cron");
});

test("the cron check refreshes the cache the admin reads: no second look until it is old", async () => {
  scene("ok");
  await cron(w, DAILY + 5 * 86_400_000);
  assert.equal(counted().length, 1);
  const r = await call("GET", "/update");
  assert.deepEqual([r.status, r.json.available, r.json.latest.version], [200, true, next], r.text);
  assert.equal(counted().length, 1, "the admin read the cron's copy");
});

test("a cron check with the counter down still refreshes from GitHub and marks the day", async () => {
  scene("down");
  const before = githubReads();
  await cron(w, DAILY + 9 * 86_400_000);
  assert.equal(counted().length, 1);
  assert.equal(githubReads(), before + 1);
  await cron(w, DAILY + 9 * 86_400_000);
  assert.equal(counted().length, 1, "a failed counter is not retried the same day");
});
