// One-click install of the update the daily check found (docs/decisions/2026-12-10-package-update-install.md), through
// the real Worker: the check caches an offer from a publisher's index (a local stand-in: the test build moves every
// checked address onto PLUMBLOG_TEST_PACKAGE_BASE after the production address rules ran on it), and
// POST /api/v1/packages/update fetches that zip, holds it to the offer (sha256, size, id, version) and to the pinned key,
// installs it through the zip path and makes it active, the old version `previous`. Every refusal leaves the packages
// rows, the key pins and the site row as they were.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { createServer } from "node:http";
import { after, before, test } from "node:test";

import { startWorkers } from "./harness.mjs";
import { themeDoc } from "./package-theme.mjs";
import { minisignKey, packageZip } from "./package-zip.mjs";
import { contentVersion } from "./r2.mjs";
import { DAILY, cron, subrequests } from "./subreq.mjs";

const DAY = 86_400_000;
const T = Date.now();
const INDEX = "https://themes.example.com/paper/index.json";
const sha = (b) => createHash("sha256").update(b).digest("hex");
const OWNER_TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const OWNER = randomBytes(32).toString("base64url");
const WRITER = randomBytes(32).toString("base64url");
const seedSql = [
  "INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES " +
    `(1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}), (2, 'will', 'will', 'Will', 'writer', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 'boss', '${sha(OWNER_TOKEN)}', 'owner', ${T}, NULL, NULL);`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(OWNER)}', 1, ${T}, ${T + DAY}), ('${sha(WRITER)}', 2, ${T}, ${T + DAY});`,
].join("\n");

/** A publisher's server: `routes[path](req, res)`; every request path is kept in `hits`. */
async function publisher() {
  const hits = [];
  const routes = {};
  const server = createServer((req, res) => {
    hits.push(req.url);
    const handler = routes[req.url.split("?")[0]];
    if (handler) handler(req, res);
    else res.writeHead(404).end("no");
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  return { hits, routes, url: `http://127.0.0.1:${server.address().port}`, close: () => new Promise((done) => (server.closeAllConnections(), server.close(done))) };
}

const K = minisignKey();
const OTHER = minisignKey();
/** The `test/paper` zip at `version`, signed by `key` (null: unsigned); `id` overrides the document's id. */
function zip(version, key, { id } = {}) {
  const doc = themeDoc(version, { updateUrl: INDEX });
  if (id) doc.id = id;
  return packageZip(Buffer.from(JSON.stringify(doc)), [], key);
}
const serve = (bytes, headers = {}) => (_req, res) => res.writeHead(200, { "content-type": "application/zip", "content-length": bytes.length, ...headers }).end(bytes);
const offer = (version, bytes, extra = {}) => ({ version, url: `https://themes.example.com/paper/${version}.zip`, sha256: sha(bytes), size: bytes.length, api: { min: 1, max: 9 }, changelog: `Notes for ${version}.`, ...extra });

async function call(w, method, path, { session = OWNER, token, body, raw } = {}) {
  const headers = { origin: w.url };
  if (token) headers.authorization = `Bearer ${token}`;
  else if (session) headers.cookie = `__Host-plumblog_session=${session}`;
  if (body !== undefined) headers["content-type"] = "application/json";
  if (raw) headers["content-type"] = "application/zip";
  const res = await fetch(`${w.url}/api/v1${path}`, { method, headers, body: raw ?? (body === undefined ? undefined : JSON.stringify(body)) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}

/** A Worker with `test/paper` 1.0.0 installed from a zip signed by `key` (or unsigned) and active. */
async function site(w, pub, key) {
  const made = await call(w, "POST", "/packages/zip", { raw: zip("1.0.0", key) });
  assert.equal(made.status, 201, made.text);
  const on = await call(w, "PUT", "/packages/themes/active", { body: { id: "test/paper", version: "1.0.0" } });
  assert.equal(on.status, 200, on.text);
  let day = 0;
  let runs = 0;
  return {
    w,
    pub,
    /** Publishes `offers` in the index and runs the next day's check, so the cache holds the newest. */
    async publish(...offers) {
      pub.routes["/paper/index.json"] = (_req, res) => res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({ id: "test/paper", versions: offers }));
      await cron(w, DAILY + ++day * DAY);
      await subrequests(w, ++runs);
    },
    update: (body = { kind: "theme", id: "test/paper" }, opts = {}) => call(w, "POST", "/packages/update", { body, ...opts }),
    /** What a refusal must leave alone: the rows, the pins and the site's theme. */
    state: () => ({
      rows: w.query("SELECT id, version, hash, status, signed FROM packages ORDER BY version").map((r) => ({ ...r })),
      pins: w.query("SELECT id, public_key FROM package_keys").map((r) => ({ ...r })),
      site: w.query("SELECT theme_package FROM site WHERE id = 1")[0].theme_package,
    }),
  };
}

let signed, unsigned;
before(async () => {
  const [a, b] = [await publisher(), await publisher()];
  const [wa, wb] = await startWorkers([
    { seedSql, vars: { PLUMBLOG_TEST_PACKAGE_BASE: a.url } },
    { seedSql, vars: { PLUMBLOG_TEST_PACKAGE_BASE: b.url } },
  ]);
  signed = await site(wa, a, K);
  unsigned = await site(wb, b, null);
});
after(async () => {
  for (const s of [signed, unsigned]) await Promise.all([s?.w.stop(), s?.pub.close()]);
});

/** Asks for the update and expects `status` and `code` (and `reason`), with nothing changed. */
async function refused(s, status, code, reason, opts) {
  const before = s.state();
  const r = await s.update(opts?.body, opts);
  assert.equal(r.status, status, r.text);
  assert.equal(r.json.error, code, r.text);
  if (reason !== undefined) assert.equal(r.json.reason, reason, r.text);
  assert.deepEqual(s.state(), before, `${code}: nothing written`);
  return r;
}

test("without a cached update: package.no_update, and nothing is fetched", async () => {
  const hits = signed.pub.hits.length;
  await refused(signed, 409, "package.no_update");
  assert.equal(signed.pub.hits.length, hits);
});

test("only the owner's browser session may update: anonymous 401, writer 403, even the owner's token 403", async () => {
  const s = signed;
  await refused(s, 401, "auth.unauthenticated", undefined, { session: null });
  await refused(s, 403, "auth.forbidden", undefined, { session: WRITER });
  await refused(s, 403, "auth.forbidden", undefined, { session: null, token: OWNER_TOKEN });
});

test("the zip must match the offer's sha256 and size; nothing is written otherwise", async () => {
  const s = signed;
  const good = zip("1.1.0", K);
  s.pub.routes["/paper/1.1.0.zip"] = serve(good);
  await s.publish(offer("1.1.0", good, { sha256: "c".repeat(64) }));
  assert.equal(s.w.query("SELECT count(*) AS n FROM packages")[0].n, 1);
  await refused(s, 400, "package.invalid", "hash");
  await s.publish(offer("1.1.0", good, { size: good.length + 1 }));
  await refused(s, 400, "package.invalid", "size");
});

test("a zip signed by another key, or not signed, is refused for a pinned id: package.key_changed", async () => {
  const s = signed;
  for (const [what, bytes] of [["other key", zip("1.1.0", OTHER)], ["unsigned", zip("1.1.0", null)]]) {
    s.pub.routes["/paper/1.1.0.zip"] = serve(bytes);
    await s.publish(offer("1.1.0", bytes));
    const r = await refused(s, 409, "package.key_changed");
    assert.ok(r.json, what);
  }
});

test("an update that names another package id is refused", async () => {
  const s = signed;
  const bytes = zip("1.1.0", K, { id: "test/other" });
  s.pub.routes["/paper/1.1.0.zip"] = serve(bytes);
  await s.publish(offer("1.1.0", bytes));
  await refused(s, 400, "package.invalid", "id");
});

test("a redirect to a private address is never fetched", async () => {
  const s = signed;
  const bytes = zip("1.1.0", K);
  s.pub.routes["/paper/1.1.0.zip"] = (_req, res) => res.writeHead(302, { location: "https://127.0.0.1/paper/inside.zip" }).end();
  s.pub.routes["/paper/inside.zip"] = serve(bytes);
  await s.publish(offer("1.1.0", bytes));
  await refused(s, 502, "package.download_failed", "url_not_public");
  assert.ok(!s.pub.hits.includes("/paper/inside.zip"));
});

test("only the cached address is fetched: an address in the request body is never used", async () => {
  const s = signed;
  const hits = s.pub.hits.length;
  const r = await s.update({ kind: "theme", id: "test/paper", url: "https://evil.example/evil.zip" });
  assert.ok(r.status >= 400, r.text);
  assert.ok(!s.pub.hits.slice(hits).some((h) => h.includes("evil")), s.pub.hits.slice(hits).join());
});

// version-moves: PackageUpdateInstall
test("happy path: v1.1.0 signed by the pinned key, through a redirect to another public host, is installed and active; 1.0.0 is previous; rollback works", async () => {
  const s = signed;
  const bytes = zip("1.1.0", K);
  s.pub.routes["/paper/1.1.0.zip"] = (_req, res) => res.writeHead(302, { location: "https://cdn.example.net/files/paper-1.1.0.zip" }).end();
  s.pub.routes["/files/paper-1.1.0.zip"] = serve(bytes);
  await s.publish(offer("1.1.0", bytes));
  const listed = await call(s.w, "GET", "/packages");
  const v1 = listed.json.packages.find((p) => p.version === "1.0.0");
  assert.deepEqual(v1.update, { version: "1.1.0", size: bytes.length, changelog: "Notes for 1.1.0." });
  const before = contentVersion(s.w);
  const r = await s.update();
  assert.equal(r.status, 200, r.text);
  assert.ok(s.pub.hits.includes("/files/paper-1.1.0.zip"));
  const status = Object.fromEntries(r.json.packages.map((p) => [p.version, p.status]));
  assert.deepEqual(status, { "1.1.0": "active", "1.0.0": "previous" });
  assert.ok(r.json.packages.every((p) => p.update === undefined), "no update left to offer");
  assert.match(s.w.query("SELECT theme_package FROM site WHERE id = 1")[0].theme_package, /^test\/paper@1\.1\.0#/);
  assert.ok(contentVersion(s.w) > before, "pages roll over");
  const log = s.w.query("SELECT kind, detail FROM system_log WHERE kind = 'theme.changed' ORDER BY id DESC LIMIT 1")[0];
  assert.match(String(log.detail), /update/);
  // The cache still names 1.0.0: it is stale now, and asking again changes nothing.
  await refused(s, 409, "package.no_update");
  const back = await call(s.w, "PUT", "/packages/themes/active", { body: { id: "test/paper", version: "1.0.0" } });
  assert.equal(back.status, 200, back.text);
  assert.deepEqual(Object.fromEntries(back.json.packages.map((p) => [p.version, p.status])), { "1.1.0": "previous", "1.0.0": "active" });
});

test("an unsigned package: refused until the owner accepts; nothing is fetched before", async () => {
  const s = unsigned;
  const bytes = zip("1.1.0", null);
  s.pub.routes["/paper/1.1.0.zip"] = serve(bytes);
  await s.publish(offer("1.1.0", bytes));
  await refused(s, 409, "package.update_unsigned");
  assert.ok(!s.pub.hits.includes("/paper/1.1.0.zip"), "not downloaded before the owner says yes");
  const r = await s.update({ kind: "theme", id: "test/paper", accept_unsigned: true });
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(Object.fromEntries(r.json.packages.map((p) => [p.version, [p.status, p.signed]])), { "1.1.0": ["active", false], "1.0.0": ["previous", false] });
});

test("a zip whose document says another version than the offer is refused", async () => {
  const s = signed;
  const bytes = zip("1.2.0", K);
  s.pub.routes["/paper/1.1.0.zip"] = serve(bytes);
  await s.publish(offer("1.1.0", bytes));
  await refused(s, 400, "package.invalid", "version");
});

test("an answer without a Content-Length is refused before its body is read", async () => {
  const s = signed;
  const bytes = zip("1.1.0", K);
  s.pub.routes["/paper/1.1.0.zip"] = (_req, res) => {
    res.writeHead(200, { "content-type": "application/zip" });
    res.write(bytes);
    res.end();
  };
  await s.publish(offer("1.1.0", bytes));
  await refused(s, 502, "package.download_failed", "no_length");
});

test("a plugin update is not offered yet: no_update, nothing fetched", async () => {
  const hits = signed.pub.hits.length;
  await refused(signed, 409, "package.no_update", undefined, { body: { kind: "plugin", id: "acme/lightbox" } });
  assert.equal(signed.pub.hits.length, hits);
});

test("two updates at once install the version once: one answers 200, the other changes nothing", async () => {
  const s = signed;
  const bytes = zip("1.2.0", K);
  s.pub.routes["/paper/1.2.0.zip"] = serve(bytes);
  await s.publish(offer("1.2.0", bytes));
  const before = contentVersion(s.w);
  const both = await Promise.all([s.update(), s.update()]);
  const codes = both.map((r) => r.status).sort();
  assert.ok(codes[0] === 200 && (codes[1] === 200 || codes[1] === 409), `statuses ${codes}`);
  const rows = s.w.query("SELECT version, status FROM packages WHERE id = 'test/paper' ORDER BY version").map((r) => [r.version, r.status]);
  assert.deepEqual(rows.filter(([v]) => v === "1.2.0"), [["1.2.0", "active"]], "one 1.2.0 row, active");
  assert.equal(rows.filter(([, st]) => st === "active").length, 1, "one active version");
  assert.equal(rows.filter(([, st]) => st === "previous").length, 1, "one previous version");
  assert.equal(contentVersion(s.w), before + 1, "pages roll over once");
});

test("a body shorter than its declared Content-Length is refused and nothing is written", async () => {
  const s = signed;
  const bytes = zip("1.3.0", K);
  s.pub.routes["/paper/1.3.0.zip"] = (_req, res) => {
    // Raw socket: the connection ends after half the body the header promised.
    res.socket.write(`HTTP/1.1 200 OK\r\ncontent-type: application/zip\r\ncontent-length: ${bytes.length}\r\n\r\n`);
    res.socket.end(bytes.subarray(0, bytes.length >> 1));
  };
  await s.publish(offer("1.3.0", bytes));
  const r = await s.update();
  assert.ok(r.status >= 400, r.text);
  assert.ok(!s.state().rows.some((x) => x.version === "1.3.0"), "no 1.3.0 row");
});

test("bytes sent beyond the declared Content-Length are never read: exactly the offered zip is installed", async () => {
  const s = signed;
  const bytes = zip("1.3.0", K);
  s.pub.routes["/paper/1.3.0.zip"] = (_req, res) => {
    res.socket.write(`HTTP/1.1 200 OK\r\ncontent-type: application/zip\r\ncontent-length: ${bytes.length}\r\n\r\n`);
    res.socket.end(Buffer.concat([bytes, Buffer.alloc(4096, 1)]));
  };
  await s.publish(offer("1.3.0", bytes));
  const r = await s.update();
  assert.equal(r.status, 200, r.text);
  assert.equal(r.json.packages.find((p) => p.version === "1.3.0").status, "active");
});

test("anonymity mode: no update is installed, and nothing is fetched from the publisher", async () => {
  const s = signed;
  const on = await call(s.w, "PUT", "/settings/anonymity", { body: { value: true } });
  assert.equal(on.status, 204, on.text);
  const hits = s.pub.hits.length;
  await refused(s, 409, "settings.anonymity_on");
  assert.equal(s.pub.hits.length, hits, "the publisher saw nothing");
});
