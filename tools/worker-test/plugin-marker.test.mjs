// Plugin state outside D1 (docs/ARCHITECTURE.md, Plugins): `PUT /api/v1/plugins/<id>` mirrors
// the enabled state as the R2 marker plugins/on/<id>, in the order that keeps a failure
// harmless, and plugin.toml `requires` keeps a plugin inactive while a Worker binding it needs
// is missing. The second Worker has no STATS binding and a marker bucket that does not exist
// (the test-only PLUMBLOG_TEST_MARKER_BUCKET), so every marker write fails.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import { after, before, test } from "node:test";
import { r2File, startWorker } from "./harness.mjs";

const T = Date.now();
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const SEED = `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
  (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
  (13, 1, 'boss', '${createHash("sha256").update(TOKEN).digest("hex")}', 'owner', ${T}, NULL, NULL);`;
const BEACON = "<script>(function(R){";

let bound, broken, racing;
before(async () => {
  [bound, broken, racing] = await Promise.all([
    startWorker({ seedSql: SEED }),
    startWorker({ seedSql: SEED, unbind: ["STATS"], vars: { PLUMBLOG_TEST_MARKER_BUCKET: "NO_SUCH_BUCKET" } }),
    // PLUMBLOG_TEST_PAUSES: a toggle holds at the step named in the table test_pause.
    startWorker({ seedSql: SEED, vars: { PLUMBLOG_TEST_PAUSES: "1" } }),
  ]);
});
after(async () => {
  await Promise.all([bound?.stop(), broken?.stop(), racing?.stop()]);
});

async function api(w, method, path, body) {
  const headers = { origin: w.url, authorization: `Bearer ${TOKEN}` };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(w.url + path, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null };
}
const toggle = (w, enabled) => api(w, "PUT", "/api/v1/plugins/stats", { enabled });
const listed = async (w) => (await api(w, "GET", "/api/v1/plugins")).json.plugins.find((p) => p.name === "stats");
const enabledInD1 = (w) => w.query("SELECT enabled FROM plugins WHERE id = 'stats'")[0]?.enabled;
const page = async (w) => (await fetch(`${w.url}/`)).text();
/** Waits (bounded) for wrangler's output to show `re`: it reaches the pipe after the response. */
async function logged(w, re, ms = 5_000) {
  const end = Date.now() + ms;
  while (!re.test(w.log())) {
    if (Date.now() > end) assert.match(w.log(), re);
    await new Promise((ok) => setTimeout(ok, 50));
  }
}
/** Keys under plugins/on/ in the Worker's local R2, read from miniflare's own table. */
function markers(w) {
  const f = r2File(w.state);
  if (!f) return [];
  const db = new DatabaseSync(f, { readOnly: true });
  try {
    return db.prepare("SELECT key FROM _mf_objects WHERE key LIKE 'plugins/on/%' ORDER BY key").all().map((r) => r.key);
  } finally {
    db.close();
  }
}

test("on: D1 enabled and the marker put; off: marker deleted and D1 disabled; the binding is there", async () => {
  assert.deepEqual(markers(bound), []);
  assert.equal((await toggle(bound, true)).status, 204);
  assert.equal(enabledInD1(bound), 1);
  assert.deepEqual(markers(bound), ["plugins/on/stats"]);
  const row = await listed(bound);
  assert.deepEqual([row.enabled, row.disabled_reason, row.available, row.missing], [true, null, true, []]);
  assert.equal((await page(bound)).split(BEACON).length - 1, 1, "binding present: the beacon is on the page");

  assert.equal((await toggle(bound, false)).status, 204);
  assert.equal(enabledInD1(bound), 0);
  assert.deepEqual(markers(bound), []);
  assert.ok(!(await page(bound)).includes(BEACON));
});

test("marker put fails on enable: a plain error, logged, and D1 is put back to off", async () => {
  const r = await toggle(broken, true);
  assert.equal(r.status, 503);
  assert.deepEqual(r.json, { error: "plugin.marker_failed" });
  assert.equal(enabledInD1(broken), 0, "the enable was undone, so the switch the admin flips back shows D1");
  assert.deepEqual(markers(broken), []);
  await logged(broken, /plugin\.marker_failed id=stats on=true/);
  await logged(broken, /plugin\.toggle_undone id=stats on=false/);
});

test("marker delete fails on disable: the toggle fails and D1 is unchanged", async () => {
  // The marker bucket refuses every write, so "on" can only be set in D1 here.
  broken.exec("INSERT INTO plugins (id, enabled, updated_at) VALUES ('stats', 1, 1) ON CONFLICT (id) DO UPDATE SET enabled = 1");
  assert.equal(enabledInD1(broken), 1);
  const r = await toggle(broken, false);
  assert.equal(r.status, 503);
  assert.deepEqual(r.json, { error: "plugin.marker_failed" });
  assert.equal(enabledInD1(broken), 1, "the delete comes first, so D1 never changed");
  await logged(broken, /plugin\.marker_failed id=stats on=false/);
});

test("requires = [\"STATS\"] with no STATS binding: enabled, yet no beacon, and the list names the binding", async () => {
  assert.equal(enabledInD1(broken), 1);
  const p = await listed(broken);
  assert.equal(p.enabled, true);
  assert.deepEqual(p.missing, ["STATS"]);
  const html = await page(broken);
  assert.ok(!html.includes(BEACON) && !html.includes("/_pb/hit"), "no beacon without the binding");
});

/** Polls (bounded) until `ok()` holds. */
async function until(ok, what, ms = 8_000) {
  const end = Date.now() + ms;
  while (!ok()) {
    if (Date.now() > end) assert.fail(`timed out waiting for: ${what}`);
    await new Promise((r) => setTimeout(r, 20));
  }
}
const hasMarker = (w) => markers(w).includes("plugins/on/stats");

/** Empties the test-only pause and failure tables (test_pause, test_fail). */
const reset = (w) =>
  w.exec("CREATE TABLE IF NOT EXISTS test_pause (point TEXT PRIMARY KEY); DELETE FROM test_pause; CREATE TABLE IF NOT EXISTS test_fail (point TEXT PRIMARY KEY); DELETE FROM test_fail;");

/**
 * From the state `start`, runs the toggle `first` until it holds at `point` (seen when
 * `reached()` holds), then the whole of the opposite toggle, then the rest of `first`. The
 * end state must be the same in D1 and R2, and D1 must hold `final`.
 */
async function interleave(point, start, first, reached, final, { fail = null, heldStatus = 204 } = {}) {
  const w = racing;
  reset(w);
  assert.equal((await toggle(w, start)).status, 204);
  assert.deepEqual([enabledInD1(w), hasMarker(w)], [start ? 1 : 0, start], "the start state");
  if (fail) w.exec(`INSERT INTO test_fail (point) VALUES ('${fail}')`);
  w.exec(`INSERT INTO test_pause (point) VALUES ('${point}')`);
  const held = toggle(w, first);
  try {
    await until(reached, `${point} reached`);
    assert.equal((await toggle(w, !first)).status, 204, "the toggle in between");
  } finally {
    w.exec("DELETE FROM test_pause");
  }
  assert.equal((await held).status, heldStatus, "the held toggle");
  w.exec("DELETE FROM test_fail");
  assert.deepEqual(
    { d1: enabledInD1(w), marker: hasMarker(w) },
    { d1: final ? 1 : 0, marker: final },
    "D1 and the R2 marker agree after the two toggles",
  );
}

test("enable writes D1, a whole disable runs, enable puts the marker: both end off", async () => {
  await interleave("enable:before_marker", false, true, () => enabledInD1(racing) === 1, false);
});

test("disable deletes the marker, a whole enable runs, disable writes D1: both end off", async () => {
  await interleave("disable:before_d1", true, false, () => !hasMarker(racing), false);
});

test("disable writes D1, a whole enable runs, disable goes on: both end on", async () => {
  await interleave("disable:before_marker", true, false, () => enabledInD1(racing) === 0, true);
});

test("enable puts the marker, a whole disable runs, enable goes on: both end off", async () => {
  await interleave("enable:before_check", false, true, () => hasMarker(racing), false);
});

// A step that fails inside the convergence (test_fail) must not leave the marker on while
// D1 is off, nor D1 different from what the admin's switch shows once it flips back (the
// request's prior state): the failed toggle deletes the marker, then puts D1 and the marker
// back as they were.
test("enable's D1 re-read fails after a whole disable ran: 503, and both end off", async () => {
  await interleave("enable:before_marker", false, true, () => enabledInD1(racing) === 1, false, { fail: "enable:check", heldStatus: 503 });
});

test("disable's marker delete fails after a whole enable ran: 503, and both end on", async () => {
  await interleave("disable:before_d1", true, false, () => !hasMarker(racing), true, { fail: "disable:marker", heldStatus: 503 });
});

/** One toggle with `fail` injected, from `start`: a 503, and D1 and the marker back at `start`. */
async function failedToggle(start, fail) {
  const w = racing;
  reset(w);
  assert.equal((await toggle(w, start)).status, 204);
  w.exec(`INSERT INTO test_fail (point) VALUES ('${fail}')`);
  const r = await toggle(w, !start);
  w.exec("DELETE FROM test_fail");
  assert.equal(r.status, 503);
  assert.deepEqual(r.json, { error: "plugin.marker_failed" });
  assert.deepEqual({ d1: enabledInD1(w), marker: hasMarker(w) }, { d1: start ? 1 : 0, marker: start }, "put back as it was");
}

test("enable whose D1 re-read fails: 503, and D1 and the marker are off again", async () => {
  await failedToggle(false, "enable:check");
  await logged(racing, /plugin\.converge_failed id=stats .*marker_delete=done/);
});

test("disable whose marker delete fails after the D1 write: 503, and D1 and the marker are on again", async () => {
  await failedToggle(true, "disable:marker");
  await logged(racing, /plugin\.toggle_undone id=stats on=true/);
});
