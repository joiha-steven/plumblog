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

let bound, broken;
before(async () => {
  [bound, broken] = await Promise.all([
    startWorker({ seedSql: SEED }),
    startWorker({ seedSql: SEED, unbind: ["STATS"], vars: { PLUMBLOG_TEST_MARKER_BUCKET: "NO_SUCH_BUCKET" } }),
  ]);
});
after(async () => {
  await Promise.all([bound?.stop(), broken?.stop()]);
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
  assert.deepEqual(await listed(bound), { name: "stats", enabled: true, disabled_reason: null, updated_at: (await listed(bound)).updated_at, missing: [] });
  assert.equal((await page(bound)).split(BEACON).length - 1, 1, "binding present: the beacon is on the page");

  assert.equal((await toggle(bound, false)).status, 204);
  assert.equal(enabledInD1(bound), 0);
  assert.deepEqual(markers(bound), []);
  assert.ok(!(await page(bound)).includes(BEACON));
});

test("marker put fails on enable: a plain error, logged, and the plugin stays enabled in D1", async () => {
  const r = await toggle(broken, true);
  assert.equal(r.status, 503);
  assert.deepEqual(r.json, { error: "plugin.marker_failed" });
  assert.equal(enabledInD1(broken), 1, "D1 was committed first");
  assert.deepEqual(markers(broken), []);
  await logged(broken, /plugin\.marker_failed id=stats on=true/);
});

test("marker delete fails on disable: the toggle fails and D1 is unchanged", async () => {
  assert.equal(enabledInD1(broken), 1, "left enabled by the test above");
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
