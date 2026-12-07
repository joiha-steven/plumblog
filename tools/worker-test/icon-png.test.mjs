// PNG icons (apple-touch-icon, manifest 192/512) through the real Worker, local D1 and R2: the
// owner uploads what the admin drew from their `site_icon`, the reader links and serves a size only while its hash is
// the current inputs hash, and every refusal (role, type, bytes, size, hash, length) stores
// nothing. The admin's drawing itself is tested in admin-icons.test.mjs.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { deflateSync } from "node:zlib";
import { DatabaseSync } from "node:sqlite";
import { r2File, startWorker } from "./harness.mjs";

const T = Date.now();
const DAY = 864e5;
const OWNER = `plb_${randomBytes(32).toString("base64url")}`;
const WRITER = `plb_${randomBytes(32).toString("base64url")}`;
const sha = (s) => createHash("sha256").update(s).digest("hex");

let worker;
before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}), (2, 'will', 'will', 'Will', 'writer', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (1, 1, 'boss', '${sha(OWNER)}', 'owner', ${T}, NULL, NULL), (2, 2, 'agent', '${sha(WRITER)}', 'writer', ${T}, ${T + DAY}, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T}), ('site_icon', '"/media/x/icon.png"', ${T}), ('site_title', '"\u0110\u00E0 L\u1EA1t"', ${T});`,
  });
});
after(async () => {
  await worker?.stop();
});

// A real PNG of `w` x `h` (one IDAT of blank rows), built here so no binary fixture is added.
const crcTable = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});
const crc32 = (buf) => {
  let c = 0xffffffff;
  for (const b of buf) c = crcTable[(c ^ b) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
};
const be32 = (n) => Buffer.from([n >>> 24, (n >>> 16) & 255, (n >>> 8) & 255, n & 255]);
const chunk = (type, data) => {
  const td = Buffer.concat([Buffer.from(type), data]);
  return Buffer.concat([be32(data.length), td, be32(crc32(td))]);
};
const png = (w, h = w) =>
  Buffer.concat([
    Buffer.from("\x89PNG\r\n\x1a\n", "latin1"),
    chunk("IHDR", Buffer.concat([be32(w), be32(h), Buffer.from([8, 6, 0, 0, 0])])),
    chunk("IDAT", deflateSync(Buffer.alloc(h * (1 + 4 * w)))),
    chunk("IEND", Buffer.alloc(0)),
  ]);

const SIZES = [180, 192, 512];
const PATHS = { 180: "/apple-touch-icon.png", 192: "/icon-192.png", 512: "/icon-512.png" };
const TOUCH = '<link rel="apple-touch-icon" href="/apple-touch-icon.png">';

const auth = (token) => ({ authorization: `Bearer ${token}`, origin: worker.url });
const get = (path, headers = {}) => fetch(`${worker.url}${path}`, { headers, redirect: "manual" });

async function status(token = OWNER) {
  const res = await fetch(`${worker.url}/api/v1/site/icons`, { headers: auth(token) });
  const text = await res.text();
  return { status: res.status, text, json: text ? JSON.parse(text) : null };
}

async function upload(size, hash, { token = OWNER, body = png(size), type = "image/png", path = String(size) } = {}) {
  const res = await fetch(`${worker.url}/api/v1/site/icons/${path}?${new URLSearchParams({ hash })}`, {
    method: "PUT",
    headers: { ...auth(token), "content-type": type },
    body,
  });
  const text = await res.text();
  return { status: res.status, text, json: text ? JSON.parse(text) : null };
}

async function putSetting(key, value) {
  const res = await fetch(`${worker.url}/api/v1/settings/${key}`, {
    method: "PUT",
    headers: { ...auth(OWNER), "content-type": "application/json" },
    body: JSON.stringify({ value }),
  });
  return { status: res.status, json: await res.json().catch(() => null) };
}

/** Width and height from a PNG's IHDR. */
const pngSize = (buf) => [buf.readUInt32BE(16), buf.readUInt32BE(20)];

/** Deletes an object from the Worker's local R2 (its metadata row), as a lost upload leaves it. */
function removeObject(key) {
  const file = r2File(worker.state);
  if (file === null) return;
  const db = new DatabaseSync(file);
  try {
    db.exec("PRAGMA busy_timeout = 10000");
    db.prepare("DELETE FROM _mf_objects WHERE key = ?").run(key);
  } finally {
    db.close();
  }
}

/** Waits (at most 5 s) for `re` in the Worker log: wrangler prints it after the response under load. */
async function logged(re) {
  const until = Date.now() + 5_000;
  while (!re.test(worker.log()) && Date.now() < until) await new Promise((r) => setTimeout(r, 50));
  assert.match(worker.log(), re);
}
const stored = (size) => worker.r2Size(`site/icon-${size}.png`);
const hashRows = () => worker.query("SELECT key FROM settings WHERE key LIKE 'site_icon_png_%' ORDER BY key").map((r) => r.key);
const home = async () => (await get("/")).text();
const manifestIcons = async () => (await (await get("/manifest.webmanifest")).json()).icons;

async function assertNoPngs() {
  assert.ok(!(await home()).includes("apple-touch-icon"));
  assert.deepEqual(await manifestIcons(), [
    { src: "/media/x/icon.png", sizes: "any", purpose: "any" },
  ]);
  for (const size of SIZES) {
    const res = await get(PATHS[size]);
    assert.equal(res.status, 404, PATHS[size]);
    assert.equal(res.headers.get("cache-control"), "no-store", PATHS[size]);
  }
}

test("before any upload: stale status, no PNG icons", async () => {
  const s = await status();
  assert.equal(s.status, 200, s.text);
  assert.match(s.json.hash, /^[0-9a-f]{64}$/);
  assert.deepEqual(
    s.json.sizes.map((x) => [x.size, x.fresh, x.src, x.plate]),
    [
      [180, false, "/media/x/icon.png", "#ffffff"],
      [192, false, "/media/x/icon.png", null],
      [512, false, "/media/x/icon.png", null],
    ],
  );
  await assertNoPngs();
});

test("a writer may neither read the status nor upload, and nothing is stored", async () => {
  const { hash } = (await status()).json;
  assert.equal((await status(WRITER)).status, 403);
  const r = await upload(180, hash, { token: WRITER });
  assert.equal(r.status, 403, r.text);
  assert.deepEqual(r.json, { error: "auth.forbidden" });
  assert.equal(stored(180), null);
  assert.deepEqual(hashRows(), []);
});

test("bad uploads are refused with the field, and store nothing", async () => {
  const { hash } = (await status()).json;
  const cases = [
    [{ type: "image/jpeg" }, "content_type"],
    [{ type: "application/octet-stream" }, "content_type"],
    [{ body: Buffer.concat([Buffer.from("GIF89a"), png(180).subarray(6)]) }, "body"],
    [{ body: png(192) }, "body"],
    [{ body: png(180, 181) }, "body"],
    [{ body: Buffer.alloc(0) }, "body"],
    // Signature and IHDR only, cut inside the image data, bytes after IEND, no image data.
    [{ body: png(180).subarray(0, 33) }, "body"],
    [{ body: png(180).subarray(0, png(180).length - 20) }, "body"],
    [{ body: Buffer.concat([png(180), Buffer.from([0])]) }, "body"],
    [{ body: Buffer.concat([png(180).subarray(0, 33), chunk("IEND", Buffer.alloc(0))]) }, "body"],
    [{ path: "200", body: png(200) }, "size"],
  ];
  for (const [opts, field] of cases) {
    const r = await upload(180, hash, opts);
    assert.equal(r.status, 400, `${JSON.stringify(Object.keys(opts))}: ${r.text}`);
    assert.deepEqual(r.json, { error: "input.invalid", field });
  }
  for (const bad of ["", "abc", hash.toUpperCase(), `${hash}0`, "g".repeat(64)]) {
    const r = await upload(180, bad);
    assert.equal(r.status, 400, `${bad}: ${r.text}`);
    assert.deepEqual(r.json, { error: "input.invalid", field: "hash" });
  }
  const big = await upload(512, hash, { body: Buffer.concat([png(512), Buffer.alloc(512 * 1024)]) });
  assert.equal(big.status, 413, big.text);
  for (const size of SIZES) assert.equal(stored(size), null);
  assert.deepEqual(hashRows(), []);
});

test("the hash rows cannot be written or cleared through the generic settings routes", async () => {
  const { hash } = (await status()).json;
  for (const key of ["site_icon_png_180", "site_icon_png_192", "site_icon_png_512"]) {
    const r = await putSetting(key, hash);
    assert.equal(r.status, 400, key);
    assert.deepEqual(r.json, { error: "input.invalid", field: "key" });
    const d = await fetch(`${worker.url}/api/v1/settings/${key}`, { method: "DELETE", headers: auth(OWNER) });
    assert.equal(d.status, 400, key);
  }
  assert.deepEqual(hashRows(), []);
  await assertNoPngs();
});

test("uploaded PNGs are linked, listed and served like /icon.svg; another icon makes them stale until drawn again", async () => {
  const first = (await status()).json.hash;
  for (const size of SIZES) {
    const r = await upload(size, first);
    assert.equal(r.status, 204, r.text);
  }
  assert.ok((await status()).json.sizes.every((x) => x.fresh));
  assert.ok((await home()).includes(TOUCH));
  assert.deepEqual((await manifestIcons()).slice(1), [
    { src: "/icon-192.png", sizes: "192x192", type: "image/png", purpose: "any" },
    { src: "/icon-512.png", sizes: "512x512", type: "image/png", purpose: "any" },
  ]);
  for (const size of SIZES) {
    const res = await get(PATHS[size]);
    assert.equal(res.status, 200, PATHS[size]);
    assert.equal(res.headers.get("content-type"), "image/png");
    assert.equal(res.headers.get("cache-control"), "public, max-age=300, s-maxage=31536000");
    const etag = res.headers.get("etag");
    assert.ok(etag);
    assert.deepEqual(Buffer.from(await res.arrayBuffer()), png(size));
    const again = await get(PATHS[size], { "if-none-match": etag });
    assert.equal(again.status, 304);
  }
  // A re-upload overwrites the one key per size.
  const re = await upload(180, first);
  assert.equal(re.status, 204, re.text);

  // THE MISMATCH CASE: another icon is another drawing.
  assert.equal((await putSetting("site_icon", "/media/y/icon.png")).status, 204);
  const s = (await status()).json;
  assert.notEqual(s.hash, first);
  assert.ok(s.sizes.every((x) => !x.fresh));
  assert.ok(!(await home()).includes("apple-touch-icon"));
  for (const size of SIZES) assert.equal((await get(PATHS[size])).status, 404);
  for (const size of SIZES) assert.equal((await upload(size, s.hash)).status, 204);
  assert.ok((await home()).includes(TOUCH));
  assert.equal((await manifestIcons()).length, 3);
  assert.equal((await get("/icon-512.png")).status, 200);

  // Without a `site_icon` the plum mark answers from the Worker, whatever R2 holds.
  assert.equal((await fetch(`${worker.url}/api/v1/settings/site_icon`, { method: "DELETE", headers: auth(OWNER) })).status, 204);
  const plain = (await status()).json;
  assert.deepEqual(
    plain.sizes.map((x) => [x.size, x.fresh, x.src, x.plate]),
    SIZES.map((size) => [size, true, "/icon.svg", null]),
  );
  assert.ok((await home()).includes(TOUCH));
  assert.equal((await manifestIcons()).length, 4);
  for (const size of SIZES) {
    const mark = readFileSync(new URL(`../../crates/worker/src/icons/site-${size}.png`, import.meta.url));
    assert.deepEqual(Buffer.from(await (await get(PATHS[size])).arrayBuffer()), mark, PATHS[size]);
  }
  // And the owner's icon wins again as soon as it is back, with the PNGs drawn from it.
  assert.equal((await putSetting("site_icon", "/media/y/icon.png")).status, 204);
  assert.ok((await status()).json.sizes.every((x) => x.fresh), "back to the inputs the PNGs were drawn from");
  assert.deepEqual(Buffer.from(await (await get(PATHS[180])).arrayBuffer()), png(180));
});

test("a hash row whose object carries other inputs is served briefly; a missing object is a 404; both logged and reported stale", async () => {
  // Rows the API would never write alone: two tabs uploading while the inputs changed (row and
  // object written in crossed order), or an upload cut off after its row.
  await putSetting("site_icon", "/media/racing/icon.png");
  const { hash } = (await status()).json;
  assert.equal((await upload(192, "0".repeat(64))).status, 204);
  const now = Date.now();
  worker.exec(`INSERT INTO settings (key, value_json, updated_at) VALUES ('site_icon_png_180', '"${hash}"', ${now}), ('site_icon_png_192', '"${hash}"', ${now}), ('site_icon_png_512', '"${hash}"', ${now})
    ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json; UPDATE site SET content_version = content_version + 1 WHERE id = 1;`);
  // The 180 object holds the previous icon's PNG, the 192 one a hash of zeros: crossed. The page
  // links them, so a 404 would be a broken icon; they are served for a minute, never kept.
  const home = await (await get("/")).text();
  assert.ok(home.includes(TOUCH));
  for (const size of [180, 192]) {
    const res = await get(PATHS[size]);
    assert.equal(res.status, 200, PATHS[size]);
    assert.equal(res.headers.get("content-type"), "image/png");
    assert.equal(res.headers.get("cache-control"), "public, max-age=60", PATHS[size]);
    assert.equal(res.headers.get("etag"), null, "no validator for other inputs");
    assert.deepEqual(pngSize(Buffer.from(await res.arrayBuffer())), [size, size]);
  }
  // No edge copy: at the same content version every request still runs the Worker. (Copies are
  // written after the response, so look for one over a while, as the hit check below does.)
  for (let i = 0; i < 20; i++) {
    const again = await get(PATHS[180]);
    assert.notEqual(again.headers.get("x-plumblog-cache"), "hit", `request ${i + 2}: a crossed icon was kept at the edge`);
    assert.equal(again.headers.get("cache-control"), "public, max-age=60");
    await new Promise((ok) => setTimeout(ok, 100));
  }
  await logged(/icon\.png_crossed path=\/apple-touch-icon\.png key=site\/icon-180\.png/);
  await logged(/icon\.png_crossed path=\/icon-192\.png key=site\/icon-192\.png/);
  // The 512 object is gone (an upload lost between its R2 put and its row): only that is a 404.
  removeObject("site/icon-512.png");
  const gone = await get(PATHS[512]);
  assert.equal(gone.status, 404);
  assert.equal(gone.headers.get("cache-control"), "no-store");
  await logged(/icon\.png_missing path=\/icon-512\.png key=site\/icon-512\.png/);
  const s = (await status()).json;
  assert.deepEqual(s.sizes.map((x) => x.fresh), [false, false, false]);
  for (const size of SIZES) assert.equal((await upload(size, hash)).status, 204);
  // The same way of looking does find the edge copy of a current icon.
  let hit;
  for (let i = 0; i < 40 && !hit; i++) {
    const r = await get(PATHS[180]);
    if (r.headers.get("x-plumblog-cache") === "hit") hit = r;
    else await new Promise((ok) => setTimeout(ok, 100));
  }
  assert.ok(hit, "a current icon is kept at the edge");
  for (const size of SIZES) {
    const res = await get(PATHS[size]);
    assert.equal(res.status, 200);
    assert.notEqual(res.headers.get("cache-control"), "public, max-age=60", "drawn again: the icon policy");
    assert.ok(res.headers.get("etag"));
  }
});
