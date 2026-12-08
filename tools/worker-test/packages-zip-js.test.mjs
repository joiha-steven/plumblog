// Package zips through the packages admin module (#456 step B; decisions 2026-12-08-package-zip
// and 2026-12-08-package-key-pin): zip_open and zip_post as the wasm calls them, the key pin, and
// the races between installs, against the in-memory D1 and R2 of package-bench.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";

import { minisignKey } from "./package-zip.mjs";
import { CSS, call, doc, fakeD1, fakeR2, install, keys, notBlobs, putBlob, quiet, sha, themeZip, versions, zipInstall } from "./package-bench.mjs";

test("zip: a signed zip pins its key; another key, no key or the document route is refused and stores nothing", async () => {
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  const [mine, theirs] = [minisignKey(), minisignKey()];
  const first = await zipInstall(b, themeZip("1.0.0", mine));
  assert.equal(first.status, 201, JSON.stringify(first.json));
  assert.equal(first.json.signed, true);
  assert.deepEqual(keys(b), [{ kind: "theme", id: "test/paper", public_key: mine.key }]);
  assert.ok(b.MEDIA.objects.has(`packages/blobs/${sha(CSS[0])}`));
  const stored = [...b.MEDIA.objects.keys()].sort();
  for (const [what, zip] of [["another key", themeZip("1.0.1", theirs, CSS[1])], ["no key", themeZip("1.0.1", null, CSS[1])]]) {
    const [r, log] = await quiet(() => zipInstall(b, zip));
    assert.deepEqual([r.status, r.json], [409, { error: "package.key_changed" }], what);
    assert.match(log[0], /^package\.key_changed: test\/paper: its key [0-9A-F]{16} signed it before and (key [0-9A-F]{16} signed this upload|this upload is not signed); nothing was stored$/, what);
    assert.deepEqual([...b.MEDIA.objects.keys()].sort(), stored, `${what}: not even its files`);
  }
  await putBlob(b, CSS[1]);
  const [viaDoc] = await quiet(() => install(b, doc("1.0.1", { assets: { "m.css": sha(CSS[1]) } })));
  assert.deepEqual([viaDoc.status, viaDoc.json], [409, { error: "package.key_changed" }]);
  assert.deepEqual(versions(b), [["1.0.0", 1]]);
  const again = await zipInstall(b, themeZip("1.0.1", mine, CSS[1]));
  assert.deepEqual([again.status, again.json.signed], [201, true]);
  assert.deepEqual(keys(b), [{ kind: "theme", id: "test/paper", public_key: mine.key }]);
});

test("zip: an unsigned zip of an unpinned id installs as signed: false, and pins nothing", async () => {
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  const r = await zipInstall(b, themeZip("1.0.0", null));
  assert.deepEqual([r.status, r.json.signed, r.json.version], [201, false, "1.0.0"]);
  assert.deepEqual(keys(b), []);
  const list = await call(b, "list");
  assert.deepEqual(list.json.packages.map((p) => [p.version, p.signed]), [["1.0.0", false]]);
  // A repeat of the same zip is the same row, as for a sent document.
  assert.deepEqual((await zipInstall(b, themeZip("1.0.0", null))).status, 201);
  assert.deepEqual(versions(b), [["1.0.0", 0]]);
});

test("zip: a zip that breaks a rule is refused with the rule's name and stores nothing", async () => {
  const key = minisignKey();
  const swap = (name, bytes) => (m) => m.map(([n, b]) => [n, n === name ? bytes : b]);
  const cases = [
    ["a file changed after signing", themeZip("1.0.0", key, CSS[0], swap(sha(CSS[0]), "e{}")), "hash"],
    ["a path trick", themeZip("1.0.0", key, CSS[0], (m) => [...m, ["../evil", "x"]]), "name"],
    ["signed for another version", themeZip("1.0.0", key, CSS[0], swap("SHA256SUMS.minisig", key.sign(Buffer.from(`${sha(doc("1.0.0", { assets: { "m.css": sha(CSS[0]) } }))}  package.json\n${sha(CSS[0])}  ${sha(CSS[0])}\n`), "package:test/paper\tversion:9.9.9"))), "comment"],
    ["a key without a signature", themeZip("1.0.0", key, CSS[0], (m) => m.filter(([n]) => n !== "SHA256SUMS.minisig")), "half_signed"],
    ["not a zip", Buffer.from("PK not really"), "not_zip"],
  ];
  for (const [what, zip, reason] of cases) {
    const b = { DB: fakeD1(), MEDIA: fakeR2() };
    const [r] = await quiet(() => zipInstall(b, zip));
    assert.deepEqual([r.status, r.json], [400, { error: "package.invalid", reason }], what);
    assert.deepEqual([b.MEDIA.objects.size, versions(b), keys(b)], [0, [], []], what);
  }
  // Past the cap: refused while streaming, before the zip is read.
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  const [big] = await quiet(() => zipInstall(b, Buffer.alloc(25 * 1024 * 1024 + 1)));
  assert.deepEqual([big.status, big.json], [413, { error: "api.body_too_large" }]);
  assert.equal(b.MEDIA.objects.size, 0);
});

test("zip_post: a key pinned while the theme loaded still wins, and the document is not left behind", async () => {
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  const [mine, theirs] = [minisignKey(), minisignKey()];
  const pin = () => b.DB.db.prepare("INSERT INTO package_keys (kind, id, key_id, public_key, pinned_at) VALUES ('theme', 'test/paper', 'AAAAAAAAAAAAAAAA', ?, 1)").run(theirs.key);
  const [r] = await quiet(() => zipInstall(b, themeZip("1.0.0", mine), async () => pin()));
  assert.deepEqual([r.status, r.json], [409, { error: "package.key_changed" }]);
  assert.deepEqual([notBlobs(b), versions(b)], [[], []]);
});

test("install: a D1 failure after the document is stored leaves no document behind", async () => {
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  await putBlob(b, CSS[0]);
  const prepare = b.DB.prepare;
  b.DB.prepare = (sql) => {
    const st = prepare(sql);
    if (!sql.startsWith("INSERT INTO packages")) return st;
    const failing = { bind: () => failing, all: st.all, run: async () => Promise.reject(new Error("D1 is down")) };
    return failing;
  };
  b.DB.batch = async () => Promise.reject(new Error("D1 is down"));
  const [r, log] = await quiet(() => install(b, doc("1.0.0", { assets: { "m.css": sha(CSS[0]) } })));
  assert.deepEqual([r.status, r.json], [500, { error: "store.failed" }]);
  assert.match(log[0], /D1 is down/);
  assert.deepEqual([notBlobs(b), versions(b)], [[], []]);
});

test("a pinned id is refused even for a version already installed; a signed copy of unsigned content pins its key", async () => {
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  const mine = minisignKey();
  assert.equal((await zipInstall(b, themeZip("1.0.0", mine))).status, 201);
  const [resent] = await quiet(() => install(b, doc("1.0.0", { assets: { "m.css": sha(CSS[0]) } })));
  assert.deepEqual([resent.status, resent.json], [409, { error: "package.key_changed" }], "the same version, unsigned");
  const c = { DB: fakeD1(), MEDIA: fakeR2() };
  assert.equal((await zipInstall(c, themeZip("1.0.0", null))).json.signed, false);
  const signed = await zipInstall(c, themeZip("1.0.0", mine));
  assert.deepEqual([signed.status, signed.json.signed], [201, true]);
  assert.deepEqual(keys(c), [{ kind: "theme", id: "test/paper", public_key: mine.key }]);
});

/** `b`'s next batch first runs `before` (another install committing in between). */
function beforeBatch(b, before) {
  const batch = b.DB.batch;
  b.DB.batch = async (stmts) => {
    b.DB.batch = batch;
    before();
    return batch(stmts);
  };
}
const rawRow = (b, hash, signed) =>
  b.DB.db.prepare("INSERT INTO packages (kind, id, version, hash, status, installed_at, signed) VALUES ('theme', 'test/paper', '1.0.0', ?, 'installed', 1, ?)").run(hash, signed);

test("zip_post: an unsigned row that lands first is never pinned beside; the same content is signed with it", async () => {
  const mine = minisignKey();
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  const [other] = await quiet(() => zipInstall(b, themeZip("1.0.0", mine), async () => beforeBatch(b, () => rawRow(b, "f".repeat(64), 0))));
  assert.deepEqual([other.status, other.json.error], [409, "store.conflict"]);
  assert.deepEqual(keys(b), [], "no key beside an unsigned row of other content");
  const c = { DB: fakeD1(), MEDIA: fakeR2() };
  const sameHash = JSON.parse(doc("1.0.0", { assets: { "m.css": sha(CSS[0]) } })).hash;
  const same = await zipInstall(c, themeZip("1.0.0", mine), async () => beforeBatch(c, () => rawRow(c, sameHash, 0)));
  assert.deepEqual([same.status, same.json.signed], [201, true]);
  assert.deepEqual(keys(c), [{ kind: "theme", id: "test/paper", public_key: mine.key }]);
});

test("install: two installs of the same content racing never leave a row without its document", async () => {
  const body = doc("1.0.0", { assets: { "m.css": sha(CSS[0]) } });
  const docKeys = (b) => notBlobs(b).filter((k) => k.endsWith(".json"));
  // This install's batch fails; the other one commits its row while this one deletes.
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  await putBlob(b, CSS[0]);
  b.DB.batch = async () => Promise.reject(new Error("D1 is down"));
  const del = b.MEDIA.delete;
  b.MEDIA.delete = async (k) => {
    await del(k);
    rawRow(b, JSON.parse(body).hash, 0);
  };
  const [lost] = await quiet(() => install(b, body));
  assert.equal(lost.status, 500);
  assert.deepEqual([versions(b), docKeys(b).length], [[["1.0.0", 0]], 1], "the row came: the document is back");
  // This install commits; the other one's delete lands after the commit.
  const c = { DB: fakeD1(), MEDIA: fakeR2() };
  await putBlob(c, CSS[0]);
  const batch = c.DB.batch;
  c.DB.batch = async (stmts) => {
    const out = await batch(stmts);
    for (const k of docKeys(c)) c.MEDIA.objects.delete(k);
    return out;
  };
  const won = await install(c, body);
  assert.equal(won.status, 201);
  assert.equal(docKeys(c).length, 1, "the winner puts its document back");
});

test("install: a retry of an installed version puts back a document that went missing", async () => {
  const b = { DB: fakeD1(), MEDIA: fakeR2() };
  await putBlob(b, CSS[0]);
  const body = doc("1.0.0", { assets: { "m.css": sha(CSS[0]) } });
  assert.equal((await install(b, body)).status, 201);
  const [key] = notBlobs(b);
  b.MEDIA.objects.delete(key);
  const again = await install(b, body);
  assert.equal(again.status, 201);
  assert.deepEqual(notBlobs(b), [key], "the document is back");
  assert.deepEqual(b.MEDIA.objects.get(key).bytes, body);
});
