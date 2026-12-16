// Automatic updates of plugins with a background part (decision 2026-12-14-plugin-off-always-works,
// docs/architecture/plugin-server.md), on a blog with no Cloudflare token stored: a plugin whose
// background part is on is held for a click before anything is downloaded, and the next package
// still installs; one whose update adds a background part is installed, put back when its redeploy
// fails, held, and the run stops there. With a token stored: package-auto-update-token.test.mjs.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { createServer } from "node:http";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";
import { fakeJobsCloudflare } from "./jobs-cf-fake.mjs";
import { minisignKey, packageZip } from "./package-zip.mjs";
import { DAILY, assertWithinBudget, cron, jobRuns, subrequests } from "./subreq.mjs";

const DAY = 86_400_000;
const AUTO_AFTER_DAILY = 8 * 60_000; // 03:12 -> 03:20, the automatic updates' slot
const T = Date.now();
const sha = (b) => createHash("sha256").update(b).digest("hex");
const SESSION = randomBytes(32).toString("base64url");
const TOK = `plb_${randomBytes(32).toString("base64url")}`;
// An API token sends its own Cloudflare token with every change that redeploys (test value).
const CF = { token: `cfut_${randomBytes(24).toString("hex")}` };
const K = minisignKey();
const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(SESSION)}', 1, ${T}, ${T + DAY});`,
  `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 'boss', '${sha(TOK)}', 'owner', ${T}, NULL, NULL);`,
].join("\n");

function hashOf(files) {
  const parts = [Buffer.from("plumblog-plugin 1\n")];
  for (const p of Object.keys(files).sort()) {
    const t = Buffer.from(files[p]);
    parts.push(Buffer.from(`f ${Buffer.byteLength(p)} ${p} ${t.length}\n`), t, Buffer.from("\n"));
  }
  return sha(Buffer.concat(parts));
}
/** Plugin `test/<name>` at `version`, with a background part (daily, no hosts or permissions) when `server`. */
function zip(name, version, server) {
  const m = { name, id: `test/${name}`, version, api: { min: 1, max: 1 }, slots: ["body_end"], update_url: `https://plugins.example.com/${name}/index.json`, capabilities: { hosts: [] } };
  const files = { "partials/body_end.html": `<p>${name} ${version}</p>` };
  if (server) {
    m.server = { entry: "server/jobs.mjs", api: { min: 1, max: 1 }, events: ["daily"] };
    files["server/jobs.mjs"] = `export default {}; // ${version}\n`;
  }
  files["plugin.toml.json"] = JSON.stringify(m);
  return packageZip(Buffer.from(JSON.stringify({ kind: "plugin", id: m.id, api: 2, name, version, hash: hashOf(files), files })), [], K);
}

async function call(method, path, body, { session = false } = {}) {
  const headers = session ? { origin: w.url, cookie: `__Host-plumblog_session=${SESSION}` } : { authorization: `Bearer ${TOK}` };
  if (body !== undefined) headers["content-type"] = Buffer.isBuffer(body) ? "application/octet-stream" : "application/json";
  const res = await fetch(`${w.url}/api/v1${path}`, { method, headers, body: Buffer.isBuffer(body) ? body : body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}

let w, pub, cf, day = 0, runs = 0;
const routes = {};
/** Every zip fetched, by path. */
const fetched = [];
before(async () => {
  pub = createServer((req, res) => (routes[req.url.split("?")[0]] ?? ((_q, r) => r.writeHead(404).end("no")))(req, res));
  await new Promise((ok) => pub.listen(0, "127.0.0.1", ok));
  cf = await fakeJobsCloudflare();
  // No token stored (cf.vars without UPDATE_TOKEN): the switches below paste the API token's own.
  const { UPDATE_TOKEN: _none, ...vars } = cf.vars;
  w = await startWorker({ seedSql, vars: { PLUMBLOG_TEST_PACKAGE_BASE: `http://127.0.0.1:${pub.address().port}`, ...vars } });
  for (const [name, server] of [["mailer", true], ["plain", false], ["later", false]]) {
    assert.equal((await call("POST", "/packages/zip", zip(name, "1.0.0", server))).status, 201);
    assert.equal((await call("PUT", "/packages/plugins/active", { id: `test/${name}`, version: "1.0.0", ...CF })).status, 200);
    assert.equal((await call("PUT", `/plugins/${name}`, { enabled: true, ...CF })).status, 204);
  }
});
after(async () => {
  await w?.stop();
  await cf?.close();
  await new Promise((done) => (pub.closeAllConnections(), pub.close(done)));
});

/** Publishes `version` of `name` (with a background part when `server`) and runs the day's check. */
async function release(offers) {
  day++;
  for (const [name, version, server] of offers) {
    const bytes = zip(name, version, server);
    const base = `https://plugins.example.com/${name}`;
    const offer = { version, url: `${base}/${version}.zip`, sha256: sha(bytes), size: bytes.length, api: { min: 1, max: 1 }, changelog: "" };
    routes[`/${name}/index.json`] = (_r, res) => res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({ id: `test/${name}`, versions: [offer] }));
    routes[`/${name}/${version}.zip`] = (req, res) => (fetched.push(req.url), res.writeHead(200, { "content-type": "application/zip", "content-length": bytes.length }).end(bytes));
  }
  await cron(w, DAILY + day * DAY);
  await subrequests(w, ++runs);
}
async function auto() {
  await cron(w, DAILY + day * DAY + AUTO_AFTER_DAILY);
  await subrequests(w, ++runs);
}
const active = (name) => w.query(`SELECT version FROM packages WHERE id = 'test/${name}' AND status = 'active'`)[0]?.version ?? null;
const held = () => JSON.parse(w.query("SELECT value_json FROM settings WHERE key = 'package_update_held'")[0]?.value_json ?? "[]");
const autoLogs = () => w.query("SELECT detail, error_code FROM system_log WHERE detail LIKE '%action\tauto_update%' ORDER BY id").map((r) => ({ ...r }));
const offerOf = async (name) => (await call("GET", "/packages", undefined, { session: true })).json.packages.find((p) => p.id === `test/${name}` && p.status === "active").update;

test("a plugin whose background part is on is held before any download; the next package still installs", async () => {
  assert.equal((await call("PUT", "/settings/package_auto_update", { value: ["plugin:test/mailer", "plugin:test/plain"] }, { session: true })).status, 204);
  await release([["mailer", "1.0.1", true], ["plain", "1.0.1", false]]);
  await auto();
  assert.deepEqual(fetched, ["/plain/1.0.1.zip"], "the held plugin's zip is never fetched");
  assert.equal(active("mailer"), "1.0.0");
  assert.equal(active("plain"), "1.0.1", "the ordinary package after it installs in the same run");
  assert.deepEqual(held(), ["plugin:test/mailer@1.0.1!token"]);
  const offer = await offerOf("mailer");
  assert.equal(offer.held_token, true);
  assert.equal(offer.held, undefined, "not the 'asks for more' hold");
  const logs = autoLogs().filter((l) => String(l.detail).includes("test/mailer"));
  assert.equal(logs.length, 1);
  assert.match(String(logs[0].detail), /auto_update_held/);
  assert.match(String(logs[0].detail), /needs your Cloudflare token/);
  assert.doesNotMatch(String(logs[0].detail), /API token/);

  // The next day: held again without a download, and no second log line.
  day++;
  await auto();
  assert.deepEqual(fetched, ["/plain/1.0.1.zip"]);
  assert.equal(autoLogs().filter((l) => String(l.detail).includes("test/mailer")).length, 1);
});

test("an update that adds a background part is put back when its redeploy fails, held, and the run stops there", async () => {
  assert.equal((await call("PUT", "/settings/package_auto_update", { value: ["plugin:test/later", "plugin:test/plain"] }, { session: true })).status, 204);
  fetched.length = 0;
  await release([["later", "1.0.1", true], ["plain", "1.0.2", false]]);
  await auto();
  assert.deepEqual(fetched, ["/later/1.0.1.zip"], "the run stopped after the undone install");
  assert.equal(active("later"), "1.0.0", "put back");
  assert.equal(active("plain"), "1.0.1", "not reached this run");
  assert.ok(held().includes("plugin:test/later@1.0.1!token"));
  const undone = autoLogs().filter((l) => String(l.detail).includes("test/later")).at(-1);
  assert.equal(undone.error_code, "update.token_missing");
  assert.match(String(undone.detail), /auto_update_undone/);

  day++;
  await auto();
  assert.deepEqual(fetched, ["/later/1.0.1.zip", "/plain/1.0.2.zip"], "held: not installed and undone again");
  assert.equal(active("plain"), "1.0.2");
});

test("switched off, a held plugin is no longer marked and updates itself again", async () => {
  assert.equal((await call("PUT", "/settings/package_auto_update", { value: ["plugin:test/later", "plugin:test/mailer"] }, { session: true })).status, 204);
  // mailer was held before its download, later after a put-back install.
  for (const name of ["mailer", "later"]) {
    assert.equal((await offerOf(name)).held_token, true);
    assert.equal((await call("PUT", `/plugins/${name}`, { enabled: false, ...CF })).status, 204);
    assert.equal((await offerOf(name)).held_token, undefined, `${name}: the list stops saying it waits`);
  }
  await release([["mailer", "1.0.1", true], ["later", "1.0.1", true]]);
  await auto();
  assert.equal(active("mailer"), "1.0.1", "off redeploys nothing: the switch's promise holds");
  assert.equal(active("later"), "1.0.0", "a version already tried still waits for a click");
});

test("the run's subrequests stay inside its budget", () => {
  assertWithinBudget(jobRuns(w, "package_updates.auto"), "package_updates.auto");
});
