// Switching a plugin version on by hand (`PUT /api/v1/packages/plugins/active`; decision
// 2026-12-10-plugin-use-hosts): a version that declares an outside host its baseline (the id's
// active version, else the stopped one) did not is refused (409 package.hosts_added, the added
// hosts in `hosts`) until `accept_hosts` names exactly those, and a refusal changes no row and no
// site value. A first activation, fewer or the same hosts, and the version already in use ask nothing.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";
import { minisignKey, packageZip } from "./package-zip.mjs";
import { r2, renameR2 } from "./r2.mjs";

const T = Date.now();
const sha = (b) => createHash("sha256").update(b).digest("hex");
const plb = () => `plb_${randomBytes(32).toString("base64url")}`;
const TOK = { owner: plb(), writer: plb() };
const KEY = minisignKey();

/** `PushedPlugin::hash_input`: lengths in bytes, paths in order. */
function hashOf(files) {
  const parts = [Buffer.from("plumblog-plugin 1\n")];
  for (const p of Object.keys(files).sort()) {
    const t = Buffer.from(files[p]);
    parts.push(Buffer.from(`f ${Buffer.byteLength(p)} ${p} ${t.length}\n`), t, Buffer.from("\n"));
  }
  return sha(Buffer.concat(parts));
}

/** Plugin `id` at `version` declaring `hosts`, signed by KEY. */
function zip(id, version, hosts, server) {
  const name = id.split("/")[1];
  const m = { name, id, version, api: { min: 1, max: 1 }, slots: ["body_end"], capabilities: { hosts } };
  const files = { "plugin.toml.json": JSON.stringify(m), "partials/body_end.html": `<p class="pkg-mark">${version}</p>` };
  if (server) {
    m.server = { entry: "server/jobs.mjs", api: { min: 1, max: 1 }, events: ["daily"], ...server };
    Object.assign(files, { "plugin.toml.json": JSON.stringify(m), "server/jobs.mjs": `export default {}; // ${version}\n` });
  }
  const doc = { kind: "plugin", id, api: 2, name, version, hash: hashOf(files), files };
  return packageZip(Buffer.from(JSON.stringify(doc)), [], KEY);
}

const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
    (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}), (2, 'will', 'will', 'Will', 'writer', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
    (1, 'boss', '${sha(TOK.owner)}', 'owner', ${T}, NULL, NULL), (2, 'pen', '${sha(TOK.writer)}', 'writer', ${T}, NULL, NULL);`,
].join("\n");

let w;
before(async () => {
  w = await startWorker({ seedSql });
});
after(async () => {
  await w?.stop();
});

async function call(method, path, { body, raw, token = TOK.owner } = {}) {
  const headers = { authorization: `Bearer ${token}` };
  if (body !== undefined) headers["content-type"] = "application/json";
  if (raw !== undefined) headers["content-type"] = "application/octet-stream";
  const res = await fetch(`${w.url}/api/v1${path}`, { method, headers, body: raw ?? (body === undefined ? undefined : JSON.stringify(body)) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}
async function install(id, version, hosts, server) {
  const r = await call("POST", "/packages/zip", { raw: zip(id, version, hosts, server) });
  assert.equal(r.status, 201, r.text);
}
const use = (id, version, extra = {}, token) => call("PUT", "/packages/plugins/active", { body: { id, version, ...extra }, token });
const off = (id) => call("PUT", "/packages/plugins/active", { body: { id, off: true } });
/** What a refusal must leave alone: every package row and the site's plugins and content version. */
const state = () => ({
  rows: w.query("SELECT kind, id, version, status, stopped FROM packages ORDER BY id, version").map((r) => ({ ...r })),
  site: { ...w.query("SELECT plugin_packages, content_version FROM site WHERE id = 1")[0] },
});
const statuses = (id) => Object.fromEntries(w.query(`SELECT version, status, stopped FROM packages WHERE id = '${id}'`).map((r) => [r.version, r.status + (r.stopped ? "+stopped" : "")]));

async function ok(r) {
  assert.equal(r.status, 200, r.text);
  return r;
}
/** Activates with `extra` and expects 409 package.hosts_added naming `hosts`, with nothing changed. */
async function asks(id, version, hosts, extra) {
  const before = state();
  const r = await use(id, version, extra);
  assert.equal(r.status, 409, r.text);
  assert.equal(r.json.error, "package.hosts_added", r.text);
  assert.deepEqual(r.json.hosts, hosts, r.text);
  assert.deepEqual(state(), before, "a refused switch changes nothing");
}

test("first activation with hosts asks nothing; a version adding hosts asks until accept_hosts is exactly them", async () => {
  const ID = "test/gallery";
  await install(ID, "1.0.0", ["a.example.com"]);
  await install(ID, "1.1.0", ["c.example.com", "a.example.com", "b.example.com"]);
  await ok(await use(ID, "1.0.0"));
  await asks(ID, "1.1.0", ["b.example.com", "c.example.com"]);
  for (const wrong of [[], ["b.example.com"], ["b.example.com", "c.example.com", "d.example.com"], ["B.example.com", "c.example.com"], ["a.example.com", "c.example.com"]]) {
    await asks(ID, "1.1.0", ["b.example.com", "c.example.com"], { accept_hosts: wrong });
  }
  // Order and repeats aside, exactly the added set.
  const r = await ok(await use(ID, "1.1.0", { accept_hosts: ["c.example.com", "b.example.com", "c.example.com"] }));
  assert.deepEqual(statuses(ID), { "1.0.0": "previous", "1.1.0": "active" });
  assert.match(w.query("SELECT plugin_packages p FROM site WHERE id = 1")[0].p, /test\/gallery@1\.1\.0/);
  assert.ok(r.json.packages.some((p) => p.id === ID && p.version === "1.1.0" && p.status === "active"));
  // The version in use, asked again: its own baseline, no question.
  await ok(await use(ID, "1.1.0"));
  // Back to fewer hosts: removed hosts need no question.
  await ok(await use(ID, "1.0.0"));
  assert.deepEqual(statuses(ID), { "1.0.0": "active", "1.1.0": "previous" });
});

test("roll back to an older version declaring more hosts than the active one asks; the same hosts do not", async () => {
  const ID = "test/maps";
  await install(ID, "1.0.0", ["tiles.example.com", "geo.example.com"]);
  await install(ID, "1.1.0", ["tiles.example.com"]);
  await install(ID, "1.2.0", ["tiles.example.com"]);
  await ok(await use(ID, "1.0.0"));
  await ok(await use(ID, "1.1.0"));
  await ok(await use(ID, "1.2.0"));
  await ok(await use(ID, "1.1.0"));
  assert.deepEqual(statuses(ID), { "1.0.0": "installed", "1.1.0": "active", "1.2.0": "previous" });
  await asks(ID, "1.0.0", ["geo.example.com"]);
  await ok(await use(ID, "1.0.0", { accept_hosts: ["geo.example.com"] }));
  assert.deepEqual(statuses(ID), { "1.0.0": "active", "1.1.0": "previous", "1.2.0": "installed" });
});

test("a stopped plugin: Use again asks nothing; another version is weighed against the stopped one", async () => {
  const ID = "test/counter";
  await install(ID, "1.0.0", ["s.example.com"]);
  await install(ID, "1.1.0", ["s.example.com", "t.example.com"]);
  await install(ID, "1.2.0", ["s.example.com"]);
  await ok(await use(ID, "1.0.0"));
  await ok(await off(ID));
  assert.deepEqual(statuses(ID), { "1.0.0": "installed+stopped", "1.1.0": "installed", "1.2.0": "installed" });
  await asks(ID, "1.1.0", ["t.example.com"]);
  await ok(await use(ID, "1.0.0"));
  await ok(await off(ID));
  await ok(await use(ID, "1.2.0"));
  assert.deepEqual(statuses(ID), { "1.0.0": "previous", "1.1.0": "installed", "1.2.0": "active" });
});

test("with only a previous version (no active, none stopped), that one is the baseline", async () => {
  const ID = "test/share";
  await install(ID, "1.0.0", ["p.example.com"]);
  await install(ID, "1.1.0", ["p.example.com"]);
  await install(ID, "1.2.0", ["p.example.com", "q.example.com"]);
  await install(ID, "1.3.0", ["p.example.com"]);
  await ok(await use(ID, "1.0.0"));
  await ok(await use(ID, "1.1.0"));
  // A state no route leaves (a restore could): 1.0.0 previous, nothing active or stopped.
  w.exec(`UPDATE packages SET status = 'installed' WHERE id = '${ID}' AND version = '1.1.0'`);
  assert.deepEqual(statuses(ID), { "1.0.0": "previous", "1.1.0": "installed", "1.2.0": "installed", "1.3.0": "installed" });
  await asks(ID, "1.2.0", ["q.example.com"]);
  await ok(await use(ID, "1.3.0"));
  assert.equal(statuses(ID)["1.3.0"], "active");
});

test("a target whose stored document cannot be read is refused as package.invalid (document), nothing changed", async () => {
  const ID = "test/broken";
  await install(ID, "1.0.0", ["k.example.com"]);
  await ok(await use(ID, "1.0.0"));
  // Installed after the last list, so no read of its hosts is cached; then its document goes missing.
  await install(ID, "1.1.0", ["k.example.com"]);
  const key = r2(w, (db) => db.prepare("SELECT key FROM _mf_objects WHERE key LIKE ?").get(`packages/plugin/${ID}/1.1.0-%.json`)?.key);
  assert.ok(key, "the 1.1.0 document is stored");
  renameR2(w, key, `gone/${key}`);
  const before = state();
  const r = await use(ID, "1.1.0", { accept_hosts: ["k.example.com"] });
  assert.equal(r.status, 400, r.text);
  assert.equal(r.json.error, "package.invalid", r.text);
  assert.equal(r.json.reason, "document", r.text);
  assert.deepEqual(state(), before, "nothing changed");
  renameR2(w, `gone/${key}`, key);
});

test("a version whose background part connects or reads more asks until both lists are exactly the added ones", async () => {
  const ID = "test/mailer";
  await install(ID, "1.0.0", ["a.example.com"]);
  await install(ID, "1.1.0", ["a.example.com"], { hosts: ["api.example.com", "a.example.com"], permissions: ["posts.read"] });
  await install(ID, "1.2.0", ["a.example.com"], { hosts: ["api.example.com"], permissions: ["posts.read", "comments.read"] });
  await ok(await use(ID, "1.0.0"));
  const before = state();
  for (const extra of [{}, { accept_hosts: ["api.example.com"] }, { accept_permissions: ["posts.read"] }, { accept_hosts: ["api.example.com"], accept_permissions: ["comments.read"] }]) {
    const r = await use(ID, "1.1.0", extra);
    assert.equal(r.json?.error, "package.hosts_added", r.text);
    assert.deepEqual([r.json.hosts, r.json.permissions_added], [["api.example.com"], ["posts.read"]], r.text);
  }
  assert.deepEqual(state(), before);
  await ok(await use(ID, "1.1.0", { accept_hosts: ["api.example.com"], accept_permissions: ["posts.read"] }));
  // A permission alone is asked too.
  const r = await use(ID, "1.2.0");
  assert.deepEqual([r.json.hosts, r.json.permissions_added], [[], ["comments.read"]], r.text);
  await ok(await use(ID, "1.2.0", { accept_permissions: ["comments.read"] }));
});

test("accept_hosts that is not a list of hostnames is refused; a writer is refused whatever it sends", async () => {
  const ID = "test/fonts";
  await install(ID, "1.0.0", []);
  await install(ID, "1.1.0", ["fonts.example.net"]);
  await ok(await use(ID, "1.0.0"));
  const before = state();
  for (const bad of ["fonts.example.net", [1], [""], Array(33).fill("x.example.com")]) {
    const r = await use(ID, "1.1.0", { accept_hosts: bad });
    assert.equal(r.status, 400, r.text);
    assert.equal(r.json.error, "input.invalid", r.text);
  }
  assert.equal((await use(ID, "1.1.0", { accept_permissions: "posts.read" })).json?.error, "input.invalid");
  const r = await use(ID, "1.1.0", { accept_hosts: ["fonts.example.net"] }, TOK.writer);
  assert.equal(r.status, 403, r.text);
  assert.deepEqual(state(), before, "nothing changed");
});
