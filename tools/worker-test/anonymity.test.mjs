// Anonymity mode (docs/decisions/2026-12-05-anonymity-mode.md) through the real Worker and local
// D1: only an owner session may switch it, and only to true or false; switching on sweeps what
// was stored while off; while on, sign-ins are not logged, a revoked token is deleted, the zone
// is refused and the site runs on UTC, public dates state the day only and uploads lose every
// metadata block and their name; the daily run sweeps leftovers inside its budget; switching
// off brings nothing back and the normal rules apply again.
import assert from "node:assert/strict";
import { createHash, generateKeyPairSync, randomBytes, sign } from "node:crypto";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";
import { PASSWORD_HASH, withProof } from "./owner-proof.mjs";
import { r2 } from "./r2.mjs";
import { DAILY, assertWithinBudget, cron, jobRuns } from "./subreq.mjs";

const DAY = 86_400_000;
const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const SESSION = randomBytes(32).toString("base64url");
const WRITER = randomBytes(32).toString("base64url");
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
// 2024-12-31 20:00:00 UTC: already 2025-01-01 in Ho Chi Minh City.
const LATE = Date.UTC(2024, 11, 31, 20, 0);
const fixture = (n) => readFileSync(new URL(`./fixtures/gps/${n}`, import.meta.url));

let w;
before(async () => {
  w = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, bio, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', '', 'owner', ${PASSWORD_HASH}, NULL, ${T}, ${T}),
        (2, 'wren', 'wren', 'Wren', '', 'writer', NULL, NULL, ${T}, ${T});
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(SESSION)}', 1, ${T}, ${T + DAY}), ('${sha(WRITER)}', 2, ${T}, ${T + DAY});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (1, 1, 'boss', '${sha(TOKEN)}', 'owner', ${T}, NULL, NULL),
        (2, 1, 'old', 'old-hash', 'owner', ${T}, NULL, ${T}),
        (3, 1, 'spare', 'spare-hash', 'writer', ${T}, NULL, NULL);
      INSERT INTO invites (id, code_hash, role, created_by, created_at, expires_at, used_at, used_by) VALUES
        (1, 'used', 'writer', 1, ${T}, ${T + DAY}, ${T}, 2),
        (2, 'open', 'writer', 1, ${T}, ${T + DAY}, NULL, NULL);
      INSERT INTO passkeys (id, user_id, credential_id, public_key, sign_count, name, created_at, last_used_at) VALUES
        (1, 1, 'cred', 'pk', 3, 'Olga''s phone', ${T}, ${T});
      INSERT INTO system_log (at_ms, request_id, kind, actor_id, detail) VALUES
        (${T - 10 * DAY}, 'old', 'system.deploy', NULL, 'old'),
        (${T - DAY}, 'in', 'auth.sign_in', 1, 'password'),
        (${T - DAY}, 'dep', 'system.deploy', NULL, 'recent');
      INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) VALUES
        (11, 'post', 11, 'en', 'late', 'published', ${LATE}, 1, 'Late', 'x', '<p>x</p>', ${LATE}, ${LATE});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('site_timezone', '"Asia/Ho_Chi_Minh"', ${T});`,
  });
});
after(async () => {
  await w?.stop();
});

const call = async (method, path, { body, auth = "session", raw } = {}) => {
  const headers = { origin: w.url };
  if (auth === "session") headers.cookie = `__Host-plumblog_session=${SESSION}`;
  if (auth === "writer") headers.cookie = `__Host-plumblog_session=${WRITER}`;
  if (auth === "token") headers.authorization = `Bearer ${TOKEN}`;
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(`${w.url}${path}`, { method, headers, body: raw ?? (body === undefined ? undefined : JSON.stringify(body)) });
  const text = await res.text();
  let json = null;
  try {
    json = text ? JSON.parse(text) : null;
  } catch {}
  return { status: res.status, json, text };
};
const ANON = "/api/v1/settings/anonymity";
const setAnon = (value, auth = "session") => call("PUT", ANON, { body: withProof(ANON, { value }), auth });
const page = async (path) => (await fetch(`${w.url}${path}`)).text();
const kinds = () => w.query("SELECT kind FROM system_log ORDER BY id").map((r) => r.kind);
// A failed password sign-in: logged as auth.sign_in_failed while the mode is off.
const badSignIn = () => call("POST", "/api/auth/login", { body: { login: "nobody", password: randomBytes(32).toString("base64url") }, auth: null });

test("off: public dates keep the instant and the zone moves the shown day", async () => {
  assert.match(await page("/feed.xml"), /2024-12-31T20:00:00Z/);
  assert.match(await page("/late"), /<time datetime="2025-01-01">/, "the stored zone is used");
});

test("only an owner session switches it, and only to true or false", async () => {
  const byToken = await setAnon(true, "token");
  assert.equal(byToken.status, 403, byToken.text);
  for (const bad of ["true", 1, null, "on", {}]) {
    const r = await setAnon(bad);
    assert.equal(r.status, 400, JSON.stringify(bad));
  }
  assert.deepEqual(w.query("SELECT value_json FROM settings WHERE key = 'anonymity'"), []);
});

test("a writer session cannot turn the mode on or off", async () => {
  for (const value of [true, false]) {
    const r = await setAnon(value, "writer");
    assert.equal(r.status, 403, `${value}: ${r.text}`);
  }
  assert.equal((await call("DELETE", "/api/v1/settings/anonymity", { auth: "writer" })).status, 403);
  assert.deepEqual(w.query("SELECT value_json FROM settings WHERE key = 'anonymity'"), []);
});

test("turning the mode on needs the password as well as the session; without it nothing is erased", async () => {
  const state = () => ["settings", "api_tokens", "invites", "passkeys", "system_log"].map((t) => w.query(`SELECT * FROM ${t}`).filter((r) => r.kind !== "auth.sign_in_failed"));
  const before = state();
  const bare = await call("PUT", ANON, { body: { value: true } });
  assert.equal(bare.status, 403, bare.text);
  assert.deepEqual(bare.json, { error: "auth.reauth_required" });
  const wrong = await call("PUT", ANON, { body: { value: true, current_password: randomBytes(32).toString("base64url") } });
  assert.equal(wrong.status, 401, wrong.text);
  assert.deepEqual(wrong.json, { error: "auth.invalid_credentials" });
  assert.deepEqual(state(), before);
  // A token holds no proof: it stays refused whatever it sends.
  assert.deepEqual((await setAnon(true, "token")).json, { error: "auth.forbidden" });
  // Off, and back to the default, take nothing away: no question.
  assert.equal((await call("PUT", ANON, { body: { value: false } })).status, 204);
  assert.equal((await call("DELETE", ANON)).status, 204);
});

test("switching on sweeps what was stored while off", async () => {
  const before = kinds().length;
  const r = await setAnon(true);
  assert.equal(r.status, 204, r.text);
  assert.deepEqual(w.query("SELECT key FROM settings WHERE key = 'site_timezone'"), [], "zone deleted");
  assert.deepEqual(w.query("SELECT id FROM api_tokens ORDER BY id").map((x) => x.id), [1, 3], "revoked token deleted");
  assert.deepEqual(w.query("SELECT code_hash FROM invites").map((x) => x.code_hash), ["open"], "used invite deleted");
  assert.deepEqual(w.query("SELECT name, last_used_at, sign_count FROM passkeys"), [{ name: "", last_used_at: null, sign_count: 3 }]);
  const left = kinds();
  assert.ok(!left.includes("auth.sign_in"), "sign-in entry deleted");
  assert.ok(left.length <= before + 1, `${left}`);
  assert.equal(w.query("SELECT count(*) AS n FROM system_log WHERE detail LIKE 'old%'")[0].n, 0, "entry older than 7 days deleted");
  assert.equal(w.query("SELECT count(*) AS n FROM system_log WHERE request_id = 'dep'")[0].n, 1, "a recent entry stays");
  // The change itself is logged by key, never a value.
  const entry = w.query("SELECT detail FROM system_log WHERE kind = 'content.changed' ORDER BY id DESC LIMIT 1")[0].detail;
  assert.match(entry, /anonymity/);
  assert.doesNotMatch(entry, /true/);
});

test("turning it on when it is on already asks again", async () => {
  const wrong = randomBytes(32).toString("base64url");
  for (const [proof, status, error] of [[{}, 403, "auth.reauth_required"], [{ current_password: wrong }, 401, "auth.invalid_credentials"]]) {
    const r = await call("PUT", ANON, { body: { value: true, ...proof } });
    assert.equal(r.status, status, r.text);
    assert.deepEqual(r.json, { error });
  }
  const r = await setAnon(true);
  assert.equal(r.status, 204, r.text);
  assert.equal(w.query("SELECT value_json FROM settings WHERE key = 'anonymity'")[0].value_json, "true");
});

test("on: no sign-in is logged, a revoked token is deleted, the zone is refused", async () => {
  const before = kinds().length;
  assert.equal((await badSignIn()).status, 401);
  assert.equal(kinds().length, before, "auth.sign_in_failed not stored");
  const revoke = await call("DELETE", "/api/auth/tokens/3");
  assert.equal(revoke.status, 204, revoke.text);
  assert.deepEqual(w.query("SELECT id FROM api_tokens WHERE id = 3"), [], "revoking deletes");
  const zone = await call("PUT", "/api/v1/settings/site_timezone", { body: { value: "Asia/Ho_Chi_Minh" } });
  assert.equal(zone.status, 409, zone.text);
  assert.equal(zone.json.error, "settings.anonymity_on");
  assert.deepEqual(w.query("SELECT key FROM settings WHERE key = 'site_timezone'"), []);
  // A token still works for everything else, and still cannot switch the mode off.
  assert.equal((await call("GET", "/api/v1/settings", { auth: "token" })).status, 200);
  assert.equal((await setAnon(false, "token")).status, 403);
  assert.equal((await setAnon(false, "writer")).status, 403, "a writer cannot turn it off");
  assert.equal(w.query("SELECT value_json FROM settings WHERE key = 'anonymity'")[0].value_json, "true");
});

test("on: the site runs on UTC and public dates state the day only", async () => {
  // A zone row that survived (written past the trigger, as an older Worker would) is ignored.
  w.exec("DROP TRIGGER settings_zone_anonymity_insert");
  w.exec(`INSERT INTO settings (key, value_json, updated_at) VALUES ('site_timezone', '"Asia/Ho_Chi_Minh"', ${T}); UPDATE site SET content_version = content_version + 1`);
  const post = await page("/late");
  assert.match(post, /<time datetime="2024-12-31">/, "UTC day");
  assert.match(post, /"datePublished":"2024-12-31T00:00:00Z"/);
  assert.match(post, /article:published_time" content="2024-12-31T00:00:00Z"/);
  for (const path of ["/feed.xml", "/rss.xml", "/feed.json", "/sitemap.xml", "/late"]) {
    const body = await page(path);
    assert.doesNotMatch(body, /20:00:00|T20:00/, `${path} keeps the time`);
  }
  assert.match(await page("/feed.xml"), /<published>2024-12-31T00:00:00Z<\/published>/);
  assert.match(await page("/rss.xml"), /<pubDate>Tue, 31 Dec 2024 00:00:00 \+0000<\/pubDate>/);
  assert.match(await page("/feed.json"), /"date_published":"2024-12-31T00:00:00Z"/);
  assert.match(await page("/sitemap.xml"), /<lastmod>2024-12-31T00:00:00Z<\/lastmod>/);
});

test("on: an upload loses every metadata block and its name", async () => {
  const photo = fixture("photo.jpg");
  assert.ok(photo.includes(Buffer.from("Exif")), "the fixture has EXIF");
  const q = new URLSearchParams({ name: "IMG_2041 Olga holiday.jpg", mime: "image/jpeg", width: 64, height: 48 });
  const res = await fetch(`${w.url}/api/v1/media?${q}`, { method: "POST", headers: { origin: w.url, cookie: `__Host-plumblog_session=${SESSION}` }, body: photo });
  const json = await res.json();
  assert.equal(res.status, 201, JSON.stringify(json));
  const name = json.src.split("/").pop();
  assert.match(name, /^[0-9a-f]{16}\.jpg$/, "random name");
  const key = w.query(`SELECT r2_key FROM media WHERE id = ${json.id}`)[0].r2_key;
  // The folder is random base64url and may spell anything ("IMg" once failed this); the name is what
  // must not carry the upload's own name.
  assert.doesNotMatch(key.split("/").pop(), /img|olga|holiday/i);
  const stored = Buffer.from(await (await fetch(`${w.url}/api/v1/media/${json.id}/original`, { headers: { origin: w.url, cookie: `__Host-plumblog_session=${SESSION}` } })).arrayBuffer());
  for (const tell of ["Fixture", "http://ns.adobe.com", "GPS"]) assert.ok(!stored.includes(Buffer.from(tell)), `${tell} left`);
  // Only the minimal orientation block may remain: one IFD0 entry.
  const exif = stored.indexOf(Buffer.from("Exif\0\0"));
  if (exif >= 0) {
    const tiff = exif + 6;
    const le = stored.readUInt16BE(tiff) === 0x4949;
    const ifd = tiff + (le ? stored.readUInt32LE(tiff + 4) : stored.readUInt32BE(tiff + 4));
    assert.equal(le ? stored.readUInt16LE(ifd) : stored.readUInt16BE(ifd), 1, "one EXIF entry");
  }
});

// A rotated WebP keeps its orientation and nothing else: the photo is not shown sideways.
test("on: a rotated WebP keeps only its orientation", async () => {
  const photo = fixture("photo.webp");
  const q = new URLSearchParams({ name: "turned.webp", mime: "image/webp", width: 64, height: 48 });
  const auth = { origin: w.url, cookie: `__Host-plumblog_session=${SESSION}` };
  const res = await fetch(`${w.url}/api/v1/media?${q}`, { method: "POST", headers: auth, body: photo });
  const json = await res.json();
  assert.equal(res.status, 201, JSON.stringify(json));
  const stored = Buffer.from(await (await fetch(`${w.url}/api/v1/media/${json.id}/original`, { headers: auth })).arrayBuffer());
  for (const tell of ["Fixture", "http://ns.adobe.com", "GPS"]) assert.ok(!stored.includes(Buffer.from(tell)), `${tell} left`);
  // One EXIF chunk: a big-endian TIFF with one IFD0 entry, Orientation (0x0112) = 6.
  const at = stored.indexOf(Buffer.from("EXIF"));
  assert.ok(at > 0, "an EXIF chunk is kept for the orientation");
  assert.equal(stored.indexOf(Buffer.from("EXIF"), at + 4), -1, "only one");
  const tiff = at + 8;
  assert.equal(stored.toString("latin1", tiff, tiff + 2), "MM");
  const ifd = tiff + stored.readUInt32BE(tiff + 4);
  assert.equal(stored.readUInt16BE(ifd), 1, "one entry");
  assert.equal(stored.readUInt16BE(ifd + 2), 0x0112);
  assert.equal(stored.readUInt16BE(ifd + 10), 6);
  assert.equal(stored[20] & 0x08, 0x08, "the VP8X EXIF flag is set");
  assert.equal(stored.readUInt32LE(4), stored.length - 8, "RIFF size");
});

// Stripped files still draw the same picture: decoded with Pillow (avifdec for AVIF, to Y4M,
// which holds pixels only), input and stored output must match. A strict decoder must not
// refuse them either (libavif refused an AVIF whose Exif item was zeroed: "Invalid Exif payload").
// In CI a missing decoder is a failure; the workflow installs both.
const PIXELS = `import sys
from PIL import Image
a, b = (Image.open(p) for p in sys.argv[1:3])
assert a.size == b.size, (a.size, b.size)
assert list(a.convert("RGB").getdata()) == list(b.convert("RGB").getdata()), "pixels differ"
`;
function sameDrawing(file, input, output) {
  const dir = mkdtempSync(join(tmpdir(), "anon-"));
  const [a, b] = [input, output].map((bytes, i) => {
    const p = join(dir, `${i}-${file}`);
    writeFileSync(p, bytes);
    return p;
  });
  const missing = (what) => {
    assert.ok(!process.env.CI, `${what} is not installed, and CI must decode`);
    console.log(`anonymity: ${file}: decode check skipped, ${what} is not installed`);
  };
  if (file.endsWith(".avif")) {
    const outs = [a, b].map((p) => {
      const y4m = `${p}.y4m`;
      const d = spawnSync("avifdec", [p, y4m]);
      return d.error ? null : { status: d.status, err: String(d.stderr) + String(d.stdout), y4m };
    });
    if (outs.includes(null)) return missing("avifdec");
    for (const o of outs) assert.equal(o.status, 0, `avifdec refused: ${o.err}`);
    assert.ok(readFileSync(outs[0].y4m).equals(readFileSync(outs[1].y4m)), "decoded pixels differ");
    return;
  }
  const r = spawnSync("python3", ["-c", PIXELS, a, b]);
  if (r.status === 1 && /No module named 'PIL'/.test(String(r.stderr))) return missing("Pillow");
  assert.equal(r.status, 0, String(r.stderr));
}

for (const [file, mime] of [["photo.jpg", "image/jpeg"], ["photo.png", "image/png"], ["photo.webp", "image/webp"], ["photo.avif", "image/avif"], ["photo-xmp.jpg", "image/jpeg"]]) {
  test(`on: ${file} is stripped and still draws the same picture`, async () => {
    const body = fixture(file);
    const q = new URLSearchParams({ name: `same-${file}`, mime, width: 64, height: 48 });
    const auth = { origin: w.url, cookie: `__Host-plumblog_session=${SESSION}` };
    const res = await fetch(`${w.url}/api/v1/media?${q}`, { method: "POST", headers: auth, body });
    const json = await res.json();
    assert.equal(res.status, 201, JSON.stringify(json));
    const out = Buffer.from(await (await fetch(`${w.url}/api/v1/media/${json.id}/original`, { headers: auth })).arrayBuffer());
    assert.ok(!out.equals(body), "something was removed");
    for (const tell of ["Fixture", "xmpmeta", "GPS"]) assert.ok(!out.includes(Buffer.from(tell)), `${tell} left`);
    sameDrawing(file, body, out);
  });
}

test("the daily run sweeps leftovers inside its budget", async () => {
  w.exec(
    `INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (9, 1, 'late', 'late-hash', 'owner', ${T}, NULL, ${T});
     INSERT INTO system_log (at_ms, request_id, kind, actor_id, detail) VALUES (${T - DAY}, 'in2', 'auth.sign_in', 1, 'x');`,
  );
  // The trigger deleted the revoked row as it was written: put one back past it, as an older Worker would.
  w.exec("DROP TRIGGER api_tokens_anonymity");
  w.exec(`INSERT OR REPLACE INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (9, 1, 'late', 'late-hash', 'owner', ${T}, NULL, ${T})`);
  assert.equal(w.query("SELECT count(*) AS n FROM api_tokens WHERE id = 9")[0].n, 1);
  await cron(w, DAILY);
  assert.equal(w.query("SELECT count(*) AS n FROM api_tokens WHERE id = 9")[0].n, 0, "revoked token swept");
  assert.equal(w.query("SELECT count(*) AS n FROM system_log WHERE request_id = 'in2'")[0].n, 0, "sign-in swept");
  assert.deepEqual(w.query("SELECT key FROM settings WHERE key = 'site_timezone'"), [], "zone swept");
  const runs = assertWithinBudget(jobRuns(w, "anonymity.sweep"), "anonymity.sweep");
  assert.equal(runs.length, 1);
});

test("switching off brings nothing back, and the normal rules apply again", async () => {
  assert.equal((await setAnon(false)).status, 204);
  assert.deepEqual(w.query("SELECT name, last_used_at FROM passkeys"), [{ name: "", last_used_at: null }]);
  assert.deepEqual(w.query("SELECT code_hash FROM invites").map((x) => x.code_hash), ["open"]);
  const before = kinds().length;
  await badSignIn();
  assert.equal(kinds().length, before + 1, "sign-in failures are logged again");
  assert.equal(kinds().at(-1), "auth.sign_in_failed");
  const zone = await call("PUT", "/api/v1/settings/site_timezone", { body: { value: "Asia/Ho_Chi_Minh" } });
  assert.equal(zone.status, 204, zone.text);
  assert.match(await page("/feed.xml"), /2024-12-31T20:00:00Z/, "instants again");
});

// Dedupe by hash must not hand back, while on, a row stored while off: it keeps its real name and
// its camera EXIF. The bytes stored while off (GPS gone, EXIF kept) are uploaded again with their
// hash, which is exactly the row's `sha256`.
test("on: the same bytes as an upload made while off are stored again, stripped; a second upload dedupes to that copy", async () => {
  const upload = (raw, name) => {
    const q = new URLSearchParams({ name, mime: "image/jpeg", width: 64, height: 48, sha256: sha(raw) });
    return call("POST", `/api/v1/media?${q}`, { raw });
  };
  const original = async (id) => Buffer.from(await (await fetch(`${w.url}/api/v1/media/${id}/original`, { headers: { origin: w.url, cookie: `__Host-plumblog_session=${SESSION}` } })).arrayBuffer());
  const rowOf = (id) => w.query(`SELECT r2_key, sha256, stripped FROM media WHERE id = ${id}`)[0];
  assert.equal((await setAnon(false)).status, 204);
  const off = await upload(fixture("photo.jpg"), "IMG_7 Olga camera.jpg");
  assert.equal(off.status, 201, off.text);
  const kept = await original(off.json.id);
  assert.ok(kept.includes(Buffer.from("Fixture")), "the camera EXIF stays while off");
  assert.equal(rowOf(off.json.id).sha256, sha(kept));
  assert.equal(rowOf(off.json.id).stripped, 0);
  assert.equal((await setAnon(true)).status, 204);
  const on = await upload(kept, "IMG_8 Olga again.jpg");
  assert.equal(on.status, 201, `a new row, not the one stored while off: ${on.text}`);
  assert.notEqual(on.json.id, off.json.id);
  assert.equal(rowOf(on.json.id).stripped, 1);
  assert.match(on.json.src.split("/").pop(), /^[0-9a-f]{16}\.jpg$/, "random name");
  // The key's folder is random base64url and may spell anything; the file name may not.
  assert.match(rowOf(on.json.id).r2_key, /\/[0-9a-f]{16}\.jpg$/, "random name in the key");
  assert.ok(!(await original(on.json.id)).includes(Buffer.from("Fixture")), "no camera EXIF in the stored bytes");
  const again = await upload(kept, "IMG_9 Olga third.jpg");
  assert.equal(again.status, 200, again.text);
  assert.equal(again.json.id, on.json.id, "dedupes to the stripped copy");
  assert.equal((await setAnon(false)).status, 204);
});

// Bytes with nothing to strip keep their hash when stripped, so the row stored while off and the
// stripped copy share (uploader, sha256): the unique index tells them apart by `stripped`, and a
// retry while on must find the stripped copy instead of storing yet another row and object.
test("on: a retry of bytes with nothing to strip, first stored while off, dedupes to one stripped copy", async () => {
  // photo.jpg without its EXIF block (APP1): JFIF and pixel data only.
  const jpg = fixture("photo.jpg");
  const parts = [jpg.subarray(0, 2)];
  let i = 2;
  while (jpg[i + 1] !== 0xda) {
    const end = i + 2 + jpg.readUInt16BE(i + 2);
    if (jpg[i + 1] !== 0xe1) parts.push(jpg.subarray(i, end));
    i = end;
  }
  parts.push(jpg.subarray(i));
  const plain = Buffer.concat(parts);
  const upload = (name) => {
    const q = new URLSearchParams({ name, mime: "image/jpeg", width: 64, height: 48, sha256: sha(plain) });
    return call("POST", `/api/v1/media?${q}`, { raw: plain });
  };
  const rowOf = (id) => w.query(`SELECT r2_key, sha256, stripped FROM media WHERE id = ${id}`)[0];
  const objects = () => r2(w, (db) => db.prepare("SELECT COUNT(*) AS n FROM _mf_objects WHERE key LIKE 'media/%'").get().n, 0);
  assert.equal((await setAnon(false)).status, 204);
  const off = await upload("IMG_20 Olga plain.jpg");
  assert.equal(off.status, 201, off.text);
  assert.equal(rowOf(off.json.id).sha256, sha(plain), "nothing to strip while off: stored as sent");
  assert.equal((await setAnon(true)).status, 204);
  const before = objects();
  const on = await upload("IMG_21 Olga plain.jpg");
  assert.equal(on.status, 201, `a new row, not the one stored while off: ${on.text}`);
  assert.notEqual(on.json.id, off.json.id);
  const again = await upload("IMG_22 Olga plain.jpg");
  assert.equal(again.json.id, on.json.id, `the retry dedupes to the stripped copy: ${again.text}`);
  assert.equal(again.status, 200, again.text);
  assert.equal(objects(), before + 1, "one new R2 object for both uploads");
  const row = rowOf(on.json.id);
  assert.equal(row.stripped, 1);
  assert.equal(row.sha256, sha(plain), "the stripped copy keeps its real hash");
  const file = (key) => key.split("/").pop();
  assert.match(file(row.r2_key), /^[0-9a-f]{16}\.jpg$/, "random name");
  assert.notEqual(file(row.r2_key), file(rowOf(off.json.id).r2_key));
  assert.equal((await setAnon(false)).status, 204);
});

test("the stripped marker: 1 only for files stripped while the mode is on; a size added while off resets it", async () => {
  const photo = fixture("photo.jpg");
  const webp = fixture("photo.webp");
  const avif = fixture("photo.avif");
  const strippedOf = (id) => w.query(`SELECT stripped FROM media WHERE id = ${id}`)[0].stripped;
  const upload = async () => {
    const up = await call("POST", "/api/v1/media?" + new URLSearchParams({ name: "marker.jpg", mime: "image/jpeg", width: 64, height: 48 }), { raw: photo });
    assert.equal(up.status, 201, up.text);
    return up.json.id;
  };
  const size = async (id, raw, mime) => {
    const q = new URLSearchParams({ mime, width: 64, height: 48, sha256: sha(raw) });
    const v = await call("POST", `/api/v1/media/${id}/variants?${q}`, { raw });
    assert.equal(v.status, 201, v.text);
  };
  assert.equal((await setAnon(false)).status, 204);
  const off = await upload();
  assert.equal(strippedOf(off), 0, "an upload while off is not marked");
  assert.equal((await setAnon(true)).status, 204);
  await size(off, webp, "image/webp");
  assert.equal(strippedOf(off), 0, "a size stripped while on does not clean the original");
  const on = await upload();
  assert.equal(strippedOf(on), 1, "an upload while on is marked in its insert");
  await size(on, webp, "image/webp");
  assert.equal(strippedOf(on), 1, "a size added while on keeps the mark");
  assert.equal((await setAnon(false)).status, 204);
  await size(on, avif, "image/avif");
  assert.equal(strippedOf(on), 0, "a size added while off resets the mark");
});

// `blog media clean` (the CLI) works from this count; it replaces the old media-clean status route.
test("GET /api/v1/media/uncleaned: 409 while the mode is off, owner only, counts old images only", async () => {
  const left = () => call("GET", "/api/v1/media/uncleaned");
  const upload = (name, fix, mime) => call("POST", "/api/v1/media?" + new URLSearchParams({ name, mime, width: 64, height: 48 }), { raw: fixture(fix) });
  assert.equal((await setAnon(false)).status, 204);
  const off = await left();
  assert.equal(off.status, 409, off.text);
  assert.deepEqual(off.json, { error: "media.anonymity_off" });
  // A name of 16 hex characters looks like an upload made under the mode, but the mark decides.
  assert.equal((await upload("0123456789abcdef.jpg", "photo.jpg", "image/jpeg")).status, 201);
  assert.equal((await upload("fedcba9876543210.png", "plain.png", "image/png")).status, 201);
  assert.equal((await setAnon(true)).status, 204);
  const writer = await call("GET", "/api/v1/media/uncleaned", { auth: "writer" });
  assert.equal(writer.status, 403, writer.text);
  const before = await left();
  assert.equal(before.status, 200, before.text);
  assert.deepEqual(Object.keys(before.json), ["left"]);
  assert.equal(before.json.left, w.query("SELECT COUNT(*) AS n FROM media WHERE stripped = 0 AND kind = 'picture'")[0].n);
  assert.ok(before.json.left >= 2, "both old images count");
  assert.equal((await upload("IMG_9 Olga.jpg", "photo.jpg", "image/jpeg")).status, 201);
  assert.equal((await left()).json.left, before.json.left, "an upload made while on is already clean");
  assert.equal((await setAnon(false)).status, 204);
});

// A token minted by an older `blog media clean` (migration 0030's scope) may still be in the table:
// it parses, but no route accepts it.
test("a media_clean token row reaches nothing, and the admin cannot mint one", async () => {
  const token = `plb_${randomBytes(32).toString("base64url")}`;
  w.exec(`INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at) VALUES (1, 'old clean', '${sha(token)}', 'media_clean', ${T})`);
  const as = (path) => fetch(`${w.url}${path}`, { headers: { authorization: `Bearer ${token}` } });
  assert.equal((await setAnon(true)).status, 204);
  for (const path of ["/api/v1/media/uncleaned", "/api/v1/posts", "/api/v1/media", "/api/v1/me"]) {
    const r = await as(path);
    assert.equal(r.status, 403, path);
    assert.equal((await r.json()).error, "auth.forbidden", path);
  }
  // The routes that token was for are gone: an older blog is told to update, not a bare 404.
  for (const [method, path] of [["GET", "/api/v1/media/clean/status"], ["POST", "/api/v1/media/clean/commit"], ["POST", "/api/v1/media/3/clean/stage"]]) {
    const r = await fetch(`${w.url}${path}`, { method, headers: { authorization: `Bearer ${token}`, origin: w.url, "content-type": "application/json" }, body: method === "GET" ? undefined : "{}" });
    assert.equal(r.status, 410, path);
    assert.deepEqual(await r.json(), { error: "media.clean_update_blog" }, path);
  }
  assert.equal((await setAnon(false)).status, 204);
  const tokens = w.query("SELECT COUNT(*) AS n FROM api_tokens")[0].n;
  const mint = await call("POST", "/api/auth/tokens", { body: { name: "x", scope: "media_clean" } });
  assert.equal(mint.status, 400, mint.text);
  assert.equal(w.query("SELECT COUNT(*) AS n FROM api_tokens")[0].n, tokens);
});

/** A proof signed by the passkey `key` (ES256), as the browser sends it. */
async function passkeyProof(key) {
  const b64u = (b) => Buffer.from(b).toString("base64url");
  const digest = (b) => createHash("sha256").update(b).digest();
  const opt = await call("POST", "/api/auth/passkey/login/options", { body: {}, auth: null });
  assert.equal(opt.status, 200, opt.text);
  const { challenge, rpId } = opt.json.publicKey;
  const client = Buffer.from(JSON.stringify({ type: "webauthn.get", challenge, origin: w.url, crossOrigin: false }));
  const data = Buffer.alloc(37);
  digest(rpId).copy(data, 0);
  data[32] = 0x05; // user present and verified
  data.writeUInt32BE(++key.count, 33);
  return {
    reauth_credential_id: key.id,
    reauth_client_data_json: b64u(client),
    reauth_authenticator_data: b64u(data),
    reauth_signature: b64u(sign("sha256", Buffer.concat([data, digest(client)]), { key: key.keys.privateKey, dsaEncoding: "der" })),
  };
}

// Last: it needs a stored origin and passkeys the tests above count without.
test("a passkey of the caller turns the mode on; someone else's or a used one does not", async () => {
  const key = (user) => {
    const k = { id: randomBytes(16).toString("base64url"), count: 0, keys: generateKeyPairSync("ec", { namedCurve: "P-256" }) };
    const { x, y } = k.keys.publicKey.export({ format: "jwk" });
    const point = Buffer.concat([Buffer.from(x, "base64url"), Buffer.from(y, "base64url")]).toString("base64url");
    w.exec(`INSERT INTO passkeys (user_id, credential_id, public_key, sign_count, name, created_at) VALUES (${user}, '${k.id}', 'es256:${point}', 0, '', ${T})`);
    return k;
  };
  w.exec(`INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('origin', '${JSON.stringify(w.url)}', ${T})`);
  const [olga, wren] = [key(1), key(2)];
  const stored = () => w.query("SELECT value_json FROM settings WHERE key = 'anonymity'")[0]?.value_json;
  const on = (proof) => call("PUT", ANON, { body: { value: true, ...proof } });
  assert.equal((await setAnon(false)).status, 204);
  // The refused proofs of the tests above count toward the same limit.
  w.exec("DELETE FROM login_failures");

  const other = await on(await passkeyProof(wren));
  assert.equal(other.status, 400, other.text);
  assert.deepEqual(other.json, { error: "auth.passkey_invalid" });
  assert.equal(stored(), "false");
  w.exec("DELETE FROM login_failures");

  const proof = await passkeyProof(olga);
  const r = await on(proof);
  assert.equal(r.status, 204, r.text);
  assert.equal(stored(), "true");

  assert.equal((await setAnon(false)).status, 204);
  const again = await on(proof);
  assert.equal(again.status, 400, again.text);
  assert.deepEqual(again.json, { error: "auth.passkey_invalid" });
  assert.equal(stored(), "false");
});
