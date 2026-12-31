// Uploads in parts (docs/decisions/2026-12-07-chunked-upload.md) on the real Worker: a file over
// the single upload's cap goes up in 10 MiB parts streamed to R2, is completed into a media item
// and reads back byte for byte; every refusal; the daily cap; another user's upload is 404; and
// the daily cron aborts an upload left unfinished for a day.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import { after, before, describe, test } from "node:test";

import { r2File, seedSample, startWorker } from "./harness.mjs";
import { PASSWORD_HASH, withProof } from "./owner-proof.mjs";
import { DAILY, assertWithinBudget, cron, jobRuns } from "./subreq.mjs";

const DAY = 86_400_000;
const MIB = 2 ** 20;
const PART = 10 * MIB;
const T = Date.now();
const COOKIE = "__Host-plumblog_session";
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const b64u = (buf) => Buffer.from(buf).toString("base64url");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const newSecret = () => `plb_${b64u(randomBytes(32))}`;

const TOK = { owner: newSecret(), writer: newSecret(), other: newSecret(), read: newSecret(), clean: newSecret() };
const OWNER = b64u(randomBytes(32));
let w;

before(async () => {
  // PLUMBLOG_TEST_PAUSES: a completion can be held or failed at a named step (test_hooks.rs).
  w = await startWorker({ vars: { PLUMBLOG_TEST_PAUSES: "1" } });
  await seedSample(w);
  w.exec(
    [
      `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (101, 'mc-olga', 'mc-olga', 'Olga', 'owner', ${PASSWORD_HASH}, NULL, ${T}, ${T}),
        (102, 'mc-will', 'mc-will', 'Will', 'writer', NULL, NULL, ${T}, ${T}),
        (103, 'mc-ann', 'mc-ann', 'Ann', 'writer', NULL, NULL, ${T}, ${T});`,
      `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(sha256hex(OWNER))}, 101, ${T}, ${T + DAY});`,
      `INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (41, 101, 'owner-bot', ${sq(sha256hex(TOK.owner))}, 'owner', ${T}, NULL, NULL),
        (42, 102, 'writer-bot', ${sq(sha256hex(TOK.writer))}, 'writer', ${T}, NULL, NULL),
        (43, 103, 'other-bot', ${sq(sha256hex(TOK.other))}, 'writer', ${T}, NULL, NULL),
        (44, 102, 'read-bot', ${sq(sha256hex(TOK.read))}, 'read', ${T}, NULL, NULL),
        (45, 101, 'clean-bot', ${sq(sha256hex(TOK.clean))}, 'media_clean', ${T}, NULL, NULL);`,
    ].join("\n"),
  );
});
after(async () => {
  await w?.stop();
});

const siteOrigin = () => {
  const row = w.query("SELECT value_json FROM settings WHERE key = 'origin'")[0];
  return row ? JSON.parse(row.value_json) : w.url;
};

/** One API call: `as` a token (default the writer's) or `cookie` (the owner's session). */
async function api(method, path, { as = TOK.writer, cookie, body, raw } = {}) {
  const h = { origin: siteOrigin() };
  if (cookie) h.cookie = `${COOKIE}=${cookie}`;
  else if (as) h.authorization = `Bearer ${as}`;
  let payload = raw;
  if (body !== undefined) {
    h["content-type"] = "application/json";
    payload = JSON.stringify(body);
  }
  const res = await fetch(w.url + path, { method, headers: h, body: payload });
  const buf = Buffer.from(await res.arrayBuffer());
  const text = buf.toString("utf8");
  return { status: res.status, headers: res.headers, buf, text, json: text.startsWith("{") ? JSON.parse(text) : null };
}
const owner = { cookie: OWNER };
const setting = (key, value) =>
  value === null ? api("DELETE", `/api/v1/settings/${key}`, owner) : api("PUT", `/api/v1/settings/${key}`, { ...owner, body: withProof(`/settings/${key}`, { value }) });

/** `n` bytes starting with `magic`, the rest random (so a lost or swapped part shows). */
function file(magic, n) {
  const b = randomBytes(n);
  Buffer.from(magic, "binary").copy(b);
  return b;
}
const PDF = (n) => file("%PDF-1.7\n", n);
const JPEG = (n) => file("\xff\xd8\xff\xe0\x00\x10JFIF\x00", n);
const MP4 = (n) => file("\x00\x00\x00\x18ftypisom", n);

const start = (fields, opts) => api("POST", "/api/v1/media/uploads", { ...opts, body: fields });
const putPart = (id, n, bytes, opts) => api("PUT", `/api/v1/media/uploads/${id}/parts/${n}`, { ...opts, raw: bytes });
const slice = (b, n) => b.subarray((n - 1) * PART, Math.min(b.length, n * PART));
const complete = (id, opts) => api("POST", `/api/v1/media/uploads/${id}/complete`, opts);
const today = () => Math.floor(Date.now() / DAY);
const usedToday = () => Number(w.query(`SELECT bytes FROM upload_usage WHERE day = ${today()}`)[0]?.bytes ?? 0);

/** Starts and sends every part of `bytes`; the started upload. */
async function sendAll(mime, name, bytes, opts = {}) {
  const { fields = {}, ...as } = opts;
  opts = as;
  const s = await start({ mime, name, bytes: bytes.length, ...fields }, opts);
  assert.equal(s.status, 201, s.text);
  for (let n = 1; n <= s.json.parts; n++) {
    const r = await putPart(s.json.id, n, slice(bytes, n), opts);
    assert.equal(r.status, 200, r.text);
  }
  return s.json;
}

/** Waits for a Worker log line matching `re` (log lines arrive a moment after the answer). */
async function logged(re) {
  for (let i = 0; i < 50 && !re.test(w.log()); i++) await new Promise((ok) => setTimeout(ok, 100));
  assert.match(w.log(), re);
}

/**
 * Fires the daily run until the pre-render has nothing left: the upload cleanup runs after it, in
 * the subrequests it leaves (jobs.rs), and this site starts with every page still to render.
 */
async function prerendered() {
  // The last run's line (the log keeps only its tail, so lines are not counted).
  const finished = () => [...w.log().matchAll(/job\.run pages\.prerender stored=\d+ failed=\d+ finished=(\w+)/g)].at(-1)?.[1] === "true";
  for (let i = 0; i < 30 && !finished(); i++) {
    await cron(w, DAILY);
    for (let j = 0; j < 10 && !finished(); j++) await new Promise((ok) => setTimeout(ok, 50));
  }
  assert.ok(finished(), "the pre-render finished");
}

/** Parts R2 still holds for the upload of `id` (miniflare's own tables). */
function r2Parts(id) {
  const uploadId = w.query(`SELECT r2_upload_id FROM media_uploads WHERE id = ${id}`)[0]?.r2_upload_id;
  return uploadId;
}
function r2PartsOf(uploadId) {
  const db = new DatabaseSync(r2File(w.state), { readOnly: true });
  try {
    const parts = db.prepare("SELECT COUNT(*) AS n FROM _mf_multipart_parts WHERE upload_id = ?").get(uploadId).n;
    const state = db.prepare("SELECT state FROM _mf_multipart_uploads WHERE upload_id = ?").get(uploadId)?.state ?? null;
    return { parts: Number(parts), state };
  } finally {
    db.close();
  }
}

describe("upload in parts", () => {
  test("a 21 MiB PDF goes up in 3 parts and reads back byte for byte", async () => {
    const pdf = PDF(21 * MIB + 12_345);
    const s = await sendAll("application/pdf", "Big Report.pdf", pdf);
    assert.deepEqual([s.parts, s.part_bytes, s.bytes, s.done, s.media], [3, PART, pdf.length, [], null]);
    assert.ok(s.expires_at > Date.now() + DAY - 60_000);
    const got = await api("GET", `/api/v1/media/uploads/${s.id}`);
    assert.deepEqual(got.json.done, [1, 2, 3]);
    const c = await complete(s.id);
    assert.equal(c.status, 201, c.text);
    assert.deepEqual([c.json.mime, c.json.kind, c.json.bytes, c.json.width, c.json.height], ["application/pdf", "file", pdf.length, null, null]);
    assert.match(w.query(`SELECT r2_key FROM media WHERE id = ${c.json.id}`)[0].r2_key, /^media\/[A-Za-z0-9_-]{22}\/big-report\.pdf$/);
    assert.equal(w.query(`SELECT sha256 FROM media WHERE id = ${c.json.id}`)[0].sha256, null);
    const back = await api("GET", `/api/v1/media/${c.json.id}/original`);
    assert.equal(back.status, 200);
    assert.equal(back.headers.get("content-type"), "application/pdf");
    assert.equal(sha256hex(back.buf), sha256hex(pdf), "byte-identical");
    // Completing again answers the same item; the upload shows it.
    const again = await complete(s.id);
    assert.equal(again.status, 200, again.text);
    assert.equal(again.json.id, c.json.id);
    assert.equal((await api("GET", `/api/v1/media/uploads/${s.id}`)).json.media, c.json.id);
    // A part after completion is refused.
    assert.equal((await putPart(s.id, 3, slice(pdf, 3))).status, 409);
  });

  test("a picture over 20 MiB goes in parts only from a browser session that removed its location", async () => {
    const tok = await start({ mime: "image/jpeg", name: "p.jpg", bytes: 21 * MIB, scrubbed: true });
    assert.deepEqual([tok.status, tok.json.error, tok.json.field], [403, "auth.forbidden", "mime"], "a token, even saying scrubbed");
    await logged(/a picture over the single upload's cap can only be uploaded from the admin/);
    const bare = await start({ mime: "image/png", name: "p.png", bytes: 21 * MIB }, owner);
    assert.deepEqual([bare.status, bare.json.error, bare.json.field], [400, "input.invalid", "scrubbed"], "a session without the flag");
    const no = await start({ mime: "image/png", name: "p.png", bytes: 21 * MIB, scrubbed: false }, owner);
    assert.equal(no.status, 400);
    assert.equal(w.query("SELECT COUNT(*) AS n FROM media_uploads WHERE name LIKE 'p.%'")[0].n, 0, "nothing started");
  });

  test("a 21 MiB JPEG is stored as a file (application/octet-stream), no sizes, served as an attachment", async () => {
    const jpg = JPEG(21 * MIB);
    const s = await sendAll("image/jpeg", "Painting.JPEG", jpg, { ...owner, fields: { scrubbed: true } });
    assert.equal(w.query(`SELECT scrubbed FROM media_uploads WHERE id = ${s.id}`)[0].scrubbed, 1);
    const c = await complete(s.id, owner);
    assert.equal(c.status, 201, c.text);
    assert.deepEqual([c.json.mime, c.json.kind, c.json.width, c.json.variants], ["application/octet-stream", "file", null, []]);
    assert.match(w.query(`SELECT r2_key FROM media WHERE id = ${c.json.id}`)[0].r2_key, /\/painting\.jpg$/);
    const back = await api("GET", `/api/v1/media/${c.json.id}/original`, owner);
    assert.equal(back.headers.get("content-type"), "application/octet-stream");
    assert.match(back.headers.get("content-disposition") ?? "", /^attachment/);
    assert.equal(sha256hex(back.buf), sha256hex(jpg));
  });

  test("a video over 20 MiB keeps its type and kind", async () => {
    const mp4 = MP4(20 * MIB + 1);
    const s = await sendAll("video/mp4", "clip.mp4", mp4);
    assert.equal(s.parts, 3);
    const c = await complete(s.id);
    assert.equal(c.status, 201, c.text);
    assert.deepEqual([c.json.mime, c.json.kind], ["video/mp4", "video"]);
  });

  test("a part sent twice replaces itself; a skipped part is found with GET and sent after", async () => {
    const pdf = PDF(25 * MIB);
    const s = await start({ mime: "application/pdf", name: "resume.pdf", bytes: pdf.length });
    assert.equal(s.status, 201, s.text);
    const id = s.json.id;
    assert.equal((await putPart(id, 1, slice(pdf, 1))).status, 200);
    assert.equal((await putPart(id, 1, slice(pdf, 1))).status, 200, "the same part again");
    assert.equal((await putPart(id, 3, slice(pdf, 3))).status, 200);
    const missing = await complete(id);
    assert.equal(missing.status, 409, missing.text);
    assert.deepEqual(missing.json.missing, [[2, 2]]);
    const state = await api("GET", `/api/v1/media/uploads/${id}`);
    assert.deepEqual(state.json.done, [1, 3]);
    for (let n = 1; n <= state.json.parts; n++) if (!state.json.done.includes(n)) assert.equal((await putPart(id, n, slice(pdf, n))).status, 200);
    const c = await complete(id);
    assert.equal(c.status, 201, c.text);
    assert.equal(sha256hex((await api("GET", `/api/v1/media/${c.json.id}/original`)).buf), sha256hex(pdf));
  });

  test("parts R2 refuses at completion (a stale etag) are all reported missing, sent again, and the file completes", async () => {
    const pdf = PDF(25 * MIB);
    const s = await sendAll("application/pdf", "stale-etag.pdf", pdf);
    // Part 2 sent twice at the same moment: D1 kept the losing send's etag.
    w.exec(`UPDATE media_upload_parts SET etag = 'stale' WHERE upload_id = ${s.id} AND n = 2`);
    const c = await complete(s.id);
    assert.equal(c.status, 409, c.text);
    assert.deepEqual([c.json.error, c.json.missing], ["store.conflict", [[1, 3]]]);
    await logged(new RegExp(`media upload ${s.id}: R2 complete refused .*; all parts to send again`));
    for (let n = 1; n <= s.parts; n++) assert.equal((await putPart(s.id, n, slice(pdf, n))).status, 200);
    const again = await complete(s.id);
    assert.equal(again.status, 201, again.text);
    assert.equal(sha256hex((await api("GET", `/api/v1/media/${again.json.id}/original`)).buf), sha256hex(pdf));
  });

  test("a wrong part size and a part number past the end are refused before the body is read", async () => {
    const s = await start({ mime: "application/pdf", name: "x.pdf", bytes: 21 * MIB });
    const id = s.json.id;
    const short = await putPart(id, 1, Buffer.alloc(1000));
    assert.equal(short.status, 400, short.text);
    assert.deepEqual(short.json, { error: "input.invalid", field: "body" });
    const last = await putPart(id, 3, Buffer.alloc(1000));
    assert.equal(last.status, 400);
    // The expected size is in the Worker log (an error's detail is not in the answer).
    await logged(new RegExp(`media upload ${id}: part 3 is 1000 bytes, must be ${MIB}`));
    const past = await putPart(id, 4, Buffer.alloc(10));
    assert.equal(past.status, 400, past.text);
    assert.equal(past.json.field, "n");
    assert.equal((await putPart(id, 0, Buffer.alloc(10))).status, 404, "0 is no part number");
    assert.equal((await putPart(id, 1, Buffer.alloc(PART + 1))).status, 413, "over a part's cap");
    await logged(/media upload \d+: part 1 is 1000 bytes, must be 10485760/);
    assert.deepEqual((await api("GET", `/api/v1/media/uploads/${id}`)).json.done, []);
    assert.equal((await api("DELETE", `/api/v1/media/uploads/${id}`)).status, 204);
  });

  test("start refuses what the single upload takes, what is over the max, and types it cannot take", async () => {
    const small = await start({ mime: "application/pdf", name: "s.pdf", bytes: 20 * MIB });
    assert.equal(small.status, 400, small.text);
    assert.deepEqual(small.json, { error: "input.invalid", field: "bytes" });
    await logged(/media upload in parts: 20971520 bytes fit one request/);
    const big = await start({ mime: "application/pdf", name: "b.pdf", bytes: 500 * MIB + 1 });
    assert.equal(big.status, 413, big.text);
    assert.deepEqual([big.json.error, big.json.limit_bytes], ["api.body_too_large", 500 * MIB]);
    const usage = await api("GET", "/api/v1/media/usage");
    assert.deepEqual([usage.json.file_max_bytes, usage.json.part_bytes], [500 * MIB, PART]);
    // The owner's setting moves the max, from a token too (not session only).
    assert.equal((await api("PUT", "/api/v1/settings/media_file_max_bytes", { as: TOK.owner, body: { value: 30 * MIB } })).status, 204);
    assert.equal((await start({ mime: "application/pdf", name: "b.pdf", bytes: 30 * MIB + 1 })).json.limit_bytes, 30 * MIB);
    assert.equal((await api("GET", "/api/v1/media/usage")).json.file_max_bytes, 30 * MIB);
    assert.equal((await api("PUT", "/api/v1/settings/media_file_max_bytes", { as: TOK.owner, body: { value: 20 * MIB - 1 } })).status, 400);
    assert.equal((await api("PUT", "/api/v1/settings/media_file_max_bytes", { body: { value: 30 * MIB } })).status, 403, "a writer may not");
    assert.equal((await setting("media_file_max_bytes", null)).status, 204);
    for (const [mime, status, error] of [
      ["text/plain", 413, "api.body_too_large"],
      ["application/octet-stream", 415, "media.type_refused"],
      ["text/html", 415, "media.type_refused"],
    ]) {
      const r = await start({ mime, name: "a.bin", bytes: 21 * MIB });
      assert.deepEqual([r.status, r.json.error], [status, error], mime);
    }
    assert.equal(w.query("SELECT COUNT(*) AS n FROM media_uploads WHERE name = 'a.bin'")[0].n, 0);
  });

  test("the single upload refuses a declared application/octet-stream", async () => {
    const r = await api("POST", `/api/v1/media?${new URLSearchParams({ name: "x.bin", mime: "application/octet-stream" })}`, { raw: PDF(1000) });
    assert.equal(r.status, 415, r.text);
    assert.equal(r.json.error, "media.type_refused");
  });

  test("bytes that are not the declared type are deleted at completion", async () => {
    const fake = PDF(21 * MIB);
    const s = await sendAll("video/mp4", "fake.mp4", fake);
    const key = w.query(`SELECT r2_key FROM media_uploads WHERE id = ${s.id}`)[0].r2_key;
    const c = await complete(s.id);
    assert.equal(c.status, 415, c.text);
    assert.equal(c.json.error, "media.type_refused");
    assert.equal(w.r2Size(key), null, "the object is gone");
    assert.equal((await api("GET", `/api/v1/media/uploads/${s.id}`)).status, 404, "and the upload");
  });

  test("the whole file counts against the daily cap; an abort gives back the parts never sent", async () => {
    assert.equal((await setting("upload_daily_bytes", 30 * MIB)).status, 204);
    w.exec(`INSERT OR REPLACE INTO upload_usage (day, bytes) VALUES (${today()}, 0)`);
    const s = await start({ mime: "application/pdf", name: "cap.pdf", bytes: 25 * MIB });
    assert.equal(s.status, 201, s.text);
    assert.equal(usedToday(), 25 * MIB);
    const over = await start({ mime: "application/pdf", name: "cap2.pdf", bytes: 21 * MIB });
    assert.equal(over.status, 429, over.text);
    assert.equal(over.json.error, "media.daily_quota");
    assert.equal((await putPart(s.json.id, 1, slice(PDF(25 * MIB), 1))).status, 200);
    const uploadId = r2Parts(s.json.id);
    assert.equal((await api("DELETE", `/api/v1/media/uploads/${s.json.id}`)).status, 204);
    assert.equal(usedToday(), PART, "the stored part stays counted, the rest is given back");
    assert.equal((await api("DELETE", `/api/v1/media/uploads/${s.json.id}`)).status, 404, "gone");
    assert.equal(usedToday(), PART, "a second abort gives nothing back");
    assert.equal(r2PartsOf(uploadId).parts, 0, "R2 dropped the part");
    assert.equal((await setting("upload_daily_bytes", null)).status, 204);
  });

  test("another user's upload is 404 everywhere; read and media-clean tokens and anonymous are refused", async () => {
    const s = await start({ mime: "application/pdf", name: "mine.pdf", bytes: 21 * MIB });
    const id = s.json.id;
    const other = { as: TOK.other };
    assert.equal((await api("GET", `/api/v1/media/uploads/${id}`, other)).status, 404);
    assert.equal((await putPart(id, 1, Buffer.alloc(PART), other)).status, 404);
    assert.equal((await complete(id, other)).status, 404);
    assert.equal((await api("DELETE", `/api/v1/media/uploads/${id}`, other)).status, 404);
    assert.equal((await api("GET", `/api/v1/media/uploads/${id}`, { as: TOK.owner })).status, 404, "even the owner");
    assert.ok(w.query(`SELECT id FROM media_uploads WHERE id = ${id}`).length, "untouched");
    for (const [who, opts, status] of [
      ["read token", { as: TOK.read }, 403],
      ["media-clean token", { as: TOK.clean }, 403],
      ["anonymous", { as: null }, 401],
    ]) {
      assert.equal((await start({ mime: "application/pdf", name: "n.pdf", bytes: 21 * MIB }, opts)).status, status, who);
      assert.equal((await api("GET", `/api/v1/media/uploads/${id}`, opts)).status, status, who);
      assert.equal((await putPart(id, 1, Buffer.alloc(10), opts)).status, status, who);
      assert.equal((await complete(id, opts)).status, status, who);
      assert.equal((await api("DELETE", `/api/v1/media/uploads/${id}`, opts)).status, status, who);
    }
    assert.equal((await api("DELETE", `/api/v1/media/uploads/${id}`)).status, 204);
  });

  test("anonymity mode turned on after the start: complete aborts the upload, 409, nothing stored", async () => {
    w.exec(`INSERT OR REPLACE INTO upload_usage (day, bytes) VALUES (${today()}, 0)`);
    const s = await sendAll("application/pdf", "anon.pdf", PDF(21 * MIB));
    const key = w.query(`SELECT r2_key FROM media_uploads WHERE id = ${s.id}`)[0].r2_key;
    const uploadId = r2Parts(s.id);
    assert.equal((await setting("anonymity", true)).status, 204);
    try {
      const c = await complete(s.id);
      assert.deepEqual([c.status, c.json.error], [409, "media.anonymity_files"]);
      assert.equal((await api("GET", `/api/v1/media/uploads/${s.id}`)).status, 404, "aborted");
      assert.equal(w.query(`SELECT COUNT(*) AS n FROM media WHERE r2_key = ${sq(key)}`)[0].n, 0);
      assert.equal(w.r2Size(key), null);
      assert.equal(r2PartsOf(uploadId).parts, 0, "R2 dropped the parts");
      // A part is refused the same way.
      const t = await start({ mime: "application/pdf", name: "anon2.pdf", bytes: 21 * MIB });
      assert.equal(t.status, 409, "and no new one starts");
    } finally {
      assert.equal((await setting("anonymity", false)).status, 204);
    }
    const u = await start({ mime: "application/pdf", name: "anon3.pdf", bytes: 21 * MIB });
    assert.equal((await setting("anonymity", true)).status, 204);
    try {
      const r = await putPart(u.json.id, 1, Buffer.alloc(PART));
      assert.deepEqual([r.status, r.json.error], [409, "media.anonymity_files"]);
      assert.equal((await api("GET", `/api/v1/media/uploads/${u.json.id}`)).status, 404, "aborted");
    } finally {
      assert.equal((await setting("anonymity", false)).status, 204);
    }
  });

  test("past its 24 hours an upload takes no part and does not complete", async () => {
    const s = await sendAll("application/pdf", "late.pdf", PDF(21 * MIB));
    w.exec(`UPDATE media_uploads SET created_at = created_at - ${DAY} - 1000 WHERE id = ${s.id}`);
    assert.equal((await putPart(s.id, 1, Buffer.alloc(PART))).status, 404);
    assert.equal((await complete(s.id)).status, 404);
    assert.equal(w.query(`SELECT media_id FROM media_uploads WHERE id = ${s.id}`)[0].media_id, null);
    assert.equal((await api("DELETE", `/api/v1/media/uploads/${s.id}`)).status, 204);
  });

  test("a DELETE after a completion that merged in R2 and then failed in D1 leaves no object without a row", async () => {
    // R2 merges the parts, then the item's insert fails (D1's daily cap, played by a trigger); the
    // admin then sends DELETE (spent error, Dismiss, leaving the screen). The cron finds only rows,
    // so an object left here would stay in R2 forever, outside the library and backups.
    const a = await sendAll("application/pdf", "merged-then-failed.pdf", PDF(21 * MIB));
    const keyA = w.query(`SELECT r2_key FROM media_uploads WHERE id = ${a.id}`)[0].r2_key;
    w.exec(`CREATE TRIGGER d1_cap BEFORE INSERT ON media WHEN NEW.r2_key = ${sq(keyA)} BEGIN SELECT RAISE(ABORT, 'daily cap'); END;`);
    try {
      const c = await complete(a.id);
      assert.ok(c.status >= 400, c.text);
    } finally {
      w.exec("DROP TRIGGER d1_cap");
    }
    assert.equal(w.r2Size(keyA), 21 * MIB, "R2 merged the object");
    assert.equal(w.query(`SELECT COUNT(*) AS n FROM media WHERE r2_key = ${sq(keyA)}`)[0].n, 0, "no item");
    assert.equal((await api("DELETE", `/api/v1/media/uploads/${a.id}`)).status, 204);
    assert.equal((await api("GET", `/api/v1/media/uploads/${a.id}`)).status, 404, "the upload row is gone");
    assert.equal(w.r2Size(keyA), null, "and so is the object no row names");
    await logged(new RegExp(`media upload ${a.id}: merged object \\S+ had no item; deleted`));
    // An item names the object (the upload lost its mark): DELETE keeps both.
    const k = await sendAll("application/pdf", "named.pdf", PDF(21 * MIB));
    const item = await complete(k.id);
    assert.equal(item.status, 201, item.text);
    const keyK = w.query(`SELECT r2_key FROM media_uploads WHERE id = ${k.id}`)[0].r2_key;
    w.exec(`UPDATE media_uploads SET media_id = NULL WHERE id = ${k.id}`);
    assert.equal((await api("DELETE", `/api/v1/media/uploads/${k.id}`)).status, 204);
    assert.equal(w.r2Size(keyK), 21 * MIB, "the item's object is kept");
    assert.equal((await api("GET", `/api/v1/media/${item.json.id}/original`)).status, 200);
  });

  test("an abort racing a completion: the completion undoes its item", async () => {
    // The abort lands between the item's insert and the upload's mark (a trigger plays it): the
    // completion finds its upload gone and removes the item and the object it just wrote.
    const b = await sendAll("application/pdf", "race-b.pdf", PDF(21 * MIB));
    const keyB = w.query(`SELECT r2_key FROM media_uploads WHERE id = ${b.id}`)[0].r2_key;
    w.exec(`CREATE TRIGGER race_abort AFTER INSERT ON media WHEN NEW.r2_key = ${sq(keyB)} BEGIN DELETE FROM media_uploads WHERE r2_key = NEW.r2_key; END;`);
    try {
      const c = await complete(b.id);
      assert.equal(c.status, 404, c.text);
      assert.equal(w.query(`SELECT COUNT(*) AS n FROM media WHERE r2_key = ${sq(keyB)}`)[0].n, 0, "no item without its upload");
      assert.equal(w.r2Size(keyB), null, "and no object without an item");
    } finally {
      w.exec("DROP TRIGGER race_abort");
    }
  });

  /** Sends every part, then completes while a trigger plays a D1 error at the upload's mark. */
  async function markFails(name, bytes) {
    const up = await sendAll("application/pdf", name, bytes);
    const key = w.query(`SELECT r2_key FROM media_uploads WHERE id = ${up.id}`)[0].r2_key;
    w.exec(`CREATE TRIGGER mark_fails BEFORE UPDATE ON media_uploads WHEN NEW.id = ${up.id} BEGIN SELECT RAISE(ABORT, 'mark failed'); END;`);
    try {
      const c = await complete(up.id);
      assert.equal(c.status, 500, c.text);
      assert.equal(c.json.error, "store.failed", c.text);
    } finally {
      w.exec("DROP TRIGGER mark_fails");
    }
    // The item is undone (left unmarked, a DELETE could delete the object under it), the upload
    // stays open with every part, and its row still names the merged object.
    assert.equal(w.query(`SELECT COUNT(*) AS n FROM media WHERE r2_key = ${sq(key)}`)[0].n, 0, "no item left behind");
    assert.equal((await api("GET", `/api/v1/media/uploads/${up.id}`)).json.done.length, up.parts, "the upload is still open");
    return { ...up, key };
  }

  test("a completion whose mark fails in D1 completes when asked again, with no part sent again", async () => {
    const bytes = PDF(21 * MIB);
    const up = await markFails("mark-fails.pdf", bytes);
    const again = await complete(up.id);
    assert.equal(again.status, 201, again.text);
    const original = await api("GET", `/api/v1/media/${again.json.id}/original`);
    assert.equal(original.status, 200);
    assert.equal(w.r2Size(up.key), bytes.length);
    assert.equal((await complete(up.id)).status, 200, "and again: the same item");
  });

  test("a DELETE after a failed mark removes the upload and its object", async () => {
    const up = await markFails("mark-fails-dismissed.pdf", PDF(21 * MIB));
    assert.equal((await api("DELETE", `/api/v1/media/uploads/${up.id}`)).status, 204);
    assert.equal(w.r2Size(up.key), null, "no object without a row");
    assert.equal((await complete(up.id)).status, 404);
  });

  /** Empties the test-only tables and arms the named failures (test_hooks.rs). */
  function hooks(...fail) {
    w.exec("CREATE TABLE IF NOT EXISTS test_pause (point TEXT PRIMARY KEY, holder TEXT, released INTEGER NOT NULL DEFAULT 0); DELETE FROM test_pause; CREATE TABLE IF NOT EXISTS test_fail (point TEXT PRIMARY KEY); DELETE FROM test_fail;");
    for (const point of fail) w.exec(`INSERT INTO test_fail (point) VALUES ('${point}')`);
  }

  /** The item, the upload's row naming it and the whole object are all there. */
  async function assertKept(up, key, item, size) {
    assert.equal((await api("GET", `/api/v1/media/${item}/original`)).status, 200, "the item");
    assert.deepEqual(w.query(`SELECT media_id FROM media_uploads WHERE id = ${up}`).map((r) => Number(r.media_id)), [item], "its upload");
    assert.equal(w.r2Size(key), size, "its object");
  }

  test("a completion whose mark failed never takes back an item another completion has just marked", async () => {
    const bytes = PDF(21 * MIB);
    const up = await sendAll("application/pdf", "two-completes.pdf", bytes);
    const key = w.query(`SELECT r2_key FROM media_uploads WHERE id = ${up.id}`)[0].r2_key;
    // A fails its mark and is held just before taking its item back; B then runs from start to end.
    hooks("upload:mark");
    w.exec("INSERT INTO test_pause (point) VALUES ('upload:before_undo')");
    const first = complete(up.id);
    let second;
    try {
      for (let i = 0; i < 200 && !w.query("SELECT holder FROM test_pause")[0]?.holder; i++) await new Promise((ok) => setTimeout(ok, 25));
      assert.ok(w.query("SELECT holder FROM test_pause")[0]?.holder, "A is held");
      second = await complete(up.id);
    } finally {
      w.exec("UPDATE test_pause SET released = 1");
    }
    const a = await first;
    hooks();
    assert.equal(second.status, 200, second.text);
    await assertKept(up.id, key, second.json.id, bytes.length);
    assert.equal(a.status, 201, a.text);
    assert.equal(a.json.id, second.json.id);
  });

  test("a mark that lands but loses its answer is a success, not undone", async () => {
    const bytes = PDF(21 * MIB);
    const up = await sendAll("application/pdf", "lost-answer.pdf", bytes);
    const key = w.query(`SELECT r2_key FROM media_uploads WHERE id = ${up.id}`)[0].r2_key;
    hooks("upload:mark_answer");
    const c = await complete(up.id);
    hooks();
    assert.equal(c.status, 201, c.text);
    await assertKept(up.id, key, c.json.id, bytes.length);
  });

  test("when the upload cannot be read after the take-back, the object is kept and logged as a possible orphan", async () => {
    const bytes = PDF(21 * MIB);
    const up = await sendAll("application/pdf", "unread.pdf", bytes);
    const key = w.query(`SELECT r2_key FROM media_uploads WHERE id = ${up.id}`)[0].r2_key;
    hooks("upload:mark", "upload:undo_read");
    const c = await complete(up.id);
    hooks();
    assert.equal(c.status, 500, c.text);
    assert.equal(w.r2Size(key), bytes.length, "kept");
    await logged(new RegExp(`media upload ${up.id}: possible orphan ${key.replaceAll("/", "\\/").replaceAll(".", "\\.")}`));
    assert.equal((await complete(up.id)).status, 201, "and a retry still finishes");
  });

  test("anonymity mode on refuses an upload in parts", async () => {
    assert.equal((await setting("anonymity", true)).status, 204);
    try {
      const r = await start({ mime: "image/jpeg", name: "a.jpg", bytes: 21 * MIB });
      assert.deepEqual([r.status, r.json.error], [409, "media.anonymity_files"]);
    } finally {
      assert.equal((await setting("anonymity", false)).status, 204);
    }
  });

  test("the daily cron aborts an upload left unfinished for a day, and drops a finished one's row", async () => {
    await prerendered();
    w.exec(`INSERT OR REPLACE INTO upload_usage (day, bytes) VALUES (${today()}, 0)`);
    const s = await start({ mime: "application/pdf", name: "stale.pdf", bytes: 21 * MIB });
    const pdf = PDF(21 * MIB);
    assert.equal((await putPart(s.json.id, 1, slice(pdf, 1))).status, 200);
    const done = await sendAll("application/pdf", "done.pdf", PDF(21 * MIB));
    const made = await complete(done.id);
    assert.equal(made.status, 201);
    const uploadId = r2Parts(s.json.id);
    assert.equal(r2PartsOf(uploadId).parts, 1);
    const fresh = await start({ mime: "application/pdf", name: "fresh.pdf", bytes: 21 * MIB });
    w.exec(`UPDATE media_uploads SET created_at = created_at - 2 * ${DAY} WHERE id IN (${s.json.id}, ${done.id})`);
    const used = usedToday();
    await cron(w, DAILY);
    let ids = [];
    for (let i = 0; i < 50; i++) {
      ids = w.query("SELECT id FROM media_uploads").map((r) => r.id);
      if (!ids.includes(s.json.id)) break;
      await new Promise((ok) => setTimeout(ok, 100));
    }
    assert.ok(!ids.includes(s.json.id), "the stale upload is gone");
    assert.ok(!ids.includes(done.id), "the finished upload's row is gone");
    assert.ok(ids.includes(fresh.json.id), "a fresh upload stays");
    assert.equal(w.query(`SELECT COUNT(*) AS n FROM media_upload_parts WHERE upload_id = ${s.json.id}`)[0].n, 0);
    assert.equal(r2PartsOf(uploadId).parts, 0, "R2 dropped the parts");
    assert.equal(usedToday(), used - (21 * MIB - PART), "the parts never sent are given back");
    assert.equal((await api("GET", `/api/v1/media/${made.json.id}`)).status, 200, "the finished item stays");
    await logged(/job\.run media\.uploads aborted=1 completed_removed=1/);
  });

  test("the cron deletes an object merged with no item (a completion that failed after R2), never one an item names", async () => {
    await prerendered();
    // Merged in R2, then failed before the item (state rebuilt by hand), and never retried.
    const lost = await sendAll("application/pdf", "lost.pdf", PDF(21 * MIB));
    const lostItem = await complete(lost.id);
    assert.equal(lostItem.status, 201);
    const lostKey = w.query(`SELECT r2_key FROM media_uploads WHERE id = ${lost.id}`)[0].r2_key;
    w.exec(`UPDATE media_uploads SET media_id = NULL WHERE id = ${lost.id}; DELETE FROM media WHERE id = ${lostItem.json.id};`);
    // An item names the object, the upload row lost its mark: the object must stay.
    const kept = await sendAll("application/pdf", "kept.pdf", PDF(21 * MIB));
    const keptItem = await complete(kept.id);
    const keptKey = w.query(`SELECT r2_key FROM media_uploads WHERE id = ${kept.id}`)[0].r2_key;
    w.exec(`UPDATE media_uploads SET media_id = NULL WHERE id = ${kept.id}`);
    // Past the TTL but inside the hour after it: the cron leaves both alone.
    w.exec(`UPDATE media_uploads SET created_at = ${Date.now() - DAY - 30 * 60_000} WHERE id IN (${lost.id}, ${kept.id})`);
    await cron(w, DAILY);
    await new Promise((ok) => setTimeout(ok, 500));
    assert.equal(w.query(`SELECT COUNT(*) AS n FROM media_uploads WHERE id IN (${lost.id}, ${kept.id})`)[0].n, 2, "not yet");
    w.exec(`UPDATE media_uploads SET created_at = ${Date.now() - DAY - 2 * 3_600_000} WHERE id IN (${lost.id}, ${kept.id})`);
    await cron(w, DAILY);
    await logged(new RegExp(`media upload ${lost.id}: merged object \\S+ had no item; deleted`));
    assert.equal(w.r2Size(lostKey), null, "the orphan is gone");
    assert.equal(w.r2Size(keptKey), 21 * MIB, "the item's object is kept");
    assert.equal((await api("GET", `/api/v1/media/${keptItem.json.id}/original`)).status, 200);
    assert.equal(w.query(`SELECT COUNT(*) AS n FROM media_uploads WHERE id IN (${lost.id}, ${kept.id})`)[0].n, 0, "both rows gone");
  });

  test("the cleanup holds to its subrequest budget with a backlog of stale uploads", async () => {
    await prerendered();
    // The costliest kind (merged with no item: abort, lookup, head, delete, row, release) and
    // plain unfinished ones with a part, more than one run may take.
    const ids = [];
    for (const name of ["b1.pdf", "b2.pdf"]) {
      const u = await sendAll("application/pdf", name, PDF(21 * MIB));
      const made = await complete(u.id);
      assert.equal(made.status, 201);
      w.exec(`UPDATE media_uploads SET media_id = NULL WHERE id = ${u.id}; DELETE FROM media WHERE id = ${made.json.id};`);
      ids.push(u.id);
    }
    for (let i = 0; i < 8; i++) {
      const u = await start({ mime: "application/pdf", name: `b-open-${i}.pdf`, bytes: 21 * MIB });
      assert.equal(u.status, 201, u.text);
      ids.push(u.json.id);
    }
    w.exec(`UPDATE media_uploads SET created_at = ${Date.now() - 2 * DAY} WHERE id IN (${ids.join(",")})`);
    const before = jobRuns(w, "media.uploads").length;
    await cron(w, DAILY);
    for (let i = 0; i < 50 && jobRuns(w, "media.uploads").length === before; i++) await new Promise((ok) => setTimeout(ok, 100));
    const runs = assertWithinBudget(jobRuns(w, "media.uploads"), "media.uploads");
    const last = runs.at(-1);
    assert.ok(last.counted > 6, `the run did work: ${JSON.stringify(last)}`);
    const left = w.query(`SELECT COUNT(*) AS n FROM media_uploads WHERE id IN (${ids.join(",")})`)[0].n;
    assert.ok(left < ids.length, "some were cleaned");
    // The next runs take the rest, each within its budget.
    for (let i = 0; i < 6 && w.query(`SELECT COUNT(*) AS n FROM media_uploads WHERE id IN (${ids.join(",")})`)[0].n > 0; i++) await cron(w, DAILY);
    await new Promise((ok) => setTimeout(ok, 300));
    assertWithinBudget(jobRuns(w, "media.uploads"), "media.uploads");
    assert.equal(w.query(`SELECT COUNT(*) AS n FROM media_uploads WHERE id IN (${ids.join(",")})`)[0].n, 0, "all cleaned in a few runs");
  });
});
