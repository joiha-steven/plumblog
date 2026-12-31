// Updates of installed plugins (docs/decisions/2026-12-10-plugin-updates.md), through the real Worker: the daily check
// caches a plugin's offer under `plugin:<id>`, held to the plugin api; POST /api/v1/packages/update installs it and
// makes it active, the old version `previous`. An update that declares an outside host the version it replaces did not
// is refused (409 package.hosts_added, the added hosts in `hosts`) until `accept_hosts` names exactly those; every
// refusal leaves the packages rows, the key pins and the site row as they were.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { createServer } from "node:http";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";
import { PASSWORD_HASH, withProof } from "./owner-proof.mjs";
import { minisignKey, packageZip } from "./package-zip.mjs";
import { r2, r2Body, r2Row } from "./r2.mjs";
import { DAILY, cron, subrequests } from "./subreq.mjs";

const DAY = 86_400_000;
const T = Date.now();
const ID = "test/photobox";
const INDEX = "https://plugins.example.com/photobox/index.json";
const sha = (b) => createHash("sha256").update(b).digest("hex");
const OWNER = randomBytes(32).toString("base64url");
const WRITER = randomBytes(32).toString("base64url");
const seedSql = [
  "INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES " +
    `(1, 'olga', 'olga', 'Olga', 'owner', ${PASSWORD_HASH}, NULL, ${T}, ${T}), (2, 'will', 'will', 'Will', 'writer', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(OWNER)}', 1, ${T}, ${T + DAY}), ('${sha(WRITER)}', 2, ${T}, ${T + DAY});`,
].join("\n");

/** `PushedPlugin::hash_input`: lengths in bytes, paths in order. */
function hashOf(files) {
  const parts = [Buffer.from("plumblog-plugin 1\n")];
  for (const p of Object.keys(files).sort()) {
    const t = Buffer.from(files[p]);
    parts.push(Buffer.from(`f ${Buffer.byteLength(p)} ${p} ${t.length}\n`), t, Buffer.from("\n"));
  }
  return sha(Buffer.concat(parts));
}

const K = minisignKey();
/** The `test/photobox` zip at `version` declaring `hosts`, signed by K; its plugin.toml names the update index. */
function zip(version, hosts) {
  const m = { name: "photobox", id: ID, version, api: { min: 1, max: 1 }, slots: ["body_end"], update_url: INDEX, capabilities: { hosts } };
  const files = { "plugin.toml.json": JSON.stringify(m), "partials/body_end.html": `<p class="pkg-mark">${version}</p>` };
  const doc = { kind: "plugin", id: ID, api: 2, name: "photobox", version, hash: hashOf(files), files };
  return packageZip(Buffer.from(JSON.stringify(doc)), [], K);
}
const serve = (bytes) => (_req, res) => res.writeHead(200, { "content-type": "application/zip", "content-length": bytes.length }).end(bytes);
const offer = (version, bytes, extra = {}) => ({ version, url: `https://plugins.example.com/photobox/${version}.zip`, sha256: sha(bytes), size: bytes.length, api: { min: 1, max: 1 }, changelog: `Notes for ${version}.`, ...extra });

async function call(w, method, path, { session = OWNER, body, raw } = {}) {
  const headers = { origin: w.url };
  if (session) headers.cookie = `__Host-plumblog_session=${session}`;
  if (body !== undefined) headers["content-type"] = "application/json";
  if (raw) headers["content-type"] = "application/zip";
  const res = await fetch(`${w.url}/api/v1${path}`, { method, headers, body: raw ?? (body === undefined ? undefined : JSON.stringify(withProof(path, body))) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}

let w, pub;
let day = 0;
let runs = 0;
const hits = [];
const routes = {};
before(async () => {
  const server = createServer((req, res) => {
    hits.push(req.url);
    const handler = routes[req.url.split("?")[0]];
    if (handler) handler(req, res);
    else res.writeHead(404).end("no");
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  pub = { close: () => new Promise((done) => (server.closeAllConnections(), server.close(done))) };
  w = await startWorker({ seedSql, vars: { PLUMBLOG_TEST_PACKAGE_BASE: `http://127.0.0.1:${server.address().port}` } });
  const made = await call(w, "POST", "/packages/zip", { raw: zip("1.0.0", ["a.example.com", "b.example.com"]) });
  assert.equal(made.status, 201, made.text);
  const on = await call(w, "PUT", "/packages/plugins/active", { body: { id: ID, version: "1.0.0" } });
  assert.equal(on.status, 200, on.text);
});
after(async () => {
  await Promise.all([w?.stop(), pub?.close()]);
});

/** Publishes `offers` and runs the next day's check. */
async function publish(...offers) {
  routes["/photobox/index.json"] = (_req, res) => res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({ id: ID, versions: offers }));
  await cron(w, DAILY + ++day * DAY);
  await subrequests(w, ++runs);
}
/** Serves `bytes` at the offer's address of `version` and publishes that offer. */
async function release(version, hosts) {
  const bytes = zip(version, hosts);
  routes[`/photobox/${version}.zip`] = serve(bytes);
  await publish(offer(version, bytes));
  return bytes;
}
const update = (extra = {}, opts = {}) => call(w, "POST", "/packages/update", { body: { kind: "plugin", id: ID, ...extra }, ...opts });
const statuses = (packages) => Object.fromEntries(packages.filter((p) => p.kind === "plugin").map((p) => [p.version, p.status]));
const docKeys = () => r2(w, (db) => db.prepare("SELECT key FROM _mf_objects WHERE key LIKE 'packages/plugin/%' ORDER BY key").all().map((r) => r.key), []);
/** What a refusal must leave alone: the rows, the pins, the site's plugins and content version, the stored documents. */
const state = () => ({
  rows: w.query("SELECT id, version, hash, status, signed, stopped FROM packages ORDER BY version").map((r) => ({ ...r })),
  pins: w.query("SELECT kind, id, public_key FROM package_keys").map((r) => ({ ...r })),
  site: { ...w.query("SELECT plugin_packages, content_version FROM site WHERE id = 1")[0] },
  docs: docKeys(),
});

/** Asks for the update with `extra` and expects `status` and `code`, with nothing changed. */
async function refused(status, code, extra, opts) {
  const before = state();
  const r = await update(extra, opts);
  assert.equal(r.status, status, r.text);
  assert.equal(r.json.error, code, r.text);
  assert.deepEqual(state(), before, `${code}: nothing written`);
  return r;
}

test("without a cached update: package.no_update, and nothing is fetched", async () => {
  const seen = hits.length;
  await refused(409, "package.no_update");
  assert.equal(hits.length, seen);
});

test("the daily check caches a plugin's offer under plugin:<id>, held to the plugin api", async () => {
  const bytes = zip("1.1.0", ["b.example.com", "a.example.com"]);
  routes["/photobox/1.1.0.zip"] = serve(bytes);
  // 2.0.0 fits only the theme api (2), not the plugin api (1): never offered to a plugin.
  await publish(offer("1.1.0", bytes), offer("2.0.0", bytes, { api: { min: 2, max: 2 } }));
  assert.ok(hits.includes("/photobox/index.json"), "the plugin's index was asked");
  const cache = JSON.parse(r2Body(w, r2Row(w, "_plumblog/package-updates/cache.json")));
  assert.equal(cache.packages[`plugin:${ID}`].from, "1.0.0");
  assert.equal(cache.packages[`plugin:${ID}`].update.version, "1.1.0");
  assert.equal(cache.packages[ID], undefined, "a plugin never takes a theme's bare-id key");
  const list = await call(w, "GET", "/packages");
  const v1 = list.json.packages.find((p) => p.kind === "plugin" && p.version === "1.0.0");
  assert.deepEqual(v1.update, { version: "1.1.0", size: bytes.length, changelog: "Notes for 1.1.0.", url: "https://plugins.example.com/photobox/1.1.0.zip", sha256: sha(bytes) });
});

test("a writer may not update a plugin: 403, nothing written", async () => {
  await refused(403, "auth.forbidden", {}, { session: WRITER });
});

test("accept_hosts that is not a list of hostnames is refused before anything is fetched", async () => {
  const seen = hits.length;
  for (const bad of ["c.example.com", [1], Array(33).fill("x.example.com")]) await refused(400, "input.invalid", { accept_hosts: bad });
  assert.equal(hits.length, seen);
});

test("an update with the same hosts installs with no question: active, the old version previous; the owner's stored options are untouched", async () => {
  // Options live under the plugin's name and key, not its version: set at 1.0.0, read back after the update.
  w.exec(`INSERT INTO extension_options (owner_kind, owner_id, key, value_json, updated_at) VALUES ('plugin', 'photobox', 'greeting', '"hello"', 12345)`);
  const options = () => w.query("SELECT owner_kind, owner_id, key, value_json, updated_at FROM extension_options ORDER BY key").map((r) => ({ ...r }));
  const before = options();
  assert.equal(before.length, 1);
  const r = await update();
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(options(), before, "the same rows, byte for byte, after the update");
  assert.deepEqual(statuses(r.json.packages), { "1.1.0": "active", "1.0.0": "previous" });
  assert.match(w.query("SELECT plugin_packages FROM site WHERE id = 1")[0].plugin_packages, /^test\/photobox@1\.1\.0#/);
  const log = w.query("SELECT detail FROM system_log WHERE kind = 'plugin.changed' ORDER BY id DESC LIMIT 1")[0];
  assert.match(String(log.detail), /update/);
});

test("an update that adds a host is refused with the added hosts; the zip is fetched once and nothing is stored", async () => {
  await release("1.2.0", ["a.example.com", "c.example.com", "b.example.com", "0.example.net"]);
  const r = await refused(409, "package.hosts_added");
  assert.deepEqual(r.json.hosts, ["0.example.net", "c.example.com"], "only the added hosts, sorted");
  assert.equal(hits.filter((h) => h === "/photobox/1.2.0.zip").length, 1, "one download for one request");
  assert.ok(!docKeys().some((k) => k.includes("/1.2.0-")), "no document of 1.2.0 stored");
});

test("accept_hosts naming another set than the added hosts is refused", async () => {
  for (const other of [[], ["c.example.com"], ["0.example.net", "c.example.com", "d.example.com"], ["0.example.net", "d.example.com"]]) {
    const r = await refused(409, "package.hosts_added", { accept_hosts: other });
    assert.deepEqual(r.json.hosts, ["0.example.net", "c.example.com"], JSON.stringify(other));
  }
});

test("the owner's yes with exactly the added hosts installs it and makes it active", async () => {
  const r = await update({ accept_hosts: ["c.example.com", "0.example.net"] });
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(statuses(r.json.packages), { "1.2.0": "active", "1.1.0": "previous", "1.0.0": "installed" });
  const v = r.json.packages.find((p) => p.version === "1.2.0");
  assert.deepEqual(v.hosts, ["a.example.com", "c.example.com", "b.example.com", "0.example.net"]);
});

test("an update that only removes hosts installs without a question", async () => {
  await release("1.3.0", ["a.example.com"]);
  const r = await update();
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(statuses(r.json.packages), { "1.3.0": "active", "1.2.0": "previous", "1.1.0": "installed", "1.0.0": "installed" });
});

test("a stopped plugin: hosts are compared with the newest installed version, and the update is never switched on", async () => {
  const off = await call(w, "PUT", "/packages/plugins/active", { body: { id: ID, off: true } });
  assert.equal(off.status, 200, off.text);
  await release("1.4.0", ["a.example.com", "e.example.com"]);
  const r = await refused(409, "package.hosts_added");
  assert.deepEqual(r.json.hosts, ["e.example.com"], "compared with 1.3.0, the version in place");
  const ok = await update({ accept_hosts: ["e.example.com"] });
  assert.equal(ok.status, 200, ok.text);
  const rows = statuses(ok.json.packages);
  assert.equal(rows["1.4.0"], "installed", "installed, not active");
  assert.ok(!Object.values(rows).includes("active"), "no version of it is active");
  assert.equal(w.query("SELECT plugin_packages FROM site WHERE id = 1")[0].plugin_packages, null);
});

test("anonymity mode: no plugin update is installed, and nothing is fetched", async () => {
  // Switching the stopped plugin to 1.4.0 by hand asks for e.example.com again (decision 2026-12-10-plugin-use-hosts).
  const asked = await call(w, "PUT", "/packages/plugins/active", { body: { id: ID, version: "1.4.0" } });
  assert.equal(asked.status, 409, asked.text);
  assert.deepEqual(asked.json.hosts, ["e.example.com"]);
  const on = await call(w, "PUT", "/packages/plugins/active", { body: { id: ID, version: "1.4.0", accept_hosts: ["e.example.com"] } });
  assert.equal(on.status, 200, on.text);
  await release("1.5.0", ["a.example.com"]);
  const anon = await call(w, "PUT", "/settings/anonymity", { body: { value: true } });
  assert.equal(anon.status, 204, anon.text);
  const seen = hits.length;
  await refused(409, "settings.anonymity_on");
  assert.equal(hits.length, seen, "the publisher saw nothing");
});
