// Location never stays in a stored image (docs/ARCHITECTURE.md, Privacy): real photos that
// carry EXIF GPS (and one with an XMP packet) are uploaded over HTTP and read back from R2
// through /original; the GPS bytes are gone, orientation and the pixels stay.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";

const DAY = 86_400_000;
const T = Date.now();
const token = randomBytes(32).toString("base64url");
const sha = (b) => createHash("sha256").update(b).digest("hex");
const fixture = (n) => readFileSync(new URL(`./fixtures/gps/${n}`, import.meta.url));
let w;

before(async () => {
  w = await startWorker({
    seedSql: [
      `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
      `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(token)}', 1, ${T}, ${T + DAY});`,
    ].join("\n"),
  });
});
after(async () => {
  await w?.stop();
});

const headers = () => ({ origin: w.url, cookie: `__Host-plumblog_session=${token}` });
async function upload(name, mime, bytes, extra = {}) {
  const q = new URLSearchParams({ name, mime, width: 64, height: 48, ...extra });
  const res = await fetch(`${w.url}/api/v1/media?${q}`, { method: "POST", headers: headers(), body: bytes });
  return { status: res.status, json: await res.json().catch(() => null) };
}
const stored = async (id) => Buffer.from(await (await fetch(`${w.url}/api/v1/media/${id}/original`, { headers: headers() })).arrayBuffer());

// The longitude 105 deg 50' 3" as three rationals, in either byte order: what the GPS IFD holds.
const rationals = [105, 50, 3].flatMap((n) => [n, 1]);
const marker = (le) => {
  const b = Buffer.alloc(rationals.length * 4);
  rationals.forEach((v, i) => (le ? b.writeUInt32LE(v, i * 4) : b.writeUInt32BE(v, i * 4)));
  return b;
};
const hasGps = (b) => b.includes(marker(true)) || b.includes(marker(false));
// Orientation 6 (turn): tag 0x0112, SHORT, 1 value, 6.
const hasTurn = (b) => b.includes(Buffer.from([0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0])) || b.includes(Buffer.from([0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6]));

for (const [file, mime] of [["photo.jpg", "image/jpeg"], ["photo.png", "image/png"], ["photo.webp", "image/webp"], ["photo.avif", "image/avif"]]) {
  test(`${file}: GPS is removed from the stored original, orientation stays`, async () => {
    const body = fixture(file);
    assert.ok(hasGps(body), "the fixture really carries GPS");
    assert.ok(hasTurn(body), "the fixture really carries an orientation");
    // With the client's hash (the admin always sends one): the body changes, so R2 must not
    // be told to check it against the old hash.
    const r = await upload(file, mime, body, { sha256: sha(body) });
    assert.equal(r.status, 201, JSON.stringify(r.json));
    const out = await stored(r.json.id);
    assert.ok(!hasGps(out), "no GPS bytes left in the stored original");
    assert.ok(hasTurn(out), "orientation kept");
    assert.equal(r.json.bytes, out.length, "the row records the stored size");
    // The same upload again is the same item (dedupe by the client's hash), not a second copy.
    const again = await upload(file, mime, body, { sha256: sha(body) });
    assert.equal(again.status, 200);
    assert.equal(again.json.id, r.json.id);
  });
}

test("a JPEG with an XMP location packet loses the packet; a clean image is stored byte for byte", async () => {
  const body = fixture("photo-xmp.jpg");
  assert.ok(body.includes("exif:GPSLatitude"));
  const r = await upload("xmp.jpg", "image/jpeg", body);
  assert.equal(r.status, 201, JSON.stringify(r.json));
  const out = await stored(r.json.id);
  assert.ok(!out.includes("GPSLatitude") && !hasGps(out));
  const clean = fixture("plain.png");
  const c = await upload("plain.png", "image/png", clean, { sha256: sha(clean) });
  assert.equal(c.status, 201, JSON.stringify(c.json));
  assert.ok((await stored(c.json.id)).equals(clean), "nothing to remove: bytes untouched, checksum still verified");
  const wrong = await upload("wrong.png", "image/png", clean, { sha256: sha(Buffer.from("x")) });
  assert.equal(wrong.status, 400);
});
