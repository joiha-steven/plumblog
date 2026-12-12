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

async function api(w, method, path, body, ray) {
  const headers = { origin: w.url, authorization: `Bearer ${TOKEN}`, ...(ray ? { "cf-ray": ray } : {}) };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(w.url + path, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null };
}
const toggle = (w, enabled, ray) => api(w, "PUT", "/api/v1/plugins/stats", { enabled }, ray);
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
  // One line: the put, the cleanup delete and the undo's marker delete all failed in R2.
  await logged(broken, /plugin\.toggle_failed id=stats on=true step=marker error=.* cleanup=failed: .* undo=undone, marker marker failed/);
  assert.equal(lines(broken, /plugin\.toggle_failed/).length, 1);
});

test("marker delete fails on disable: the toggle fails and D1 is unchanged", async () => {
  // The marker bucket refuses every write, so "on" can only be set in D1 here.
  broken.exec("INSERT INTO plugins (id, enabled, updated_at) VALUES ('stats', 1, 1) ON CONFLICT (id) DO UPDATE SET enabled = 1");
  assert.equal(enabledInD1(broken), 1);
  const r = await toggle(broken, false);
  assert.equal(r.status, 503);
  assert.deepEqual(r.json, { error: "plugin.marker_failed" });
  assert.equal(enabledInD1(broken), 1, "the delete comes first, so D1 never changed");
  await logged(broken, /plugins\/on\/stats \(on=false\) was not changed/);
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
  w.exec("CREATE TABLE IF NOT EXISTS test_pause (point TEXT PRIMARY KEY, holder TEXT, released INTEGER NOT NULL DEFAULT 0); DELETE FROM test_pause; CREATE TABLE IF NOT EXISTS test_fail (point TEXT PRIMARY KEY); DELETE FROM test_fail;");

/**
 * From the state `start`, runs the toggle `first` until it holds at `point` (seen when
 * `reached()` holds), then the whole of the opposite toggle, then the rest of `first`. The
 * end state must be the same in D1 and R2, and D1 must hold `final`.
 */
async function interleave(point, start, first, reached, final, { fail = null, heldStatus = 204, second = !first } = {}) {
  const w = racing;
  reset(w);
  assert.equal((await toggle(w, start)).status, 204);
  assert.deepEqual([enabledInD1(w), hasMarker(w)], [start ? 1 : 0, start], "the start state");
  for (const f of [fail ?? []].flat()) w.exec(`INSERT INTO test_fail (point) VALUES ('${f}')`);
  w.exec(`INSERT INTO test_pause (point) VALUES ('${point}')`);
  const held = toggle(w, first);
  try {
    await until(reached, `${point} reached`);
    assert.equal((await toggle(w, second)).status, 204, "the toggle in between");
  } finally {
    w.exec("UPDATE test_pause SET released = 1");
  }
  const res = await held;
  w.exec("DELETE FROM test_pause; DELETE FROM test_fail;");
  assert.deepEqual(
    { d1: enabledInD1(w), marker: hasMarker(w) },
    { d1: final ? 1 : 0, marker: final },
    "D1 and the R2 marker agree after the two toggles",
  );
  assert.equal(res.status, heldStatus, "the held toggle");
  return res;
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

// A step that fails after the toggle's D1 write (injected through test_fail). A failed
// disable is never undone (off is the safe side): it retries the marker delete, and only if
// that fails too answers 503 plugin.cleanup_pending. A failed enable is undone only while D1
// still holds its own write, so it never turns off what another request has just turned on.
// Each failed request writes one Worker log line and one system log entry.
/** Lines of the Worker log that match `re`. */
const lines = (w, re) => w.log().split("\n").filter((l) => re.test(l));
/** The plugin's system log entries with an error code, oldest first. */
const failures = (w, ray) =>
  w.query(`SELECT error_code, detail FROM system_log WHERE kind = 'plugin.changed' AND error_code IS NOT NULL${ray ? ` AND request_id = '${ray}'` : ""} ORDER BY id`);

test("enable's D1 re-read fails after a whole disable ran: 503, and both end off", async () => {
  await interleave("enable:before_marker", false, true, () => enabledInD1(racing) === 1, false, { fail: "enable:check", heldStatus: 503 });
});

test("disable's marker delete fails after a whole enable ran: the retry removes it, 204, both end off", async () => {
  await interleave("disable:before_d1", true, false, () => !hasMarker(racing), false, { fail: "disable:marker" });
});

test("two disables, one fails after the other finished: never turned back on, both end off", async () => {
  await interleave("disable:before_marker", true, false, () => enabledInD1(racing) === 0, false, { second: false, fail: "disable:check" });
});

test("two enables, one fails after the other finished: its undo does not turn off the other's enable", async () => {
  await interleave("enable:before_marker", false, true, () => enabledInD1(racing) === 1, true, { second: true, fail: "enable:check", heldStatus: 503 });
});

/**
 * One toggle from `start` with every point in `fail` injected; returns the answer. Its log line
 * and system log entries are found by its own request id (`cf-ray`): an earlier request's line or
 * entry can land after this one's answer, and must not be counted as its own.
 */
async function failedToggle(start, fail, { pattern = /plugin\.toggle_failed/, entries = 1 } = {}) {
  const w = racing;
  reset(w);
  assert.equal((await toggle(w, start)).status, 204);
  for (const f of fail) w.exec(`INSERT INTO test_fail (point) VALUES ('${f}')`);
  const ray = `toggle-${randomBytes(8).toString("hex")}`;
  const mine = () => lines(w, pattern).filter((l) => l.includes(`[${ray}]`));
  const r = await toggle(w, !start, ray);
  w.exec("DELETE FROM test_fail");
  const end = Date.now() + 5_000;
  while ((mine().length === 0 || failures(w, ray).length < entries) && Date.now() < end) await new Promise((ok) => setTimeout(ok, 50));
  assert.equal(mine().length, 1, "one log line for the request");
  assert.equal(failures(w, ray).length, entries, "its error entries in the system log");
  return { r, line: mine()[0], entry: failures(w, ray).at(-1) };
}

test("enable whose D1 re-read fails: 503, D1 and the marker off again, one line with every outcome", async () => {
  const { r, line, entry } = await failedToggle(false, ["enable:check"]);
  assert.equal(r.status, 503);
  assert.deepEqual(r.json, { error: "plugin.marker_failed" });
  assert.deepEqual({ d1: enabledInD1(racing), marker: hasMarker(racing) }, { d1: 0, marker: false });
  assert.match(line, /id=stats on=true step=check error=test: a failure injected at enable:check cleanup=done undo=undone/);
  assert.equal(entry.error_code, "plugin.marker_failed");
});

test("disable whose marker delete and its retry fail: 503 cleanup_pending, D1 stays off, never undone", async () => {
  const { r, line, entry } = await failedToggle(true, ["disable:marker", "disable:cleanup"]);
  assert.equal(r.status, 503);
  assert.deepEqual(r.json, { error: "plugin.cleanup_pending" });
  assert.equal(enabledInD1(racing), 0, "off in settings");
  assert.match(line, /id=stats on=false step=marker error=test: a failure injected at disable:marker cleanup=failed: test: a failure injected at disable:cleanup undo=never/);
  assert.equal(entry.error_code, "plugin.cleanup_pending", "the owner sees it in the system log");
  assert.equal((await listed(racing)).enabled, false, "the admin's re-read shows off");
});

test("disable whose marker delete fails once: the retry removes it, 204, one warning line, no error entry", async () => {
  const changes = () => racing.query("SELECT detail FROM system_log WHERE kind = 'content.changed' AND error_code IS NULL").length;
  const before = changes();
  const { r, line } = await failedToggle(true, ["disable:marker"], { pattern: /plugin\.toggle_retried/, entries: 0 });
  assert.equal(r.status, 204);
  assert.deepEqual({ d1: enabledInD1(racing), marker: hasMarker(racing) }, { d1: 0, marker: false });
  assert.match(line, /on=false step=marker .* cleanup=done/);
  assert.equal(changes(), before + 2, "plain changed entries only: the start toggle's and this disable's");
});

test("enable whose re-read, cleanup delete and D1 undo fail after a whole disable ran: one more delete, both end off", async () => {
  await interleave("enable:before_marker", false, true, () => enabledInD1(racing) === 1, false, {
    fail: ["enable:check", "enable:cleanup", "enable:undo"],
    heldStatus: 503,
  });
  await logged(racing, /plugin\.toggle_failed id=stats on=true step=check .*cleanup=failed: .* undo=failed: test: a failure injected at enable:undo; marker delete done/);
});

test("disable whose delete and retry fail while an enable ran in between: not cleanup_pending, D1 seen on, both end on", async () => {
  const res = await interleave("disable:before_marker", true, false, () => enabledInD1(racing) === 0, true, {
    fail: ["disable:marker", "disable:cleanup"],
    heldStatus: 503,
  });
  assert.deepEqual(res.json, { error: "plugin.marker_failed" });
  await logged(racing, /plugin\.toggle_failed id=stats on=false step=marker .* d1=on/);
  assert.equal(failures(racing).at(-1).error_code, "plugin.marker_failed");
});
