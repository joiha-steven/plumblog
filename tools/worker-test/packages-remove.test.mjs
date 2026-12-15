// Removing an installed theme or plugin version (docs/decisions/2026-12-09-package-remove.md):
// `DELETE /api/v1/packages/{themes|plugins}/{author}/{name}/{version}` deletes the row, its
// document and the files no remaining document names; the active and previous versions are
// refused; races with another remove or an activation end consistent; owner only.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";

import { startWorker } from "./harness.mjs";
import { minisignKey, packageZip } from "./package-zip.mjs";
import { r2 } from "./r2.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const SPRING = join(ROOT, "themes/spring");
const T = Date.now();
const sha = (b) => createHash("sha256").update(b).digest("hex");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const plb = () => `plb_${randomBytes(32).toString("base64url")}`;
const TOK = { owner: plb(), writer: plb() };
const KEY = minisignKey();

/** `PushedTheme::hash_input` / `PushedPlugin::hash_input`. */
function hashOf(head, files, assets) {
  const parts = [Buffer.from(`${head} 1\n`)];
  for (const p of Object.keys(files).sort()) {
    const t = Buffer.from(files[p]);
    parts.push(Buffer.from(`f ${Buffer.byteLength(p)} ${p} ${t.length}\n`), t, Buffer.from("\n"));
  }
  for (const p of Object.keys(assets).sort()) parts.push(Buffer.from(`a ${Buffer.byteLength(p)} ${p} ${assets[p]}\n`));
  return sha(Buffer.concat(parts));
}

const walk = (d) => readdirSync(d, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(join(d, e.name)) : [join(d, e.name)]));
let springFiles;
/** The spring theme as `test/paper` at `version`, listing `assets` (path to bytes; none by default). */
function themeDoc(version, assets = {}) {
  if (!springFiles) {
    springFiles = {};
    for (const p of walk(SPRING).sort()) {
      const rel = relative(SPRING, p).replaceAll("\\", "/");
      if (/\.(html|css)$/.test(rel) && (!rel.startsWith("assets/") || rel === "assets/fonts/faces.css")) springFiles[rel] = readFileSync(p, "utf8");
    }
    const json = execFileSync("cargo", ["run", "-q", "-p", "plumblog-render", "--example", "theme_json", "--", SPRING], { cwd: ROOT, encoding: "utf8", maxBuffer: 16 * 1024 * 1024 });
    Object.assign(springFiles, JSON.parse(json));
  }
  const files = { ...springFiles };
  files["theme.toml.json"] = JSON.stringify({ ...JSON.parse(files["theme.toml.json"]), name: "paper", id: "test/paper", version });
  const shas = Object.fromEntries(Object.entries(assets).map(([p, x]) => [p, sha(x)]));
  return { id: "test/paper", api: 2, name: "paper", version, hash: hashOf("plumblog-theme", files, shas), files, assets: shas };
}

/** A plugin `id` at `version` listing `assets` (path to bytes): the document and its file bytes. */
function plugin(id, version, assets = {}) {
  const name = id.split("/")[1];
  const m = { name, id, version, api: { min: 1, max: 1 }, slots: ["body_end"] };
  const files = { "plugin.toml.json": JSON.stringify(m), "partials/body_end.html": `<p>${id}@${version}</p>` };
  const shas = Object.fromEntries(Object.entries(assets).map(([p, b]) => [p, sha(b)]));
  const doc = { kind: "plugin", id, api: 2, name, version, hash: hashOf("plumblog-plugin", files, shas), files, assets: shas };
  return { doc, bytes: [...new Set(Object.values(assets))].map((b) => Buffer.from(b)) };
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
const zipOf = ({ doc, bytes }) => call("POST", "/packages/zip", { raw: packageZip(Buffer.from(JSON.stringify(doc)), bytes, KEY) });
const installPlugin = async (p) => {
  const r = await zipOf(p);
  assert.equal(r.status, 201, r.text);
};
const installTheme = async (doc) => {
  const r = await call("POST", "/packages/themes", { raw: Buffer.from(JSON.stringify(doc)) });
  assert.equal(r.status, 201, r.text);
};
const putBlob = (bytes) => call("PUT", `/packages/blobs/${sha(bytes)}`, { raw: Buffer.from(bytes) });
const remove = (kind, id, version, token) => call("DELETE", `/packages/${kind}s/${id}/${version}`, { token });
const use = (id, version) => call("PUT", "/packages/plugins/active", { body: { id, version } });
const off = (id) => call("PUT", "/packages/plugins/active", { body: { id, off: true } });
const keys = () => r2(w, (db) => db.prepare("SELECT key FROM _mf_objects WHERE key LIKE 'packages/%' ORDER BY key").all().map((r) => r.key), []);
const has = (key) => keys().includes(key);
const docKey = (d) => `packages/${d.kind ?? "theme"}/${d.id}/${d.version}-${d.hash.slice(0, 16)}.json`;
const blob = (b) => `packages/blobs/${sha(b)}`;
const rows = (kind) => Object.fromEntries(w.query(`SELECT id || '@' || version v, status FROM packages WHERE kind = '${kind}' ORDER BY id, version`).map((r) => [r.v, r.status]));
const site = () => w.query("SELECT content_version cv, theme_package tp, plugin_packages pp FROM site WHERE id = 1")[0];
const listed = (body, kind) => body.packages.filter((p) => p.kind === kind).map((p) => `${p.id}@${p.version}`);

test("a theme: installed versions go, the active and previous ones and bundled themes cannot", async () => {
  const [v1, v2, v3] = ["1.0.0", "2.0.0", "3.0.0"].map(themeDoc);
  for (const d of [v1, v2, v3]) await installTheme(d);
  for (const v of ["1.0.0", "2.0.0"]) assert.equal((await call("PUT", "/packages/themes/active", { body: { id: "test/paper", version: v } })).status, 200);
  const before = site();
  for (const [v, status] of [["2.0.0", "active"], ["1.0.0", "previous"]]) {
    const r = await remove("theme", "test/paper", v);
    assert.deepEqual([r.status, r.json.error], [409, "package.in_use"], `${status}: ${r.text}`);
  }
  assert.equal((await remove("theme", "plumblog/spring", "1.0.0")).status, 404, "a bundled theme is no package");
  const gone = await remove("theme", "test/paper", "3.0.0");
  assert.equal(gone.status, 200, gone.text);
  assert.deepEqual(listed(gone.json, "theme"), ["test/paper@2.0.0", "test/paper@1.0.0"]);
  assert.deepEqual(rows("theme"), { "test/paper@1.0.0": "previous", "test/paper@2.0.0": "active" });
  assert.ok(!has(docKey(v3)), "its document is gone");
  assert.ok(has(docKey(v1)) && has(docKey(v2)), "the others stay");
  assert.deepEqual(site(), before, "content_version and the site's package values are untouched");
  const again = await remove("theme", "test/paper", "3.0.0");
  assert.deepEqual([again.status, again.json.error], [404, "store.not_found"], "a repeat is 404, not 500");
});

test("a plugin: its own files go, a file another package names stays; refusals change nothing", async () => {
  const shared = "shared bytes";
  const one = plugin("test/one", "1.0.0", { "img/a.png": shared, "img/b.png": "only one" });
  const one2 = plugin("test/one", "2.0.0", { "img/a.png": shared });
  const two = plugin("test/two", "1.0.0", { "img/a.png": shared, "img/c.png": "only two" });
  for (const p of [one, one2, two]) await installPlugin(p);
  assert.equal((await use("test/two", "1.0.0")).status, 200);
  const blobsBefore = keys().filter((k) => k.startsWith("packages/blobs/"));
  const active = await remove("plugin", "test/two", "1.0.0");
  assert.deepEqual([active.status, active.json.error], [409, "package.in_use"], active.text);
  assert.equal((await use("test/one", "2.0.0")).status, 200);
  assert.equal((await off("test/one")).status, 200, "2.0.0 is stopped (0040), kept to use again");
  assert.deepEqual(keys().filter((k) => k.startsWith("packages/blobs/")), blobsBefore, "a refusal deletes no file");
  assert.deepEqual(rows("plugin"), { "test/one@1.0.0": "installed", "test/one@2.0.0": "installed", "test/two@1.0.0": "active" });
  assert.equal(w.query("SELECT stopped FROM packages WHERE id = 'test/one' AND version = '2.0.0'")[0].stopped, 1, "the refused one is the stopped row");
  const cv = site().cv;
  const r = await remove("plugin", "test/one", "1.0.0");
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(listed(r.json, "plugin"), ["test/one@2.0.0", "test/two@1.0.0"]);
  assert.ok(!has(docKey(one.doc)), "its document is gone");
  assert.ok(!has(blob("only one")), "a file only it named is gone");
  assert.ok(has(blob(shared)) && has(blob("only two")), "files other documents name stay");
  assert.equal(site().cv, cv, "content_version is untouched");
  const log = w.query("SELECT detail FROM system_log WHERE kind = 'plugin.changed' ORDER BY id DESC LIMIT 1")[0];
  assert.match(log?.detail ?? "", /remove/, JSON.stringify(log));
  assert.doesNotMatch(log.detail, /left/, "nothing was left behind");
});

test("writer 403, no token 401, a malformed path 400; nothing changes", async () => {
  const p = plugin("test/three", "1.0.0", { "x.png": "three" });
  await installPlugin(p);
  const writer = await remove("plugin", "test/three", "1.0.0", TOK.writer);
  assert.deepEqual([writer.status, writer.json.error], [403, "auth.forbidden"], writer.text);
  const anon = await remove("plugin", "test/three", "1.0.0", null);
  assert.equal(anon.status, 401, anon.text);
  for (const [id, v] of [["Test/three", "1.0.0"], ["test/three", "1.0"], ["test/three", "01.0.0"]]) {
    const bad = await remove("plugin", id, v);
    assert.deepEqual([bad.status, bad.json.error], [400, "input.invalid"], `${id}@${v}: ${bad.text}`);
  }
  assert.equal((await remove("plugin", "test/nothing", "1.0.0")).status, 404);
  assert.equal((await remove("theme", "test/three", "1.0.0")).status, 404, "a plugin is not removed through the theme route");
  assert.equal(rows("plugin")["test/three@1.0.0"], "installed");
  assert.ok(has(docKey(p.doc)) && has(blob("three")));
});

test("two removes at once: one 200, one 404, the document and files deleted once, no error", async () => {
  for (let i = 0; i < 4; i++) {
    const p = plugin("test/race", `1.0.${i}`, { "r.png": `race ${i}` });
    await installPlugin(p);
    const both = await Promise.all([remove("plugin", "test/race", `1.0.${i}`), remove("plugin", "test/race", `1.0.${i}`)]);
    assert.deepEqual(both.map((r) => r.status).sort(), [200, 404], both.map((r) => r.text).join(" | "));
    assert.ok(!has(docKey(p.doc)) && !has(blob(`race ${i}`)));
    assert.equal(rows("plugin")[`test/race@1.0.${i}`], undefined);
  }
});

test("a remove and an activation at once: removed, or active with its document, never half", async () => {
  for (let i = 0; i < 4; i++) {
    const p = plugin("test/duel", `1.0.${i}`, { "d.png": `duel ${i}` });
    await installPlugin(p);
    const [rm, on] = await Promise.all([remove("plugin", "test/duel", `1.0.${i}`), use("test/duel", `1.0.${i}`)]);
    const status = rows("plugin")[`test/duel@1.0.${i}`];
    if (status === undefined) {
      assert.equal(rm.status, 200, rm.text);
      assert.notEqual(on.status, 200, `activation of a removed row answered ${on.text}`);
      assert.ok(!has(docKey(p.doc)));
      assert.ok(!(site().pp ?? "").includes(`test/duel@1.0.${i}#`));
    } else {
      assert.equal(status, "active");
      assert.deepEqual([rm.status, rm.json.error], [409, "package.in_use"], rm.text);
      assert.ok(has(docKey(p.doc)) && has(blob(`duel ${i}`)), "the active version keeps its document and files");
    }
    await off("test/duel");
  }
});

test("an unreadable remaining document keeps every file; an old orphan goes, a fresh one stays", async () => {
  const keep = plugin("test/keep", "1.0.0", { "k.png": "kept" });
  const lost = plugin("test/lost", "1.0.0", { "l.png": "lost" });
  for (const p of [keep, lost]) await installPlugin(p);
  r2(w, (db) => db.prepare("DELETE FROM _mf_objects WHERE key = ?").run(docKey(lost.doc)));
  assert.equal((await remove("plugin", "test/keep", "1.0.0")).status, 200);
  assert.ok(has(blob("kept")), "not provably unused: kept");
  await w.waitLog(/package\.blob_kept reason=plugin test\/lost@1\.0\.0 unreadable/);
  assert.equal((await remove("plugin", "test/lost", "1.0.0")).status, 200, "a version whose document is gone still goes");
  assert.match(w.query("SELECT detail FROM system_log WHERE kind = 'plugin.changed' ORDER BY id DESC LIMIT 1")[0].detail, /left/, "its files may be left: said");

  const old = "an orphan from long ago";
  const fresh = "an upload in progress";
  for (const b of [old, fresh]) assert.equal((await call("PUT", `/packages/blobs/${sha(b)}`, { raw: Buffer.from(b) })).status, 204);
  r2(w, (db) => db.prepare("UPDATE _mf_objects SET uploaded = ? WHERE key IN (?, ?)").run(Date.now() - 2 * 3600 * 1000, blob(old), blob("kept")));
  const p = plugin("test/sweep", "1.0.0", { "s.png": "sweep" });
  await installPlugin(p);
  assert.equal((await remove("plugin", "test/sweep", "1.0.0")).status, 200);
  assert.ok(!has(blob(old)) && !has(blob("kept")), "orphans over an hour old are deleted");
  assert.ok(has(blob(fresh)), "a fresh unnamed file may belong to an install in progress");
});

test("remove, then install a package sharing the removed file: every file it names exists", async () => {
  const a = plugin("test/first", "1.0.0", { "f.png": "shared later" });
  await installPlugin(a);
  assert.equal((await remove("plugin", "test/first", "1.0.0")).status, 200);
  assert.ok(!has(blob("shared later")));
  const b = plugin("test/second", "1.0.0", { "f.png": "shared later", "g.png": "second" });
  await installPlugin(b);
  for (const k of ["shared later", "second"]) assert.ok(has(blob(k)), k);
});

// The race left open (decision 2026-12-09-package-remove): an install that commits between the
// remove's last read and its delete can lose a shared file. It is then never silent: the remove's
// system log line names it under `reinstall`, and installing its zip again restores the file.
test("a remove and an install sharing its file at once: a file is kept, refused (409) or its loss is logged", async () => {
  for (let i = 0; i < 6; i++) {
    const a = plugin("test/old", `1.0.${i}`, { "s.png": `overlap ${i}` });
    const b = plugin("test/new", `1.0.${i}`, { "s.png": `overlap ${i}`, "t.png": `new ${i}` });
    await installPlugin(a);
    const [rm, put] = await Promise.all([remove("plugin", "test/old", `1.0.${i}`), zipOf(b)]);
    assert.equal(rm.status, 200, rm.text);
    if (put.status === 409) {
      assert.equal(put.json.error, "package.incomplete", put.text);
      assert.equal(rows("plugin")[`test/new@1.0.${i}`], undefined, "a refused install leaves no row");
      await installPlugin(b);
    } else assert.equal(put.status, 201, put.text);
    assert.equal(rows("plugin")[`test/new@1.0.${i}`], "installed");
    assert.ok(has(blob(`new ${i}`)), `its own file after ${put.status}`);
    if (!has(blob(`overlap ${i}`))) {
      const detail = w.query("SELECT detail FROM system_log WHERE kind = 'plugin.changed' ORDER BY id DESC LIMIT 1")[0].detail;
      assert.match(detail, new RegExp(`reinstall[^\\n]*test/new@1\\.0\\.${i}`), "a lost file is said in the system log");
    }
  }
});

test("a theme and a plugin sharing a file: removing one keeps it, removing both deletes it", async () => {
  const shared = "shared across kinds";
  assert.equal((await putBlob(shared)).status, 204);
  const theme = themeDoc("5.0.0", { "x.png": shared });
  await installTheme(theme);
  const p = plugin("test/kinds", "1.0.0", { "x.png": shared });
  await installPlugin(p);
  assert.equal((await remove("theme", "test/paper", "5.0.0")).status, 200);
  assert.ok(has(blob(shared)), "the plugin still names it");
  assert.equal((await remove("plugin", "test/kinds", "1.0.0")).status, 200);
  assert.ok(!has(blob(shared)), "no document names it now");
});

// Pages render from the documents alone, so a file gone from R2 (the remaining race, decision
// 2026-12-09-package-remove) breaks only that file: 404 for it, logged, pages still 200.
test("an active plugin's file gone from R2: pages 200 with the plugin, only that file 404, back once uploaded", async () => {
  const art = "plugin art, its own";
  const p = plugin("test/artful", "1.0.0", { "art.png": art });
  await installPlugin(p);
  assert.equal((await use("test/artful", "1.0.0")).status, 200);
  assert.equal((await call("PUT", "/plugins/artful", { body: { enabled: true } })).status, 204, "active is not enabled: its switch");
  const url = `${w.url}/_pkg/plugin/test/artful/1.0.0-${p.doc.hash.slice(0, 16)}/art.png`;
  assert.equal(r2(w, (db) => db.prepare("DELETE FROM _mf_objects WHERE key = ?").run(blob(art)).changes, 0), 1);
  const res = await fetch(`${w.url}/`);
  const html = await res.text();
  assert.equal(res.status, 200);
  assert.ok(html.includes("<p>test/artful@1.0.0</p>"), "the plugin still renders");
  assert.equal((await fetch(url)).status, 404);
  await w.waitLog(/plugin\.package_file_missing doc=packages\/plugin\/test\/artful\/1\.0\.0-[0-9a-f]{16}\.json path=art\.png/);
  assert.equal((await putBlob(art)).status, 204, "uploading the file again");
  const back = await fetch(url);
  assert.deepEqual([back.status, await back.text()], [200, art]);
  assert.equal((await off("test/artful")).status, 200);
});

test("a stopped plugin version is an older version: it goes any time; the active one never by this route", async () => {
  const own = "stopped's own file";
  const a = plugin("test/halt", "1.0.0", { "h.png": own });
  const b = plugin("test/halt", "2.0.0", { "h2.png": "halt two" });
  await installPlugin(a);
  await installPlugin(b);
  assert.equal((await use("test/halt", "1.0.0")).status, 200);
  assert.equal((await off("test/halt")).status, 200);
  assert.equal(w.query("SELECT stopped FROM packages WHERE id = 'test/halt' AND version = '1.0.0'")[0].stopped, 1);
  // Stopped with another version stored: not the last one, so it goes (decision 2026-12-13-plugin-off-keeps-data).
  const r = await remove("plugin", "test/halt", "1.0.0");
  assert.equal(r.status, 200, r.text);
  assert.ok(!has(blob(own)) && !has(docKey(a.doc)), "its own file and document go");
  // The one left, active: in use even as the last version of a switched-off plugin (only the one-call removal takes it).
  assert.equal((await use("test/halt", "2.0.0")).status, 200);
  assert.deepEqual((await remove("plugin", "test/halt", "2.0.0")).json.error, "package.in_use");
});


test("removing a plugin's last version forgets its switch: no 'removed from this build' row stays", async () => {
  const names = async () => (await call("GET", "/plugins")).json.plugins.map((x) => x.name);
  for (const v of ["1.0.0", "2.0.0"]) await installPlugin(plugin("test/brief", v, { "b.png": `brief ${v}` }));
  assert.equal((await use("test/brief", "2.0.0")).status, 200);
  assert.equal((await call("PUT", "/plugins/brief", { body: { enabled: true } })).status, 204);
  assert.equal((await call("PUT", "/plugins/brief", { body: { enabled: false } })).status, 204);
  // A saved option, written where the options route writes it.
  w.exec("INSERT INTO extension_options (owner_kind, owner_id, key, value_json, updated_at) VALUES ('plugin', 'brief', 'greeting', '\"hi\"', 1)");
  const options = () => w.query("SELECT count(*) n FROM extension_options WHERE owner_kind = 'plugin' AND owner_id = 'brief'")[0].n;
  assert.equal((await remove("plugin", "test/brief", "1.0.0")).status, 200);
  assert.equal(options(), 1, "another version is still there");
  assert.equal(w.query("SELECT count(*) n FROM plugins WHERE id = 'brief'")[0].n, 1, "another version is still there");
  const all = await call("DELETE", "/packages/plugins/test/brief");
  assert.equal(all.status, 200, all.text);
  assert.equal(w.query("SELECT count(*) n FROM plugins WHERE id = 'brief'")[0].n, 0);
  assert.equal(options(), 0, "removal deletes what it saved: the same zip uploaded again starts clean");
  assert.ok(!(await names()).includes("brief"));
});
