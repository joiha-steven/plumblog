// Themes installed into R2 and activated without a deploy (issue #456; docs/ARCHITECTURE.md,
// Theme and plugin packages): upload files by SHA-256, install the document once every file is
// there, activate and roll back in one batch with the content version, serve only listed files
// under /_pkg/theme/, fall back to the default theme when the document is gone, owner only, and
// no cron sweep touches packages/; a signed zip installs in one request and pins its key.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";

import { startWorker } from "./harness.mjs";
import { minisignKey, packageZip } from "./package-zip.mjs";
import { cacheKeys, emptyCache, r2 } from "./r2.mjs";
import { DAILY, NORMAL, cron } from "./subreq.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const SPRING = join(ROOT, "themes/spring");
const DEFAULT_ACCENT = "#8a2d6f";
const ACCENT_A = "#0b6e4f";
const ACCENT_B = "#1d4ed8";
const T = Date.now();
const sha = (b) => createHash("sha256").update(b).digest("hex");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const plb = () => `plb_${randomBytes(32).toString("base64url")}`;
const TOK = { owner: plb(), writer: plb() };
const MARK = "x-plumblog-entry";
const MARKER_CSS = "body { outline: 1px solid red; }\n";
const MARKER_SHA = sha(MARKER_CSS);

const walk = (d) => readdirSync(d, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(join(d, e.name)) : [join(d, e.name)]));
const TOML_AS_JSON = JSON.parse(
  execFileSync("cargo", ["run", "-q", "-p", "plumblog-render", "--example", "theme_json", "--", SPRING], {
    cwd: ROOT,
    encoding: "utf8",
    maxBuffer: 16 * 1024 * 1024,
  }),
);

/** `PushedTheme::hash_input`: lengths in bytes, paths in order. */
function hashOf(files, assets) {
  const parts = [Buffer.from("plumblog-theme 1\n")];
  for (const p of Object.keys(files).sort()) {
    const t = Buffer.from(files[p]);
    parts.push(Buffer.from(`f ${Buffer.byteLength(p)} ${p} ${t.length}\n`), t, Buffer.from("\n"));
  }
  for (const p of Object.keys(assets).sort()) parts.push(Buffer.from(`a ${Buffer.byteLength(p)} ${p} ${assets[p]}\n`));
  return sha(Buffer.concat(parts));
}

/** The spring theme as `test/paper` at `version`, its accent `accent`, one listed asset. */
function themeDoc(version, accent, { api = null, assets = { "marker.css": MARKER_SHA }, editor = null, name = "paper", extra = {}, inlineScripts } = {}) {
  const files = {};
  for (const p of walk(SPRING).sort()) {
    const rel = relative(SPRING, p).replaceAll("\\", "/");
    if (/\.(html|css)$/.test(rel) && (!rel.startsWith("assets/") || rel === "assets/fonts/faces.css")) files[rel] = readFileSync(p, "utf8");
  }
  Object.assign(files, TOML_AS_JSON);
  const m = JSON.parse(files["theme.toml.json"]);
  Object.assign(m, { name, id: `test/${name}`, version });
  if (api) m.api = api;
  if (editor) m.fonts = { ...m.fonts, editor_css: editor };
  if (inlineScripts !== undefined) m.capabilities = { inline_scripts: inlineScripts };
  Object.assign(files, extra);
  files["theme.toml.json"] = JSON.stringify(m).replaceAll(DEFAULT_ACCENT, accent);
  return { id: `test/${name}`, api: 2, name, version, hash: hashOf(files, assets), files, assets };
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
const putBlob = (bytes, name = sha(bytes), token) => call("PUT", `/packages/blobs/${name}`, { raw: Buffer.from(bytes), token });
const install = (doc, token) => call("POST", "/packages/themes", { raw: Buffer.from(JSON.stringify(doc)), token });
const activate = (body, token) => call("PUT", "/packages/themes/active", { body, token });
const keys = () => r2(w, (db) => db.prepare("SELECT key FROM _mf_objects WHERE key LIKE 'packages/%' ORDER BY key").all().map((r) => r.key), []);
const site = () => w.query("SELECT content_version cv, theme_package tp FROM site WHERE id = 1")[0];
const statuses = () => Object.fromEntries(w.query("SELECT version, status FROM packages WHERE kind = 'theme' ORDER BY version").map((r) => [r.version, r.status]));
const accentOf = (html) => /--c-accent:light-dark\((#[0-9a-f]{6}),/.exec(html)?.[1];
const home = async (path = "/") => {
  const res = await fetch(w.url + path);
  return { res, html: await res.text() };
};
const count = (text, needle) => text.split(needle).length - 1;
const docA = themeDoc("1.0.0", ACCENT_A);
const docB = themeDoc("1.1.0", ACCENT_B);
const h16 = (d) => d.hash.slice(0, 16);
const assetUrl = (d, p) => `${w.url}/_pkg/theme/test/paper/${d.version}-${h16(d)}/${p}`;

test("upload, install and activate: pages render with the installed theme, its listed files are served", async () => {
  assert.equal((await putBlob(MARKER_CSS)).status, 204);
  assert.equal((await putBlob(MARKER_CSS)).status, 204, "the same bytes again: no error, no rewrite");
  const made = await install(docA);
  assert.equal(made.status, 201, made.text);
  assert.deepEqual([made.json.id, made.json.version, made.json.status], ["test/paper", "1.0.0", "installed"]);
  assert.equal(accentOf((await home()).html), DEFAULT_ACCENT, "installing does not activate");
  const before = site();
  const on = await activate({ id: "test/paper", version: "1.0.0" });
  assert.equal(on.status, 200, on.text);
  assert.deepEqual(site(), { cv: before.cv + 1, tp: `test/paper@1.0.0#${h16(docA)}` });
  const { res, html } = await home();
  assert.equal(res.status, 200);
  assert.equal(accentOf(html), ACCENT_A, "the installed theme renders");
  assert.equal(res.headers.get("x-plumblog-package"), h16(docA));
  assert.equal(res.headers.get("x-plumblog-theme"), null, "blog deploy's pushed-theme header stays absent");
  assert.match(res.headers.get("etag"), new RegExp(`-p${h16(docA)}-`));
  assert.ok(html.includes(`/_pkg/theme/test/paper/1.0.0-${h16(docA)}/`), "asset URLs point at the installed version");
  assert.equal(accentOf((await home("/search?q=x")).html), ACCENT_A, "search pages too");
  // Appearance > Installed names the theme that renders, and only it as active.
  const listed = (await call("GET", "/themes")).json.themes.map((t) => [t.name, t.source, t.active]);
  assert.deepEqual(listed, [["paper", "installed", true], ["spring", "embedded", false]]);
  // The JS entry computes the same tag from the same row: a later request is its cache hit.
  let hit;
  for (let i = 0; i < 30 && hit?.headers.get(MARK) !== "js"; i++) hit = (await home()).res;
  assert.equal(hit.headers.get(MARK), "js", "the entry finds the page under -p<hash16>");

  const a = await fetch(assetUrl(docA, "marker.css"));
  assert.equal(a.status, 200);
  assert.equal(await a.text(), MARKER_CSS);
  assert.equal(a.headers.get("content-type"), "text/css");
  assert.equal(a.headers.get("x-content-type-options"), "nosniff");
  assert.equal(a.headers.get("cache-control"), "public, max-age=31536000, immutable");
  assert.equal(a.headers.get("etag"), `"${MARKER_SHA}"`);
  const again = await fetch(assetUrl(docA, "marker.css"), { headers: { "if-none-match": `"${MARKER_SHA}"` } });
  assert.equal(again.status, 304);
  for (const p of ["other.css", "theme.toml.json", `../../../../blobs/${MARKER_SHA}`, "%2e%2e/marker.css"]) {
    assert.equal((await fetch(assetUrl(docA, p))).status, 404, p);
  }
  assert.equal((await fetch(`${w.url}/_pkg/theme/test/paper/1.0.0-${"0".repeat(16)}/marker.css`)).status, 404, "another hash");
});

test("refusals store nothing: a wrong hash, missing files, a document that does not load", async () => {
  const bytes = "not what the name says";
  const bad = await putBlob(bytes, "f".repeat(64));
  assert.equal(bad.status, 400, bad.text);
  assert.equal(bad.json.error, "package.invalid");
  assert.ok(!keys().includes(`packages/blobs/${"f".repeat(64)}`));

  const lonely = "never uploaded";
  const missing = themeDoc("2.0.0", ACCENT_B, { assets: { "marker.css": MARKER_SHA, "gone.css": sha(lonely) } });
  const r = await install(missing);
  assert.equal(r.status, 409, r.text);
  assert.deepEqual(r.json, { error: "package.incomplete", missing: [sha(lonely)] });
  const outOfRange = themeDoc("3.0.0", ACCENT_B, { api: { min: 2, max: 3 } });
  const o = await install(outOfRange);
  assert.equal(o.status, 400, o.text);
  assert.equal(o.json.error, "package.invalid");
  const forged = { ...themeDoc("4.0.0", ACCENT_B), hash: "a".repeat(64) };
  assert.equal((await install(forged)).status, 400);
  const misnamed = { ...themeDoc("5.0.0", ACCENT_B), id: "test/ink" };
  assert.equal((await install(misnamed)).status, 400);
  // An install is held to the inline scripts it declares (Spring writes one and declares one):
  // one more is refused, and so is a declaration that is not a whole number.
  const extra = { "templates/extra.html": "<script>go()</script>" };
  for (const [what, doc] of [
    ["undeclared inline script", themeDoc("6.0.0", ACCENT_B, { extra })],
    ["declaration of the wrong type", themeDoc("6.1.0", ACCENT_B, { inlineScripts: "1" })],
  ]) {
    const r = await install(doc);
    assert.deepEqual([r.status, r.json.error], [400, "package.invalid"], `${what}: ${r.text}`);
  }
  assert.deepEqual(w.query("SELECT version FROM packages WHERE version <> '1.0.0'"), []);
  assert.deepEqual(keys().filter((k) => k.startsWith("packages/theme/") && !k.includes("/1.0.0-")), []);
  // The same version with other content is refused, not overwritten.
  const changed = await install(themeDoc("1.0.0", ACCENT_B));
  assert.equal(changed.status, 409, changed.text);
  assert.equal(changed.json.error, "store.conflict");
});

// version-moves: PackageThemeActivate
test("activate B, roll back to A, back to the default: statuses, site row and content version move together", async () => {
  assert.equal((await install(docB)).status, 201);
  const v0 = site().cv;
  assert.equal((await activate({ id: "test/paper", version: "1.1.0" })).status, 200);
  assert.deepEqual(statuses(), { "1.0.0": "previous", "1.1.0": "active" });
  assert.deepEqual(site(), { cv: v0 + 1, tp: `test/paper@1.1.0#${h16(docB)}` });
  assert.equal(accentOf((await home()).html), ACCENT_B);
  // The same activation again changes nothing.
  assert.equal((await activate({ id: "test/paper", version: "1.1.0" })).status, 200);
  assert.equal(site().cv, v0 + 1);

  const back = await activate({ id: "test/paper", version: "1.0.0" });
  assert.deepEqual(back.json.packages.map((p) => [p.version, p.status]).sort(), [["1.0.0", "active"], ["1.1.0", "previous"]]);
  assert.deepEqual(site(), { cv: v0 + 2, tp: `test/paper@1.0.0#${h16(docA)}` });
  assert.equal(accentOf((await home()).html), ACCENT_A, "the rollback shows A again");

  assert.equal((await activate({ default: true })).status, 200);
  assert.deepEqual(statuses(), { "1.0.0": "previous", "1.1.0": "installed" });
  assert.deepEqual(site(), { cv: v0 + 3, tp: null });
  const d = await home();
  assert.equal(accentOf(d.html), DEFAULT_ACCENT);
  assert.equal(d.res.headers.get("x-plumblog-package"), null);

  assert.equal((await activate({ id: "test/paper", version: "9.9.9" })).status, 404);
  assert.equal((await activate({ id: "test/paper" })).status, 400);
  assert.equal(site().cv, v0 + 3, "refusals bump nothing");
});

test("only the owner manages packages: a writer gets 403, no token 401, on every route", async () => {
  const routes = [
    () => call("GET", "/packages", { token: TOK.writer }),
    () => putBlob(MARKER_CSS, MARKER_SHA, TOK.writer),
    () => install(docA, TOK.writer),
    () => activate({ default: true }, TOK.writer),
  ];
  for (const r of routes) assert.equal((await r()).status, 403);
  const anon = [
    () => call("GET", "/packages", { token: null }),
    () => putBlob(MARKER_CSS, MARKER_SHA, null),
    () => install(docA, null),
    () => activate({ default: true }, null),
  ];
  for (const r of anon) assert.equal((await r()).status, 401);
  assert.equal((await call("GET", "/packages")).json.packages.length, 2, "the owner lists them");
});

test("cron sweeps leave packages/ alone", async () => {
  const before = keys();
  assert.ok(before.length >= 3, before.join(" "));
  await cron(w, DAILY);
  await cron(w, NORMAL);
  assert.deepEqual(keys(), before);
});

// A remove racing an install can leave an installed version without one of its files
// (docs/decisions/2026-12-09-package-remove.md). Pages render from the document alone, so only
// that file is missing: a 404 for it, logged, and every page still 200 in that theme.
test("the active theme's file gone from R2: pages 200 in that theme, only that file 404, logged", async () => {
  assert.equal((await activate({ id: "test/paper", version: "1.1.0" })).status, 200);
  const blob = `packages/blobs/${MARKER_SHA}`;
  assert.equal(r2(w, (db) => db.prepare("DELETE FROM _mf_objects WHERE key = ?").run(blob).changes, 0), 1);
  for (const [path, status] of [["/", 200], ["/search?q=x", 200], ["/no-such-page", 404]]) {
    const { res, html } = await home(path);
    assert.equal(res.status, status, path);
    assert.equal(accentOf(html), ACCENT_B, `${path} keeps the installed theme`);
  }
  assert.equal((await fetch(assetUrl(docB, "marker.css"))).status, 404);
  await w.waitLog(`theme.package_file_missing doc=packages/theme/test/paper/1.1.0-${h16(docB)}.json path=marker.css`);
  // The owner sees it in the system log: one row however often it is asked for, in this isolate or a new one.
  const missing = () => w.query("SELECT detail FROM system_log WHERE kind = 'package.file_missing'").map((r) => r.detail);
  const want = [`test/paper 1.1.0\nkind\ttheme\nhash\t${h16(docB)}\npath\tmarker.css`];
  for (let i = 0; i < 50 && missing().length === 0; i++) await new Promise((r) => setTimeout(r, 100));
  assert.deepEqual(missing(), want);
  assert.equal((await fetch(assetUrl(docB, "marker.css"))).status, 404);
  await w.stop({ keepState: true });
  w = await startWorker({ state: w.state });
  assert.equal((await fetch(assetUrl(docB, "marker.css"))).status, 404);
  await new Promise((r) => setTimeout(r, 500));
  assert.deepEqual(missing(), want, "still one row");
  // Only a listed file whose blob is gone is logged: an unlisted path or a made-up version is a plain 404.
  assert.equal((await fetch(assetUrl(docB, "not-listed.css"))).status, 404);
  assert.equal((await fetch(`${w.url}/_pkg/theme/test/paper/9.9.9-${"0".repeat(16)}/marker.css`)).status, 404);
  await new Promise((r) => setTimeout(r, 500));
  assert.deepEqual(missing(), want, "unlisted files and unknown versions write nothing");
  const log = await call("GET", "/log?kind=package.file_missing");
  assert.equal(log.status, 200, log.text);
  assert.deepEqual(log.json.entries.map((e) => [e.kind, e.level, e.subject, e.fields]), [["package.file_missing", "warning", "test/paper 1.1.0", [{ key: "kind", value: "theme" }, { key: "hash", value: h16(docB) }, { key: "path", value: "marker.css" }]]]);
  assert.equal((await putBlob(MARKER_CSS)).status, 204, "uploading it again restores it");
  assert.equal((await fetch(assetUrl(docB, "marker.css"))).status, 200);
});

test("the active theme's document gone from R2: the default renders, 200, logged once", async () => {
  assert.equal((await activate({ id: "test/paper", version: "1.1.0" })).status, 200);
  assert.equal(accentOf((await home()).html), ACCENT_B);
  const doc = `packages/theme/test/paper/1.1.0-${h16(docB)}.json`;
  assert.equal(r2(w, (db) => db.prepare("DELETE FROM _mf_objects WHERE key = ?").run(doc).changes, 0), 1);
  // A new isolate (this one keeps the document in memory).
  const port = Number(new URL(w.url).port);
  await w.stop({ keepState: true });
  w = await startWorker({ state: w.state, port });
  // A page, a search (which reads the site row itself) and a 404 page.
  for (const [path, status] of [["/", 200], ["/search?q=x", 200], ["/no-such-page", 404]]) {
    const { res, html } = await home(path);
    assert.equal(res.status, status, path);
    assert.equal(accentOf(html), DEFAULT_ACCENT, path);
    assert.equal(res.headers.get("x-plumblog-package"), null, path);
  }
  // The URL names the content (`<version>-<hash16>`), so a copy the edge cache holds is served as it is while
  // the edge keeps it, document gone or not: the Cache API file outlives the restart, and the restart is on
  // this Worker's own port, which is what a reused random port looked like in #642 (a flake, here a rule).
  // Pages never name a removed or lost version's URL, so only a stale page or a direct request meets it.
  const held = await fetch(assetUrl(docB, "marker.css"));
  assert.equal(held.status, 200, "the cached copy is served");
  assert.equal(held.headers.get("cf-cache-status"), "HIT");
  // A data centre that never cached it: the missing document is a 404.
  emptyCache(w);
  const asset = await fetch(assetUrl(docB, "marker.css"));
  assert.equal(asset.status, 404, `no cached copy and no document: ${JSON.stringify({ cached: cacheKeys(w).filter((k) => k.includes("/_pkg/")), headers: Object.fromEntries(asset.headers) })}`);
  const log = await w.waitLog("theme.package_invalid");
  assert.equal(count(log, "theme.package_invalid"), 1, log);
});

test("a zip installs in one request: its key is pinned, another key or a broken zip is refused, a body over the cap is refused unread", async () => {
  const [mine, theirs] = [minisignKey(), minisignKey()];
  const zipOf = (doc, key, tamper) => packageZip(Buffer.from(JSON.stringify(doc)), [MARKER_CSS], key, tamper);
  const post = (bytes, token) => call("POST", "/packages/zip", { raw: bytes, token });
  assert.equal((await post(zipOf(themeDoc("7.0.0", ACCENT_B), mine), TOK.writer)).status, 403);
  const made = await post(zipOf(themeDoc("7.0.0", ACCENT_B), mine));
  assert.equal(made.status, 201, made.text);
  assert.deepEqual([made.json.id, made.json.version, made.json.status, made.json.signed], ["test/paper", "7.0.0", "installed", true]);
  assert.deepEqual(w.query("SELECT id, public_key FROM package_keys").map((r) => ({ ...r })), [{ id: "test/paper", public_key: mine.key }]);
  assert.equal((await activate({ id: "test/paper", version: "7.0.0" })).status, 200);
  assert.equal(accentOf((await home()).html), ACCENT_B, "the zip's theme renders");

  const swapped = await post(zipOf(themeDoc("7.1.0", ACCENT_A), theirs));
  assert.deepEqual([swapped.status, swapped.json], [409, { error: "package.key_changed" }], swapped.text);
  const unsigned = await post(zipOf(themeDoc("7.1.0", ACCENT_A), null));
  assert.deepEqual([unsigned.status, unsigned.json], [409, { error: "package.key_changed" }], unsigned.text);
  const tampered = await post(zipOf(themeDoc("7.1.0", ACCENT_A), mine, (m) => m.map(([n, b]) => [n, n === MARKER_SHA ? "x" : b])));
  assert.deepEqual([tampered.status, tampered.json], [400, { error: "package.invalid", reason: "hash" }], tampered.text);
  // A zip that passes every zip rule but whose theme does not load: refused by the wasm's load.
  const broken = await post(zipOf(themeDoc("7.2.0", ACCENT_A, { api: { min: 2, max: 3 } }), mine));
  assert.deepEqual([broken.status, broken.json.error], [400, "package.invalid"], broken.text);
  assert.deepEqual(w.query("SELECT version FROM packages WHERE version LIKE '7.%' ORDER BY version").map((r) => r.version), ["7.0.0"]);
  assert.deepEqual(keys().filter((k) => k.startsWith("packages/theme/test/paper/7.") && !k.includes("/7.0.0-")), []);
  // Content-Length over the cap: answered before a byte of the body is read.
  const big = await post(Buffer.alloc(25 * 1024 * 1024 + 1));
  assert.deepEqual([big.status, big.json.error], [413, "api.body_too_large"]);
  assert.equal((await activate({ default: true })).status, 200);
});

test("the system log shows a theme change's package as written, not hidden as an email", async () => {
  assert.equal((await activate({ id: "test/paper", version: "1.1.0" })).status, 200);
  assert.equal((await activate({ id: "test/paper", version: "1.0.0" })).status, 200);
  const log = await call("GET", "/log?kind=theme.changed");
  assert.equal(log.status, 200, log.text);
  assert.equal(log.json.entries[0].subject, `test/paper@1.0.0#${h16(docA)}`);
  // Redaction runs when the line is written, so the stored text is what counts.
  const stored = w.query("SELECT detail FROM system_log WHERE kind = 'theme.changed' ORDER BY id DESC LIMIT 1")[0].detail;
  assert.equal(stored.split("\n")[0], `test/paper@1.0.0#${h16(docA)}`);
  assert.ok(!log.json.entries.some((e) => e.subject.includes("{redacted}")), JSON.stringify(log.json.entries.map((e) => e.subject)));
});


test("the editor's type sheet has one URL: a 304 for the same theme, the new sheet after an activation or a rollback", async () => {
  const sheetOf = (n) => `:root{--ty-measure:calc(${n} * var(--ty-size));}`;
  assert.equal((await putBlob(MARKER_CSS)).status, 204);
  const a = themeDoc("1.0.0", ACCENT_A, { editor: sheetOf(30), name: "ink" });
  const b = themeDoc("1.1.0", ACCENT_B, { editor: sheetOf(35), name: "ink" });
  for (const d of [a, b]) {
    const made = await install(d);
    assert.equal(made.status, 201, made.text);
  }
  const sheet = (etag) => fetch(`${w.url}/admin/editor-type.css`, { headers: etag ? { "if-none-match": etag } : {} });
  assert.equal((await activate({ id: "test/ink", version: "1.0.0" })).status, 200);
  const first = await sheet();
  const tagA = first.headers.get("etag");
  assert.equal(await first.text(), sheetOf(30));
  const same = await sheet(tagA);
  assert.equal(same.status, 304);
  assert.equal(await same.text(), "", "a 304 has no body");
  // A switch: the browser sends the last theme's validator to the same URL and gets the new sheet.
  assert.equal((await activate({ id: "test/ink", version: "1.1.0" })).status, 200);
  const switched = await sheet(tagA);
  assert.equal(switched.status, 200);
  assert.equal(await switched.text(), sheetOf(35));
  const tagB = switched.headers.get("etag");
  assert.notEqual(tagB, tagA);
  assert.equal((await sheet(tagB)).status, 304);
  // A rollback: the first theme's validator is good again.
  assert.equal((await activate({ id: "test/ink", version: "1.0.0" })).status, 200);
  assert.equal((await sheet(tagA)).status, 304);
  assert.equal((await sheet(tagB)).status, 200);
});
