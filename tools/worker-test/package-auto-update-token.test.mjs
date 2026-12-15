// Automatic updates of plugins with a background part on a blog with a Cloudflare token stored
// (decision 2026-12-15-scheduled-plugin-updates, issue #892): the scheduled run redeploys the
// plugin Worker with that token, under the updater's lease, so a patch installs by itself. A token
// Cloudflare refuses puts the update back, holds it for a click and says so in the System log; an
// update that asks for a new host still waits for the owner. No token stored:
// package-auto-update-server.test.mjs.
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
/** Plugin `test/mailer` at `version`, with a background part (daily; `hosts` it fetches). */
function zip(version, hosts = []) {
  const m = { name: "mailer", id: "test/mailer", version, api: { min: 1, max: 1 }, slots: ["body_end"], update_url: "https://plugins.example.com/mailer/index.json", capabilities: { hosts: [] } };
  m.server = { entry: "server/jobs.mjs", api: { min: 1, max: 1 }, events: ["daily"], hosts };
  const files = { "partials/body_end.html": `<p>mailer ${version}</p>`, "server/jobs.mjs": `export default {}; // ${version}\n` };
  files["plugin.toml.json"] = JSON.stringify(m);
  return packageZip(Buffer.from(JSON.stringify({ kind: "plugin", id: m.id, api: 2, name: "mailer", version, hash: hashOf(files), files })), [], K);
}

async function call(method, path, body, { session = false } = {}) {
  const headers = session ? { origin: w.url, cookie: `__Host-plumblog_session=${SESSION}` } : { authorization: `Bearer ${TOK}` };
  if (body !== undefined) headers["content-type"] = Buffer.isBuffer(body) ? "application/octet-stream" : "application/json";
  const res = await fetch(`${w.url}/api/v1${path}`, { method, headers, body: Buffer.isBuffer(body) ? body : body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}

/**
 * In front of the fake Cloudflare: records each plugin Worker upload with its bearer token, and
 * while `refuse` is set answers every call as Cloudflare does for a token without the permission.
 */
async function recordingCloudflare(base) {
  const seen = { uploads: [], refuse: false };
  const server = createServer(async (req, res) => {
    const chunks = [];
    for await (const c of req) chunks.push(c);
    if (seen.refuse) {
      // 401: Cloudflare no longer accepts the token (revoked or expired), `update.token_rejected`.
      res.writeHead(401, { "content-type": "application/json" });
      return res.end(JSON.stringify({ success: false, result: null, errors: [{ code: 10000, message: "Authentication error" }] }));
    }
    if (req.method === "PUT" && /\/workers\/scripts\/blog-jobs$/.test(req.url)) seen.uploads.push({ auth: req.headers.authorization, body: Buffer.concat(chunks).toString() });
    const headers = Object.fromEntries(Object.entries(req.headers).filter(([k]) => !["host", "content-length", "connection"].includes(k)));
    const r = await fetch(`${base}${req.url}`, { method: req.method, headers, body: chunks.length ? Buffer.concat(chunks) : undefined });
    res.writeHead(r.status, { "content-type": "application/json" });
    res.end(Buffer.from(await r.arrayBuffer()));
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  seen.url = `http://127.0.0.1:${server.address().port}`;
  seen.close = () => new Promise((ok) => (server.closeAllConnections(), server.close(ok)));
  return seen;
}

let w, pub, cf, front, day = 0, runs = 0;
const routes = {};
const fetched = [];
before(async () => {
  pub = createServer((req, res) => (routes[req.url.split("?")[0]] ?? ((_q, r) => r.writeHead(404).end("no")))(req, res));
  await new Promise((ok) => pub.listen(0, "127.0.0.1", ok));
  cf = await fakeJobsCloudflare();
  front = await recordingCloudflare(cf.vars.PLUMBLOG_TEST_UPDATE_BASE);
  // cf.vars has UPDATE_TOKEN: the blog's stored token, which the scheduled run now uses.
  const vars = { ...cf.vars, PLUMBLOG_TEST_UPDATE_BASE: front.url, PLUMBLOG_TEST_PACKAGE_BASE: `http://127.0.0.1:${pub.address().port}` };
  w = await startWorker({ seedSql, vars });
  assert.equal((await call("POST", "/packages/zip", zip("1.0.0"))).status, 201);
  assert.equal((await call("PUT", "/packages/plugins/active", { id: "test/mailer", version: "1.0.0", ...CF })).status, 200);
  assert.equal((await call("PUT", "/plugins/mailer", { enabled: true, ...CF })).status, 204);
  assert.equal((await call("PUT", "/settings/package_auto_update", { value: ["plugin:test/mailer"] }, { session: true })).status, 204);
  front.uploads.length = 0;
});
after(async () => {
  await w?.stop();
  await front?.close();
  await cf?.close();
  await new Promise((done) => (pub.closeAllConnections(), pub.close(done)));
});

/** Publishes mailer `version` (fetching `hosts`), runs the day's check, then the automatic updates. */
async function releaseAndRun(version, hosts) {
  day++;
  const bytes = zip(version, hosts);
  const base = "https://plugins.example.com/mailer";
  const offer = { version, url: `${base}/${version}.zip`, sha256: sha(bytes), size: bytes.length, api: { min: 1, max: 1 }, changelog: "" };
  routes["/mailer/index.json"] = (_r, res) => res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({ id: "test/mailer", versions: [offer] }));
  routes[`/mailer/${version}.zip`] = (req, res) => (fetched.push(req.url), res.writeHead(200, { "content-type": "application/zip", "content-length": bytes.length }).end(bytes));
  await cron(w, DAILY + day * DAY);
  await subrequests(w, ++runs);
  await auto();
}
async function auto() {
  await cron(w, DAILY + day * DAY + AUTO_AFTER_DAILY);
  await subrequests(w, ++runs);
}
const active = () => w.query("SELECT version FROM packages WHERE id = 'test/mailer' AND status = 'active'")[0]?.version ?? null;
const held = () => JSON.parse(w.query("SELECT value_json FROM settings WHERE key = 'package_update_held'")[0]?.value_json ?? "[]");
const autoLogs = () => w.query("SELECT detail, error_code FROM system_log WHERE detail LIKE '%action\tauto_update%' ORDER BY id").map((r) => ({ ...r }));

test("a patch of a plugin whose background part is on installs by itself, redeploying with the stored token", async () => {
  await releaseAndRun("1.0.1");
  assert.deepEqual(fetched, ["/mailer/1.0.1.zip"]);
  assert.equal(active(), "1.0.1");
  assert.equal(front.uploads.length, 1, "the plugin Worker was redeployed once");
  assert.equal(front.uploads[0].auth, `Bearer ${cf.vars.UPDATE_TOKEN}`, "with the stored token");
  assert.match(front.uploads[0].body, /mailer 1\.0\.1|\/\/ 1\.0\.1/, "carrying the new version's code");
  assert.deepEqual(held(), []);
  const last = autoLogs().at(-1);
  assert.match(String(last.detail), /action\tauto_update\n/);
  assert.match(String(last.detail), /1\.0\.0 -> 1\.0\.1, installed/);
  assert.equal(w.query("SELECT COUNT(*) AS n FROM system_log WHERE detail LIKE '%auto_update_held%'")[0].n, 0);
});

test("a token Cloudflare refuses puts the update back, holds it with a System log line, and the next run does not retry", async () => {
  front.refuse = true;
  await releaseAndRun("1.0.2");
  front.refuse = false;
  assert.equal(active(), "1.0.1", "put back");
  assert.ok(held().includes("plugin:test/mailer@1.0.2!token"), JSON.stringify(held()));
  const undone = autoLogs().at(-1);
  assert.match(String(undone.detail), /auto_update_undone/);
  assert.match(String(undone.error_code), /^update\.token_/);
  const offer = (await call("GET", "/packages", undefined, { session: true })).json.packages.find((p) => p.id === "test/mailer" && p.status === "active").update;
  assert.equal(offer.held_token, true, "the list says it waits for a click");

  const before = fetched.length;
  day++;
  await auto();
  assert.equal(fetched.length, before, "held: not downloaded again");
  assert.equal(active(), "1.0.1");
});

test("an update whose background part fetches a new host still waits for the owner", async () => {
  const uploads = front.uploads.length;
  await releaseAndRun("1.0.3", ["api.example.com"]);
  assert.equal(active(), "1.0.1");
  assert.equal(front.uploads.length, uploads, "nothing redeployed");
  const refused = autoLogs().at(-1);
  assert.match(String(refused.detail), /auto_update_refused/);
  assert.equal(refused.error_code, "package.hosts_added");
});

test("the run's subrequests stay inside its budget", () => {
  assertWithinBudget(jobRuns(w, "package_updates.auto"), "package_updates.auto");
});
