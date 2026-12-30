// Per-package automatic updates (docs/decisions/2026-12-11-package-auto-update.md), through the real Worker: with the
// owner's switch on for a package (setting `package_auto_update`), the run after the daily check (03:20 UTC) installs
// a PATCH of the version in place when the author key is the pinned one and it adds no outside host, through the same
// path as the Update button (smoke render and switch back included). Everything else stays a manual update and
// leaves the site as it was: a minor bump, a new host, another signer, an update server that is down. Every attempt
// is one system log line with `via` = `auto`.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { createServer } from "node:http";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";
import { themeDoc } from "./package-theme.mjs";
import { minisignKey, packageZip } from "./package-zip.mjs";
import { DAILY, assertWithinBudget, cron, jobRuns, subrequests } from "./subreq.mjs";

const DAY = 86_400_000;
const AUTO_AFTER_DAILY = 8 * 60_000; // 03:12 -> 03:20, the automatic updates' slot
const T = Date.now();
const PAPER = "test/paper";
const BOX = "test/photobox";
const PAPER_INDEX = "https://themes.example.com/paper/index.json";
const BOX_INDEX = "https://plugins.example.com/photobox/index.json";
const sha = (b) => createHash("sha256").update(b).digest("hex");
const OWNER = randomBytes(32).toString("base64url");
const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(OWNER)}', 1, ${T}, ${T + DAY});`,
  `INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
    VALUES ('post', 0, 'en', 'real-post', 'published', ${T - 1000}, 1, 'Real post', 'x', '<p>x</p>', ${T}, ${T});`,
  "UPDATE posts SET translation_group = id WHERE slug = 'real-post';",
].join("\n");

const K = minisignKey();
const OTHER = minisignKey();
const paperZip = (version, { key = K, alter } = {}) => packageZip(Buffer.from(JSON.stringify(themeDoc(version, { updateUrl: PAPER_INDEX, alter }))), [], key);
/** A post template that fails on a real post only (as package-update-revert.test.mjs). */
const brokenPost = (f) => {
  f["templates/post.html"] = f["templates/post.html"].replace("<h1>{{ post.title }}</h1>", "<h1>{{ post.nope.deeper }}</h1>");
};
function hashOf(files) {
  const parts = [Buffer.from("plumblog-plugin 1\n")];
  for (const p of Object.keys(files).sort()) {
    const t = Buffer.from(files[p]);
    parts.push(Buffer.from(`f ${Buffer.byteLength(p)} ${p} ${t.length}\n`), t, Buffer.from("\n"));
  }
  return sha(Buffer.concat(parts));
}
const boxZip = (version, hosts, server) => {
  const m = { name: "photobox", id: BOX, version, api: { min: 1, max: 1 }, slots: ["body_end"], update_url: BOX_INDEX, capabilities: { hosts } };
  const files = { "plugin.toml.json": JSON.stringify(m), "partials/body_end.html": `<p class="pkg-mark">${version}</p>` };
  if (server) {
    m.server = { entry: "server/jobs.mjs", api: { min: 1, max: 1 }, events: ["daily"], ...server };
    Object.assign(files, { "plugin.toml.json": JSON.stringify(m), "server/jobs.mjs": `export default {}; // ${version}\n` });
  }
  return packageZip(Buffer.from(JSON.stringify({ kind: "plugin", id: BOX, api: 2, name: "photobox", version, hash: hashOf(files), files })), [], K);
};
const offer = (base, version, bytes, api) => ({ version, url: `${base}/${version}.zip`, sha256: sha(bytes), size: bytes.length, api, changelog: "" });

async function call(w, method, path, body) {
  const headers = { origin: w.url, cookie: `__Host-plumblog_session=${OWNER}` };
  if (body !== undefined) headers["content-type"] = Buffer.isBuffer(body) ? "application/zip" : "application/json";
  const res = await fetch(`${w.url}/api/v1${path}`, { method, headers, body: Buffer.isBuffer(body) ? body : body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}

let w, pub, day = 0, runs = 0;
const routes = {};
before(async () => {
  pub = createServer((req, res) => (routes[req.url.split("?")[0]] ?? ((_q, r) => r.writeHead(404).end("no")))(req, res));
  await new Promise((ok) => pub.listen(0, "127.0.0.1", ok));
  w = await startWorker({ seedSql, vars: { PLUMBLOG_TEST_PACKAGE_BASE: `http://127.0.0.1:${pub.address().port}` } });
  for (const [path, body] of [
    ["/packages/zip", paperZip("1.0.0")],
    ["/packages/zip", boxZip("1.0.0", ["a.example.com"])],
  ]) assert.equal((await call(w, "POST", path, body)).status, 201);
  assert.equal((await call(w, "PUT", "/packages/themes/active", { id: PAPER, version: "1.0.0" })).status, 200);
  assert.equal((await call(w, "PUT", "/packages/plugins/active", { id: BOX, version: "1.0.0" })).status, 200);
});
after(async () => {
  await w?.stop();
  await new Promise((done) => (pub.closeAllConnections(), pub.close(done)));
});

const serve = (bytes) => (_req, res) => res.writeHead(200, { "content-type": "application/zip", "content-length": bytes.length }).end(bytes);
const down = (req) => req.socket.destroy();
/** Publishes an index with one offer for `id` and serves (or, `serveZip: false`, drops the connection of) its zip. */
function publishIndex(id, host, version, bytes, api, serveZip) {
  const name = id.split("/")[1];
  const base = `https://${host}.example.com/${name}`;
  routes[`/${name}/index.json`] = (_r, res) => res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({ id, versions: [offer(base, version, bytes, api)] }));
  routes[`/${name}/${version}.zip`] = serveZip ? serve(bytes) : down;
}
/**
 * A new day: publishes `paper` (a version, or `{version, options}` for paperZip) and/or `box` (`{version, hosts}`),
 * then runs the day's check, so the cache offers them.
 */
async function release({ paper, box, serveZip = true }) {
  day++;
  if (paper) {
    const { version, options } = typeof paper === "string" ? { version: paper } : paper;
    publishIndex(PAPER, "themes", version, paperZip(version, options), { min: 1, max: 9 }, serveZip);
  }
  if (box) publishIndex(BOX, "plugins", box.version, boxZip(box.version, box.hosts, box.server), { min: 1, max: 1 }, serveZip);
  await cron(w, DAILY + day * DAY);
  await subrequests(w, ++runs);
}
/** The automatic updates' run of the day just published. */
async function auto() {
  await cron(w, DAILY + day * DAY + AUTO_AFTER_DAILY);
  await subrequests(w, ++runs);
}
const rows = () => Object.fromEntries(w.query("SELECT kind, version, status FROM packages ORDER BY kind, version").map((r) => [`${r.kind} ${r.version}`, r.status]));
const site = () => ({ ...w.query("SELECT theme_package, plugin_packages, content_version FROM site WHERE id = 1")[0] });
const autoLogs = () => w.query("SELECT kind, detail, error_code FROM system_log WHERE detail LIKE '%action\tauto_update%' ORDER BY id").map((r) => ({ ...r }));
const turnOn = (...entries) => call(w, "PUT", "/settings/package_auto_update", { value: entries });
/** A refusal leaves the packages, the pins and the site row as they were. */
// (content_version is left out: the daily run itself rolls it over.)
const state = () => ({ rows: w.query("SELECT id, version, hash, status FROM packages ORDER BY id, version").map((r) => ({ ...r })), pins: w.query("SELECT kind, id, public_key FROM package_keys").map((r) => ({ ...r })), site: (({ theme_package, plugin_packages }) => ({ theme_package, plugin_packages }))(site()) });

test("the switch is a list of known packages: bad values are refused, a good one shows on the list rows", async () => {
  for (const bad of [true, ["nokind"], ["theme:Bad Id"], [1], "theme:a/b"]) {
    const r = await call(w, "PUT", "/settings/package_auto_update", { value: bad });
    assert.equal(r.status, 400, `${JSON.stringify(bad)}: ${r.text}`);
  }
  assert.equal((await call(w, "GET", "/packages")).json.packages.some((p) => p.auto_update), false);
  assert.equal((await turnOn(`theme:${PAPER}`)).status, 204);
  const list = (await call(w, "GET", "/packages")).json.packages;
  assert.deepEqual(list.filter((p) => p.auto_update).map((p) => `${p.kind}:${p.id}`), [`theme:${PAPER}`]);
  assert.equal((await turnOn()).status, 204, "an empty list is off for all");
});

test("switch off (the default): a patch is cached and left for the Update button", async () => {
  const before = state();
  await release({ paper: "1.0.1" });
  await auto();
  assert.deepEqual(state(), before);
  assert.deepEqual(autoLogs(), []);
});

test("switch on: the next run installs the patch, logged with via=auto, the old version kept as previous", async () => {
  assert.equal((await turnOn(`theme:${PAPER}`)).status, 204);
  await auto();
  assert.deepEqual(rows(), { "plugin 1.0.0": "active", "theme 1.0.0": "previous", "theme 1.0.1": "active" });
  assert.match(site().theme_package, /^test\/paper@1\.0\.1#/);
  const logs = autoLogs();
  assert.equal(logs.length, 1);
  assert.equal(logs[0].kind, "theme.changed");
  assert.equal(logs[0].error_code, null);
  assert.match(String(logs[0].detail), /via\tauto/);
  assert.match(String(logs[0].detail), /1\.0\.0 -> 1\.0\.1, installed/);
  // The update's own theme.changed line says it was the Worker, not a click.
  assert.ok(w.query("SELECT detail FROM system_log WHERE kind = 'theme.changed'").some((r) => /action\tupdate/.test(r.detail) && /via\tauto/.test(r.detail)));
  assert.equal((await call(w, "GET", "/packages")).json.packages.find((p) => p.version === "1.0.1").auto_update, true);
});

test("a minor bump is never automatic: nothing fetched, nothing changed, nothing logged", async () => {
  await release({ paper: "1.1.0" });
  const before = state();
  const logs = autoLogs().length;
  routes["/paper/1.1.0.zip"] = () => assert.fail("the zip of a minor update must not be fetched");
  await auto();
  assert.deepEqual(state(), before);
  assert.equal(autoLogs().length, logs);
});

test("a patch signed by another key is refused (package.key_changed), nothing changed, one warning", async () => {
  await release({ paper: { version: "1.0.2", options: { key: OTHER } } });
  const before = state();
  await auto();
  assert.deepEqual(state(), before);
  const last = autoLogs().at(-1);
  assert.equal(last.error_code, "package.key_changed");
  assert.match(String(last.detail), /auto_update_refused/);
});

test("an update server that is down leaves the site alone (package.download_failed), logged", async () => {
  await release({ paper: "1.0.3", serveZip: false });
  const before = state();
  await auto();
  assert.deepEqual(state(), before);
  assert.equal(autoLogs().at(-1).error_code, "package.download_failed");
});

test("a patch that cannot render the site is switched back by itself and says so", async () => {
  await release({ paper: { version: "1.0.4", options: { alter: brokenPost } } });
  await auto();
  assert.match(site().theme_package, /^test\/paper@1\.0\.1#/, "the version in place before is active again");
  assert.equal(rows()["theme 1.0.4"], "installed", "the broken one is plain installed, not a rollback target");
  const last = autoLogs().at(-1);
  assert.equal(last.error_code, null);
  assert.match(String(last.detail), /1\.0\.1 -> 1\.0\.4, reverted/);
  assert.ok(w.query("SELECT kind FROM system_log WHERE kind = 'theme.update_reverted'").length >= 1);
  // The next day's run must not put the rolled-back version live again: only a click does.
  const settled = { state: state(), logs: autoLogs().length, reverts: w.query("SELECT id FROM system_log WHERE kind = 'theme.update_reverted'").length };
  const version = site().content_version;
  day++;
  await auto();
  assert.deepEqual(state(), settled.state);
  assert.equal(autoLogs().length, settled.logs, "no new log line");
  assert.equal(w.query("SELECT id FROM system_log WHERE kind = 'theme.update_reverted'").length, settled.reverts, "no second revert");
  assert.equal(site().content_version, version, "no cache flush");
});

test("a package uninstalled with its switch still on is left alone, not refused every day", async () => {
  assert.equal((await turnOn(`theme:${PAPER}`, "theme:test/ghost")).status, 204);
  const before = autoLogs().length;
  day++;
  await auto();
  assert.equal(autoLogs().length, before);
  assert.equal(w.query("SELECT id FROM system_log WHERE detail LIKE '%ghost%' AND error_code IS NOT NULL").length, 0);
});

test("a plugin patch that adds an outside host is refused (package.hosts_added); one that adds none installs", async () => {
  assert.equal((await turnOn(`plugin:${BOX}`)).status, 204);
  await release({ box: { version: "1.0.1", hosts: ["a.example.com", "evil.example.com"] } });
  const before = state();
  await auto();
  assert.deepEqual(state(), before);
  assert.equal(autoLogs().at(-1).error_code, "package.hosts_added");
  await release({ box: { version: "1.0.2", hosts: ["a.example.com"] } });
  await auto();
  assert.equal(rows()["plugin 1.0.2"], "active");
  assert.equal(rows()["plugin 1.0.0"], "previous");
  assert.equal(autoLogs().at(-1).kind, "plugin.changed");
});

test("a patch that adds a background host or permission waits for the owner, who can then accept it", async () => {
  const boxRow = async (version) => (await call(w, "GET", "/packages")).json.packages.find((p) => p.id === BOX && p.version === version);
  await release({ box: { version: "1.0.3", hosts: ["a.example.com"], server: { hosts: ["api.example.com"], permissions: ["posts.read"] } } });
  const before = state();
  await auto();
  assert.deepEqual(state(), before);
  assert.equal(autoLogs().at(-1).error_code, "package.hosts_added");
  assert.equal((await boxRow("1.0.2")).update.held, true);
  const stored = () => w.query("SELECT value_json, updated_at FROM settings WHERE key = 'package_update_held'")[0];
  const first = { ...stored() };
  assert.equal(first.value_json, `["plugin:${BOX}@1.0.3"]`);
  day++;
  await auto();
  assert.deepEqual({ ...stored() }, first, "the same refusal again writes nothing");
  assert.ok(!("package_update_held" in (await call(w, "GET", "/settings")).json.settings), "the list of held updates is not a setting");

  const body = { kind: "plugin", id: BOX };
  let r = await call(w, "POST", "/packages/update", body);
  assert.equal(r.json.error, "package.hosts_added", r.text);
  assert.deepEqual([r.json.hosts, r.json.permissions_added], [["api.example.com"], ["posts.read"]]);
  r = await call(w, "POST", "/packages/update", { ...body, accept_hosts: ["api.example.com"] });
  assert.equal(r.json.error, "package.hosts_added", "hosts alone do not accept the permission");
  r = await call(w, "POST", "/packages/update", { ...body, accept_hosts: ["api.example.com"], accept_permissions: ["posts.read"] });
  assert.equal(r.status, 200, r.text);
  assert.equal(rows()["plugin 1.0.3"], "active");
  assert.equal((await boxRow("1.0.3")).update, undefined);
});

test("the run's subrequests stay inside its budget", () => {
  assertWithinBudget(jobRuns(w, "package_updates.auto"), "package_updates.auto");
});
