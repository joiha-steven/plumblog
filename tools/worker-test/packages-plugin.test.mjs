// Plugins installed into R2 and activated without a deploy (issue #456 step D part 2;
// docs/decisions/2026-12-09-plugin-install.md): a plugin zip installs through the shared zip
// route, `PUT /api/v1/packages/plugins/active` makes a version active (or none), several plugins
// are active at once (migration 0038), a version rolls back in one call, a broken plugin leaves
// pages at 200 without it, and only the owner may do any of it.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";
import { minisignKey, packageZip } from "./package-zip.mjs";
import { r2 } from "./r2.mjs";

const T = Date.now();
const sha = (b) => createHash("sha256").update(b).digest("hex");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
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

/** A plugin `id` (`author/name`) at `version` whose body_end partial says `mark`. */
function pluginDoc(id, version, mark, { manifest = {}, partial = `<p class="pkg-mark">${mark}</p>` } = {}) {
  const name = id.split("/")[1];
  const m = { name, id, version, api: { min: 1, max: 1 }, slots: ["body_end"], ...manifest };
  const files = { "plugin.toml.json": JSON.stringify(m), "partials/body_end.html": partial };
  return { kind: "plugin", id, api: 2, name, version, hash: hashOf(files), files };
}

const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
    (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}), (2, 'will', 'will', 'Will', 'writer', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
    (1, 'boss', ${sq(sha(TOK.owner))}, 'owner', ${T}, NULL, NULL), (2, 'pen', ${sq(sha(TOK.writer))}, 'writer', ${T}, NULL, NULL);`,
].join("\n");

let w;
before(async () => {
  w = await startWorker({ seedSql });
});
after(async () => {
  await w?.stop();
});

async function call(method, path, { body, raw, token = TOK.owner } = {}) {
  const headers = {};
  if (token) headers.authorization = `Bearer ${token}`;
  else headers.origin = w.url;
  if (body !== undefined) headers["content-type"] = "application/json";
  if (raw !== undefined) headers["content-type"] = "application/octet-stream";
  const res = await fetch(`${w.url}/api/v1${path}`, { method, headers, body: raw ?? (body === undefined ? undefined : JSON.stringify(body)) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}
const zip = (doc, key = KEY) => packageZip(Buffer.from(JSON.stringify(doc)), [], key);
const post = (doc, { key, token } = {}) => call("POST", "/packages/zip", { raw: zip(doc, key), token });
const use = (body, token) => call("PUT", "/packages/plugins/active", { body, token });
const site = () => w.query("SELECT content_version cv, plugin_packages pp FROM site WHERE id = 1")[0];
const statuses = () => Object.fromEntries(w.query("SELECT id || '@' || version v, status FROM packages WHERE kind = 'plugin' ORDER BY id, version").map((r) => [r.v, r.status]));
const ref = (d) => `${d.id}@${d.version}#${d.hash.slice(0, 16)}`;
const page = async () => {
  const res = await fetch(`${w.url}/`);
  return { status: res.status, html: await res.text() };
};
const marks = (html) => [...html.matchAll(/<p class="pkg-mark">([^<]*)<\/p>/g)].map((m) => m[1]);

const V1 = pluginDoc("test/badge", "1.0.0", "badge one");
const V2 = pluginDoc("test/badge", "2.0.0", "badge two");
const CLOCK = pluginDoc("test/clock", "1.0.0", "clock");

// version-moves: PackagePluginActivate
test("install v1, use it, use v2, roll back to v1, stop using it: rows, site value and pages move together", async () => {
  const made = await post(V1);
  assert.equal(made.status, 201, made.text);
  assert.deepEqual([made.json.kind, made.json.id, made.json.version, made.json.status, made.json.signed], ["plugin", "test/badge", "1.0.0", "installed", true]);
  assert.deepEqual([made.json.hosts, made.json.slots], [[], ["body_end"]]);
  assert.deepEqual(w.query("SELECT kind, id FROM package_keys").map((r) => ({ ...r })), [{ kind: "plugin", id: "test/badge" }]);
  // Not active yet: the site does not know the plugin, so its switch cannot turn it on.
  assert.equal((await call("PUT", "/plugins/badge", { body: { enabled: true } })).status, 404);
  assert.deepEqual(marks((await page()).html), [], "installing does not activate");

  let before = site();
  const on = await use({ id: "test/badge", version: "1.0.0" });
  assert.equal(on.status, 200, on.text);
  assert.ok(on.json.packages.some((p) => p.kind === "plugin" && p.status === "active"));
  assert.deepEqual(site(), { cv: before.cv + 1, pp: ref(V1) });
  assert.deepEqual(marks((await page()).html), [], "active is not enabled");
  // The plugin list says which one came as a package, for the question asked when it is switched on.
  const uploaded = (await call("GET", "/plugins")).json.plugins.filter((p) => p.uploaded).map((p) => p.name);
  assert.deepEqual(uploaded, ["badge"]);
  assert.equal((await call("PUT", "/plugins/badge", { body: { enabled: true } })).status, 204, "the switch is the plugin's name");
  assert.deepEqual(marks((await page()).html), ["badge one"]);

  assert.equal((await post(V2)).status, 201);
  assert.equal((await use({ id: "test/badge", version: "2.0.0" })).status, 200);
  assert.deepEqual(statuses(), { "test/badge@1.0.0": "previous", "test/badge@2.0.0": "active" });
  assert.deepEqual(marks((await page()).html), ["badge two"]);

  // A second plugin is active beside it (0033's index allowed one active row per kind).
  assert.equal((await post(CLOCK)).status, 201);
  const both = await use({ id: "test/clock", version: "1.0.0" });
  assert.equal(both.status, 200, both.text);
  assert.equal((await call("PUT", "/plugins/clock", { body: { enabled: true } })).status, 204);
  assert.equal(site().pp, `${ref(V2)},${ref(CLOCK)}`, "sorted by id");
  assert.deepEqual(marks((await page()).html).sort(), ["badge two", "clock"]);

  // Rollback: activate the previous version.
  assert.equal((await use({ id: "test/badge", version: "1.0.0" })).status, 200);
  assert.deepEqual(statuses(), { "test/badge@1.0.0": "active", "test/badge@2.0.0": "previous", "test/clock@1.0.0": "active" });
  assert.deepEqual(marks((await page()).html).sort(), ["badge one", "clock"]);

  // The same call again changes nothing, the content version included.
  before = site();
  assert.equal((await use({ id: "test/badge", version: "1.0.0" })).status, 200);
  assert.deepEqual(site(), before);

  const stop = await use({ id: "test/clock", off: true });
  assert.equal(stop.status, 200);
  const listed = (body) => body.packages.filter((p) => p.kind === "plugin").map((p) => [`${p.id}@${p.version}`, p.status, p.stopped ?? false]);
  // The list says which row a stop left, so the admin offers it as Use again; others carry no flag.
  assert.deepEqual(listed(stop.json), [["test/badge@2.0.0", "previous", false], ["test/badge@1.0.0", "active", false], ["test/clock@1.0.0", "installed", true]]);
  // Stopped, not previous: it has no older version to roll back to (0040).
  assert.deepEqual(w.query("SELECT status, stopped FROM packages WHERE id = 'test/clock'").map((r) => ({ ...r })), [{ status: "installed", stopped: 1 }]);
  assert.deepEqual(site().pp, ref(V1));
  assert.deepEqual(marks((await page()).html), ["badge one"]);
});

test("the same set of three active plugins activated again: content version and site value stay put", async () => {
  const DIAL = pluginDoc("test/dial", "1.0.0", "dial");
  assert.equal((await post(DIAL)).status, 201);
  // Activated out of id order, so the value cannot follow the order of the calls.
  for (const [id, version] of [["test/dial", "1.0.0"], ["test/clock", "1.0.0"], ["test/badge", "1.0.0"]]) {
    assert.equal((await use({ id, version })).status, 200);
  }
  const set = site();
  assert.equal(set.pp, [V1, CLOCK, DIAL].map(ref).join(","), "sorted by id");
  for (const [id, version] of [["test/clock", "1.0.0"], ["test/badge", "1.0.0"], ["test/dial", "1.0.0"]]) {
    assert.equal((await use({ id, version })).status, 200);
    assert.deepEqual(site(), set, `${id} again`);
  }
  // Back to the state the next tests expect: only test/badge 1.0.0 active.
  assert.equal((await use({ id: "test/clock", off: true })).status, 200);
  assert.equal((await use({ id: "test/dial", off: true })).status, 200);
  assert.equal(site().pp, ref(V1));
});

test("stop, then use a version: the version that last ran becomes the roll-back target", async () => {
  const G = ["1.0.0", "1.1.0", "1.2.0"].map((v, i) => pluginDoc("test/gauge", v, `gauge ${i}`));
  for (const d of G) assert.equal((await post(d)).status, 201);
  const gauge = () => Object.fromEntries(w.query("SELECT version v, status, stopped FROM packages WHERE id = 'test/gauge' ORDER BY version").map((r) => [r.v, r.stopped ? `${r.status}, stopped` : r.status]));
  // `rows`: 1.0.0, 1.1.0, 1.2.0 in order; `moved`: whether the content version moves.
  const step = async (body, rows, moved, label) => {
    const before = site();
    const r = await use(body);
    assert.equal(r.status, 200, `${label}: ${r.text}`);
    assert.deepEqual(gauge(), Object.fromEntries(rows.map((st, i) => [G[i].version, st])), label);
    assert.equal(site().cv, before.cv + (moved ? 1 : 0), `${label}: content version`);
    // 0040 and 0038: at most one stopped, one active and one previous row per id.
    assert.deepEqual(w.query("SELECT id FROM packages WHERE stopped = 1 GROUP BY kind, id HAVING count(*) > 1"), [], label);
    assert.deepEqual(w.query("SELECT id FROM packages WHERE kind = 'plugin' AND status <> 'installed' GROUP BY id, status HAVING count(*) > 1"), [], label);
  };
  const on = (version) => ({ id: "test/gauge", version });
  const OFF = { id: "test/gauge", off: true };
  const shown = async () => marks((await page()).html).filter((m) => m.startsWith("gauge"));

  await step(on("1.0.0"), ["active", "installed", "installed"], true, "use 1.0.0");
  assert.equal((await call("PUT", "/plugins/gauge", { body: { enabled: true } })).status, 204);
  await step(on("1.1.0"), ["previous", "active", "installed"], true, "use 1.1.0");
  assert.deepEqual(await shown(), ["gauge 1"]);

  // Stop, then the same version again: both rows as they were.
  await step(OFF, ["previous", "installed, stopped", "installed"], true, "stop");
  assert.deepEqual(await shown(), [], "stopped: not on the page");
  assert.ok(!site().pp?.includes("test/gauge"));
  await step(OFF, ["previous", "installed, stopped", "installed"], false, "a repeat stop changes nothing");
  await step(on("1.1.0"), ["previous", "active", "installed"], true, "use 1.1.0 again");
  assert.deepEqual(await shown(), ["gauge 1"]);
  await step(on("1.1.0"), ["previous", "active", "installed"], false, "use 1.1.0 a third time");

  // Stop, then roll back to the previous version: the stopped one becomes previous.
  await step(OFF, ["previous", "installed, stopped", "installed"], true, "stop before roll back");
  await step(on("1.0.0"), ["active", "previous", "installed"], true, "roll back to 1.0.0");
  assert.deepEqual(await shown(), ["gauge 0"]);
  await step(on("1.1.0"), ["previous", "active", "installed"], true, "forward to 1.1.0");

  // Stop, then a newer version: the roll-back target is 1.1.0, the version that last ran.
  await step(OFF, ["previous", "installed, stopped", "installed"], true, "stop before 1.2.0");
  await step(on("1.2.0"), ["installed", "previous", "active"], true, "use 1.2.0");
  assert.deepEqual(await shown(), ["gauge 2"]);
  await step(on("1.1.0"), ["installed", "active", "previous"], true, "roll back to 1.1.0");
  await step(OFF, ["installed", "installed, stopped", "previous"], true, "leave it stopped");
});

test("refusals change nothing: same name from another author, wrong kind, server code, undeclared host, bundled name, bad body", async () => {
  const twin = pluginDoc("other/badge", "1.0.0", "impostor");
  assert.equal((await post(twin, { key: minisignKey() })).status, 201, "installs: only activation is refused");
  const before = [site(), statuses()];
  const clash = await use({ id: "other/badge", version: "1.0.0" });
  assert.deepEqual([clash.status, clash.json.error], [409, "store.conflict"], clash.text);
  assert.deepEqual([site(), statuses()], before);

  // A plugin document sent to the theme route.
  const asTheme = await call("POST", "/packages/themes", { raw: Buffer.from(JSON.stringify(pluginDoc("test/kind", "1.0.0", "k"))) });
  assert.deepEqual([asTheme.status, asTheme.json.error], [400, "package.invalid"], asTheme.text);

  for (const [what, doc] of [
    ["server code", pluginDoc("test/bound", "1.0.0", "b", { manifest: { requires: ["DB"] } })],
    ["undeclared host", pluginDoc("test/leaky", "1.0.0", "l", { partial: '<img src="https://tracker.example/p.gif">' })],
    ["undeclared inline script", pluginDoc("test/inline", "1.0.0", "i", { partial: "<script>go()</script>" })],
    ["inline scripts declared as text", pluginDoc("test/inlinetext", "1.0.0", "it", { manifest: { capabilities: { inline_scripts: "1" } }, partial: "<script>go()</script>" })],
    ["more inline scripts than declared", pluginDoc("test/inlinetwo", "1.0.0", "i2", { manifest: { capabilities: { inline_scripts: 1 } }, partial: "<script>a()</script>{% if x %}<script>b()</script>{% endif %}" })],
    ["bundled name", pluginDoc("test/back-to-top", "1.0.0", "t")],
    ["api range", pluginDoc("test/future", "1.0.0", "f", { manifest: { api: { min: 9, max: 9 } } })],
  ]) {
    const r = await post(doc);
    assert.deepEqual([r.status, r.json.error], [400, "package.invalid"], `${what}: ${r.text}`);
  }
  // A declared host installs, and the answer names it.
  const ok = await post(pluginDoc("test/maps", "1.0.0", "m", { manifest: { capabilities: { hosts: ["tiles.example.org"] } }, partial: '<img src="https://tiles.example.org/a.png" alt="">' }));
  assert.equal(ok.status, 201, ok.text);
  assert.deepEqual(ok.json.hosts, ["tiles.example.org"]);
  // Inline scripts the manifest declares install; a script with a src or JSON-LD needs no declaration.
  const inline = await post(pluginDoc("test/ticker", "1.0.0", "tk", { manifest: { capabilities: { inline_scripts: 1 } }, partial: '<script>go()</script><script src="/a.js"></script><script type="application/ld+json">{}</script>' }));
  assert.equal(inline.status, 201, inline.text);
  assert.deepEqual(w.query("SELECT id FROM packages WHERE id IN ('test/bound', 'test/leaky', 'test/back-to-top', 'test/future', 'test/kind', 'test/inline', 'test/inlinetext', 'test/inlinetwo')"), []);

  for (const [body, status, error] of [
    [{ id: "test/badge" }, 400, "input.invalid"],
    [{ id: "test/badge", version: "1.0.0", off: true }, 400, "input.invalid"],
    [{ id: "test/badge", version: "9.9.9" }, 404, "store.not_found"],
    [{ id: "test/nope", off: true }, 404, "store.not_found"],
  ]) {
    const r = await use(body);
    assert.deepEqual([r.status, r.json.error], [status, error], `${JSON.stringify(body)}: ${r.text}`);
  }
  assert.deepEqual([site(), statuses()], [before[0], { ...before[1], "test/maps@1.0.0": "installed", "test/ticker@1.0.0": "installed" }]);
});

test("only the owner: a writer gets 403, no token 401", async () => {
  const before = [site(), statuses()];
  assert.equal((await use({ id: "test/badge", version: "2.0.0" }, TOK.writer)).status, 403);
  assert.equal((await use({ id: "test/badge", off: true }, TOK.writer)).status, 403);
  assert.equal((await post(pluginDoc("test/w", "1.0.0", "w"), { token: TOK.writer })).status, 403);
  assert.equal((await use({ id: "test/badge", version: "2.0.0" }, null)).status, 401);
  assert.equal((await post(pluginDoc("test/w", "1.0.0", "w"), { token: null })).status, 401);
  assert.deepEqual([site(), statuses()], before);
});

test("an active plugin's document gone from R2: pages answer 200 without it, logged", async () => {
  const doc = `packages/plugin/test/badge/1.0.0-${V1.hash.slice(0, 16)}.json`;
  assert.equal(r2(w, (db) => db.prepare("DELETE FROM _mf_objects WHERE key = ?").run(doc).changes, 0), 1);
  // A new isolate (this one keeps the document in memory).
  await w.stop({ keepState: true });
  w = await startWorker({ state: w.state });
  const { status, html } = await page();
  assert.equal(status, 200);
  assert.deepEqual(marks(html), []);
  await w.waitLog(/plugin\.package_invalid package=test\/badge@1\.0\.0/);
});

test("the list carries each plugin's declared hosts from its document: none, some, and null when the document is gone", async () => {
  const FONTS = pluginDoc("test/fonts", "1.0.0", "fonts", { manifest: { capabilities: { hosts: ["fonts.example.com", "cdn.example.org"] } } });
  const GONE = pluginDoc("test/gone", "1.0.0", "gone");
  assert.equal((await post(FONTS)).status, 201);
  assert.equal((await post(GONE)).status, 201);
  const doc = `packages/plugin/test/gone/1.0.0-${GONE.hash.slice(0, 16)}.json`;
  assert.equal(r2(w, (db) => db.prepare("DELETE FROM _mf_objects WHERE key = ?").run(doc).changes, 0), 1);
  const list = await call("GET", "/packages");
  assert.equal(list.status, 200, list.text);
  const hostsOf = (id, version) => list.json.packages.find((p) => p.id === id && p.version === version)?.hosts;
  assert.deepEqual(hostsOf("test/fonts", "1.0.0"), ["fonts.example.com", "cdn.example.org"]);
  assert.deepEqual(hostsOf("test/clock", "1.0.0"), []);
  assert.equal(hostsOf("test/gone", "1.0.0"), null);
  assert.ok(list.json.packages.filter((p) => p.kind === "plugin").every((p) => "hosts" in p));
  assert.ok(list.json.packages.filter((p) => p.kind === "theme").every((p) => !("hosts" in p)));
  await w.waitLog(/plugin\.package_invalid package=test\/gone@1\.0\.0#/);
});

test("a second list serves hosts from the cache: no document read, and a document gone before its first list stays null", async () => {
  const CACHED = pluginDoc("test/cached", "1.0.0", "cached", { manifest: { capabilities: { hosts: ["cache.example.com"] } } });
  const LOST = pluginDoc("test/lost", "1.0.0", "lost", { manifest: { capabilities: { hosts: ["lost.example.com"] } } });
  assert.equal((await post(CACHED)).status, 201);
  assert.equal((await post(LOST)).status, 201);
  const drop = (d) => r2(w, (db) => db.prepare("DELETE FROM _mf_objects WHERE key = ?").run(`packages/plugin/${d.id}/${d.version}-${d.hash.slice(0, 16)}.json`).changes, 0);
  assert.equal(drop(LOST), 1);
  const hostsOf = (list, id) => list.json.packages.find((p) => p.id === id)?.hosts;
  const first = await call("GET", "/packages");
  assert.deepEqual(hostsOf(first, "test/cached"), ["cache.example.com"]);
  assert.equal(hostsOf(first, "test/lost"), null);
  // The document is content-addressed, so the cached hosts cannot be stale; with the document
  // gone from R2, an answer that still has them did no read.
  assert.equal(drop(CACHED), 1);
  const second = await call("GET", "/packages");
  assert.deepEqual(hostsOf(second, "test/cached"), ["cache.example.com"]);
  assert.equal(hostsOf(second, "test/lost"), null);
});

test("the system log shows a plugin change's package as written, not hidden as an email", async () => {
  const d = pluginDoc("test/logged", "1.2.0", "logged");
  assert.equal((await post(d)).status, 201);
  assert.equal((await use({ id: "test/logged", version: "1.2.0" })).status, 200);
  const log = await call("GET", "/log?kind=plugin.changed");
  assert.equal(log.status, 200, log.text);
  assert.equal(log.json.entries[0].subject, ref(d));
});

