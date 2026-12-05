// Location never stays in a stored image (docs/ARCHITECTURE.md, Privacy): real photos that
// carry EXIF GPS (and one with an XMP packet) are uploaded over HTTP and read back from R2
// through /original; the GPS bytes are gone, orientation and the pixels stay.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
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

// Decoded, the stored image has the input's size and pixels. Needs Pillow (and avifdec for
// AVIF); where they are missing the check says so instead of passing silently.
const PIXELS = `import sys
from PIL import Image
a, b = (Image.open(p) for p in sys.argv[1:3])
assert a.size == b.size, (a.size, b.size)
assert list(a.convert("RGB").getdata()) == list(b.convert("RGB").getdata()), "pixels differ"
`;
function samePixels(file, input, output) {
  const dir = mkdtempSync(join(tmpdir(), "gps-"));
  const paths = [input, output].map((bytes, i) => {
    const p = join(dir, `${i}-${file}`);
    writeFileSync(p, bytes);
    if (!file.endsWith(".avif")) return p;
    const png = `${p}.png`;
    const d = spawnSync("avifdec", [p, png]);
    if (d.error) return null;
    assert.equal(d.status, 0, String(d.stderr));
    return png;
  });
  // In CI a missing decoder is a failure, never a skip: the workflow installs both.
  const missing = (what) => {
    assert.ok(!process.env.CI, `${what} is not installed, and CI must decode`);
    console.log(`media-gps: ${file}: pixel check skipped, ${what} is not installed`);
  };
  if (paths.includes(null)) return missing("avifdec");
  const r = spawnSync("python3", ["-c", PIXELS, ...paths], { cwd: dir });
  if (r.status === 1 && /No module named 'PIL'/.test(String(r.stderr))) return missing("Pillow");
  assert.equal(r.status, 0, String(r.stderr));
}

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
    samePixels(file, body, out);
    // Only metadata changed: every other byte (pixels, colour profile) is as uploaded.
    const diff = [...out].flatMap((b, i) => (i < body.length && b !== body[i] ? [i] : []));
    assert.ok(diff.length > 0 && diff.at(-1) - diff[0] < 128 || file === "photo.webp", `changed bytes: ${diff.length} from ${diff[0]} to ${diff.at(-1)}`);
    if (file !== "photo.webp") assert.equal(out.length, body.length);
    // The row's hash is that of the stored bytes, not the one the client sent.
    assert.equal(w.query(`SELECT sha256 FROM media WHERE id = ${r.json.id}`)[0].sha256, sha(out));
    // The same upload again is the same item (found by the stored bytes' hash), not a second copy.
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

test("a GPS image sent with a hash that is not its own is stored under the hash of the stored bytes", async () => {
  const body = fixture("photo.jpg");
  const r = await upload("liar.jpg", "image/jpeg", body, { sha256: sha(Buffer.from("another image")) });
  // The same photo was stored by an earlier test: found by the hash of its stored bytes (200).
  assert.ok(r.status === 200 || r.status === 201, JSON.stringify(r.json));
  const out = await stored(r.json.id);
  assert.equal(w.query(`SELECT sha256 FROM media WHERE id = ${r.json.id}`)[0].sha256, sha(out), "the row's hash is true");
  assert.equal(w.query("SELECT COUNT(*) AS n FROM media WHERE sha256 = ?".replace("?", `'${sha(Buffer.from("another image"))}'`))[0].n, 0, "the false hash is stored nowhere");
  // Without location in it, a wrong hash is still refused by R2 on the put.
  const bad = await upload("bad.png", "image/png", fixture("plain.png"), { sha256: sha(Buffer.from("another image")) });
  assert.equal(bad.status, 400);
});

test("a body whose metadata cannot be walked is refused, and the log says which format and why", async () => {
  // Passes the size check (the header is intact) but has no end marker: it cannot be proven clean.
  const jpeg = fixture("photo.jpg").subarray(0, -2);
  const r = await upload("broken.jpg", "image/jpeg", jpeg);
  assert.equal(r.status, 400, JSON.stringify(r.json));
  const logged = /upload refused \(image\/jpeg\): jpeg: ends before its end marker/;
  for (const end = Date.now() + 5000; !logged.test(w.log()) && Date.now() < end; ) await new Promise((x) => setTimeout(x, 50));
  assert.match(w.log(), logged);
});

// The Worker runs as wasm32, where a length of 0xFFFFFFF0 added to an offset would wrap
// instead of failing: these bodies reach the real thing, must be refused cleanly, and the Worker
// must go on answering.
const stillAnswers = async () => {
  const ok = await upload("after.png", "image/png", fixture("plain.png"));
  assert.equal(ok.status, 201, JSON.stringify(ok.json));
};
const find = (b, text) => b.indexOf(Buffer.from(text));

test("crafted lengths in PNG and WebP are refused cleanly, and the Worker answers the next request", async () => {
  const png = Buffer.from(fixture("plain.png"));
  png.writeUInt32BE(0xfffffff0, 8); // the first chunk's length
  let r = await upload("wrap.png", "image/png", png);
  assert.equal(r.status, 400, JSON.stringify(r.json));
  await stillAnswers();
  const webp = Buffer.from(fixture("photo.webp"));
  webp.writeUInt32LE(0xfffffff0, find(webp, "EXIF") + 4);
  r = await upload("wrap.webp", "image/webp", webp);
  assert.equal(r.status, 400, JSON.stringify(r.json));
  await stillAnswers();
});

test("AVIF boxes of size 1 with a largesize of 0 are refused cleanly at meta, iinf and iloc", async () => {
  for (const name of ["meta", "iinf", "iloc"]) {
    const avif = Buffer.from(fixture("photo.avif"));
    const at = find(avif, name) - 4;
    const crafted = Buffer.concat([avif.subarray(0, at), Buffer.from([0, 0, 0, 1]), avif.subarray(at + 4, at + 8), Buffer.alloc(8), avif.subarray(at + 8)]);
    const r = await upload(`loop-${name}.avif`, "image/avif", crafted, { width: 64, height: 48 });
    assert.ok(r.status === 400, `${name}: ${r.status} ${JSON.stringify(r.json)}`);
    await stillAnswers();
  }
});

test("a GPS IFD of 65535 entries pointing at 1 MB each is refused cleanly", async () => {
  const entry = Buffer.from([0, 1, 0, 1, 0, 0x10, 0, 0, 0, 0, 0x20, 0]);
  const head = Buffer.from("4d4d002a00000008000188250004000000010000001a000000000000000000000000000000000000", "hex").subarray(0, 0x1a);
  const tiff = Buffer.concat([head, Buffer.from([0xff, 0xff]), ...Array.from({ length: 65535 }, () => entry), Buffer.alloc(0x100000)]);
  const size = Buffer.alloc(4);
  size.writeUInt32LE(tiff.length);
  const photo = Buffer.from(fixture("photo.webp"));
  const webp = Buffer.concat([photo, Buffer.from("EXIF"), size, tiff]);
  webp.writeUInt32LE(webp.length - 8, 4);
  const r = await upload("many.webp", "image/webp", webp);
  assert.equal(r.status, 400, JSON.stringify(r.json));
  await stillAnswers();
});

test("a zero-length VP8X chunk (the case that indexed past the end) is refused cleanly", async () => {
  const webp = Buffer.concat([fixture("photo.webp"), Buffer.from("VP8X\0\0\0\0", "latin1")]);
  webp.writeUInt32LE(webp.length - 8, 4);
  const r = await upload("vp8x.webp", "image/webp", webp);
  assert.equal(r.status, 400, JSON.stringify(r.json));
  await stillAnswers();
});

test("a phone photo with a video trailer is accepted and stored without the trailer", async () => {
  const trailer = Buffer.concat([Buffer.alloc(24), Buffer.from("ftypmp42\\0\\0\\0\\0\\xa9xyz+21.0278+105.8342/ SEFHeader", "latin1")]);
  const body = Buffer.concat([fixture("photo.jpg"), trailer]);
  const r = await upload("motion.jpg", "image/jpeg", body);
  assert.equal(r.status, 201, JSON.stringify(r.json));
  const out = await stored(r.json.id);
  assert.equal(out.length, fixture("photo.jpg").length, "the trailer is cut");
  assert.ok(!out.includes("SEFHeader") && !out.includes("+105.8342") && !hasGps(out));
});
