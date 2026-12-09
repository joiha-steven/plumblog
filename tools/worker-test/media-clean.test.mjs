// Cleaning existing media for anonymity mode (docs/ARCHITECTURE.md, Anonymity mode, "Cleaning
// existing media") through the real Worker, local D1 and R2: an item uploaded while the mode was
// off keeps its metadata and real name; stage + commit replaces it with stripped copies under
// media-clean/ and rewrites every place its name is stored; the trash route deletes the old objects
// (never while a file the item uses is missing, never a key an item uses). Refusals,
// a lost race, and a failure injected at each step (PLUMBLOG_TEST_PAUSES, tables test_pause and
// test_fail) must all leave every post showing its image, and finishing must reach the clean state.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { after, before, test } from "node:test";

import { r2File, startWorker } from "./harness.mjs";
import { r2, r2Row, renameR2 } from "./r2.mjs";

const DAY = 86_400_000;
const T = Date.now();
const sha = (b) => createHash("sha256").update(b).digest("hex");
const SESSION = randomBytes(32).toString("base64url");
const WRITER = randomBytes(32).toString("base64url");
const OTTO = randomBytes(32).toString("base64url");
const PIA = randomBytes(32).toString("base64url");
// The owner the calls act as by default. The batch tests switch to a second owner: the write
// limit (300 a minute) counts per user, and one owner would pass it over the whole file.
let who = "session";
const fixture = (n) => readFileSync(new URL(`./fixtures/gps/${n}`, import.meta.url));
const TELLS = ["Fixture", "http://ns.adobe.com", "GPS"];

let w;
before(async () => {
  w = await startWorker({
    // Discard keeps copies younger than five minutes; here every copy is old enough (the guard has its own test).
    vars: { PLUMBLOG_TEST_PAUSES: "1", PLUMBLOG_TEST_DISCARD_AGE_MS: "0" },
    seedSql: `INSERT INTO users (id, login, slug, display_name, bio, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', '', 'owner', NULL, NULL, ${T}, ${T}),
        (2, 'wren', 'wren', 'Wren', '', 'writer', NULL, NULL, ${T}, ${T}),
        (3, 'otto', 'otto', 'Otto', '', 'owner', NULL, NULL, ${T}, ${T}),
        (4, 'pia', 'pia', 'Pia', '', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(SESSION)}', 1, ${T}, ${T + DAY}), ('${sha(WRITER)}', 2, ${T}, ${T + DAY}), ('${sha(OTTO)}', 3, ${T}, ${T + DAY}), ('${sha(PIA)}', 4, ${T}, ${T + DAY});`,
  });
  reset();
});
after(async () => {
  await w?.stop();
});

const call = async (method, path, { body, auth = who, raw, query, on = w } = {}) => {
  const headers = { origin: on.url };
  if (auth === "session") headers.cookie = `__Host-plumblog_session=${SESSION}`;
  if (auth === "writer") headers.cookie = `__Host-plumblog_session=${WRITER}`;
  if (auth === "otto") headers.cookie = `__Host-plumblog_session=${OTTO}`;
  if (auth === "pia") headers.cookie = `__Host-plumblog_session=${PIA}`;
  if (body !== undefined) headers["content-type"] = "application/json";
  const q = query ? `?${new URLSearchParams(query)}` : "";
  const res = await fetch(`${on.url}${path}${q}`, { method, headers, body: raw ?? (body === undefined ? undefined : JSON.stringify(body)) });
  const text = await res.text();
  let json = null;
  try {
    json = text ? JSON.parse(text) : null;
  } catch {}
  return { status: res.status, json, text };
};
const setAnon = async (value) => assert.equal((await call("PUT", "/api/v1/settings/anonymity", { body: { value } })).status, 204);
const reset = () =>
  w.exec(
    "CREATE TABLE IF NOT EXISTS test_pause (point TEXT PRIMARY KEY, holder TEXT, released INTEGER NOT NULL DEFAULT 0); DELETE FROM test_pause; CREATE TABLE IF NOT EXISTS test_fail (point TEXT PRIMARY KEY); DELETE FROM test_fail; CREATE TABLE IF NOT EXISTS test_stem (stem TEXT NOT NULL, tries INTEGER NOT NULL); DELETE FROM test_stem;",
  );
const row = (id) => w.query(`SELECT r2_key, variants_json, sha256 FROM media WHERE id = ${id}`)[0];
/** The server's own "stripped under anonymity mode" marker of item `id` (0 or 1). */
const strippedOf = (id) => w.query(`SELECT stripped FROM media WHERE id = ${id}`)[0].stripped;
const keysOf = (id) => {
  const r = row(id);
  return [r.r2_key, ...JSON.parse(r.variants_json).map((v) => v.key)];
};
/** Every R2 key, from miniflare's own table. */
function r2Keys() {
  const f = r2File(w.state);
  if (!f) return [];
  const db = new DatabaseSync(f, { readOnly: true });
  try {
    return db.prepare("SELECT key FROM _mf_objects ORDER BY key").all().map((r) => r.key);
  } finally {
    db.close();
  }
}
const trashKeys = () => w.query("SELECT key FROM media_trash ORDER BY key").map((r) => r.key);
const stored = async (path) => Buffer.from(await (await fetch(`${w.url}${path}`, { headers: { origin: w.url, cookie: `__Host-plumblog_session=${SESSION}` } })).arrayBuffer());

let n = 0;
/**
 * An item as uploaded while the mode was off: photo.jpg (EXIF, XMP) under a real name, one WebP
 * size with EXIF, used by a published post. The mode is on again when this returns.
 */
async function oldItem() {
  n += 1;
  await setAnon(false);
  const photo = fixture("photo.jpg");
  const up = await call("POST", "/api/v1/media", { raw: photo, query: { name: `IMG_204${n} Olga holiday.jpg`, mime: "image/jpeg", width: 64, height: 48 } });
  assert.equal(up.status, 201, up.text);
  const size = fixture("photo.webp");
  const v = await call("POST", `/api/v1/media/${up.json.id}/variants`, { raw: size, query: { mime: "image/webp", width: 64, height: 48, sha256: sha(size) } });
  assert.equal(v.status, 201, v.text);
  const name = up.json.src.split("/").pop();
  assert.match(name, /olga-holiday\.jpg$/, "the real name is kept while off");
  const slug = `trip-${n}`;
  const post = await call("POST", "/api/v1/posts", { body: { lang: "en", slug, title: `Trip ${n}`, status: "published", markdown: `![Trip](/media/${up.json.id}/${name})\n` } });
  assert.equal(post.status, 201, post.text);
  await setAnon(true);
  return { id: up.json.id, name, slug, post: post.json.id };
}

/** Stages every part of item `id`: the commit body, or null when it is already clean. */
async function stageAll(id) {
  const o = await call("POST", `/api/v1/media/${id}/clean/stage`, { body: { part: "original" } });
  assert.equal(o.status, 200, o.text);
  if (o.json.clean) return null;
  const variants = [];
  const sizes = JSON.parse(row(id).variants_json);
  for (let i = 0; i < sizes.length; i++) {
    const s = await call("POST", `/api/v1/media/${id}/clean/stage`, { body: { part: i, stem: o.json.stem } });
    assert.equal(s.status, 200, s.text);
    variants.push({ index: i, key: s.json.key, bytes: s.json.bytes, sha256: s.json.sha256 });
  }
  assert.equal(o.json.sha256, null, "the original is not hashed");
  return { stem: o.json.stem, original: { key: o.json.key, bytes: o.json.bytes, etag: o.json.etag }, variants };
}
/** A commit body naming the copies item `id` already uses (its stem, keys, sizes and hashes). */
function othersBody(id) {
  const r = w.query(`SELECT r2_key, bytes, sha256, variants_json FROM media WHERE id = ${id}`)[0];
  const sizes = JSON.parse(r.variants_json);
  const original = { key: r.r2_key, bytes: r.bytes, etag: r2Row(w, r.r2_key).etag };
  return { stem: r.r2_key.split("/").pop().slice(0, 16), original, variants: sizes.map((v, index) => ({ index, key: v.key, bytes: v.bytes, sha256: v.sha256 })) };
}
const partsOf = (body) => [body.original.key, ...body.variants.map((v) => v.key)];
/** Commits items `[{ id, ...body }]` in one call. */
const commitAll = (items) => call("POST", "/api/v1/media/clean/commit", { body: { items } });
/** Commits one item: a batch of one. */
const commit = (id, body) => commitAll([{ id, ...body }]);
// Trash keeps keys queued less than this ago (TRASH_MIN_AGE_MS in api/v1/media_clean.rs).
const TRASH_AGE_MS = 2 * 60 * 1000;
/** Ages every queued key past that window, as if the client called a few minutes later. */
const ageTrash = () => w.exec(`UPDATE media_trash SET at = at - ${TRASH_AGE_MS + 1}`);
/** The trash route as a client calls it once the window has passed. */
const trash = () => {
  ageTrash();
  return trashNow();
};
const trashNow = () => call("POST", "/api/v1/media/clean/trash");
/** Hides an R2 object as if it were lost (HEAD answers none); `back()` restores it. */
const lose = (key) => {
  renameR2(w, key, `lost/${key}`);
  return { back: () => renameR2(w, `lost/${key}`, key) };
};

/**
 * The one check every scenario ends with: each post page shows images of its items, and every
 * image it names is served (old or new name, never a 404 image).
 */
async function everythingRenders(slugs) {
  for (const slug of slugs) {
    const res = await fetch(`${w.url}/${slug}`);
    const html = await res.text();
    assert.equal(res.status, 200, `/${slug}`);
    const paths = [...new Set([...html.matchAll(/\/media\/\d+\/[A-Za-z0-9._-]+/g)].map((m) => m[0]))];
    assert.ok(paths.length > 0, `/${slug} shows an image`);
    for (const p of paths) assert.equal((await fetch(`${w.url}${p}`)).status, 200, `${p} on /${slug}`);
  }
}

/**
 * Item `id` is clean once the trash route ran (as the client runs it after a commit): only
 * media-clean/ objects of its own in R2, nothing in the trash, no metadata.
 */
async function assertClean(id) {
  const t = await trash();
  assert.equal(t.status, 200, t.text);
  assert.deepEqual(t.json.failed, []);
  const keys = keysOf(id);
  for (const k of keys) assert.match(k, /^media-clean\/[A-Za-z0-9_-]{22}\/[0-9a-f]{16}(-\d+-[0-9a-f]{64})?\.(jpg|webp|avif)$/, k);
  const all = r2Keys();
  for (const k of keys) assert.ok(all.includes(k), `${k} exists`);
  assert.deepEqual(trashKeys(), [], "nothing left in media_trash");
  const out = await stored(`/api/v1/media/${id}/original`);
  for (const tell of TELLS) assert.ok(!out.includes(Buffer.from(tell)), `${tell} left in the original`);
  const name = keys[1].split("/").pop();
  const size = await stored(`/media/${id}/${name}`);
  for (const tell of TELLS) assert.ok(!size.includes(Buffer.from(tell)), `${tell} left in the size`);
}

const ROUTES = [
  ["POST", "/api/v1/media/1/clean/stage", { part: "original" }],
  ["POST", "/api/v1/media/clean/commit", { items: [{ id: 1, stem: "0123456789abcdef", original: {}, variants: [] }] }],
  ["POST", "/api/v1/media/clean/discard", { keys: [] }],
  ["POST", "/api/v1/media/clean/trash", undefined],
  ["GET", "/api/v1/media/clean/status", undefined],
];

test("mode off: every route is 409 media.anonymity_off; a writer is 403", async () => {
  await setAnon(false);
  await call("POST", "/api/v1/media", { raw: fixture("plain.png"), query: { name: "p.png", mime: "image/png", width: 64, height: 48 } });
  for (const [m, p, body] of ROUTES) {
    const r = await call(m, p, { body });
    assert.equal(r.status, 409, `${p}: ${r.text}`);
    assert.equal(r.json.error, "media.anonymity_off", p);
    const byWriter = await call(m, p, { body, auth: "writer" });
    assert.equal(byWriter.status, 403, `${p} writer: ${byWriter.text}`);
  }
  await setAnon(true);
  for (const [m, p, body] of ROUTES) assert.equal((await call(m, p, { body, auth: "writer" })).status, 403, `${p} writer, mode on`);
  assert.equal(r2Keys().filter((k) => k.startsWith("media-clean/")).length, 0, "nothing staged");
});

test("the stripped marker: 1 only for files stripped while the mode is on; a size added while off resets it", async () => {
  const photo = fixture("photo.jpg");
  const webp = fixture("photo.webp");
  const avif = fixture("photo.avif");
  const upload = async () => {
    const up = await call("POST", "/api/v1/media", { raw: photo, query: { name: "marker.jpg", mime: "image/jpeg", width: 64, height: 48 } });
    assert.equal(up.status, 201, up.text);
    return up.json.id;
  };
  const size = async (id, raw, mime) => {
    const v = await call("POST", `/api/v1/media/${id}/variants`, { raw, query: { mime, width: 64, height: 48, sha256: sha(raw) } });
    assert.equal(v.status, 201, v.text);
  };
  await setAnon(false);
  const off = await upload();
  assert.equal(strippedOf(off), 0, "an upload while off is not marked");
  await setAnon(true);
  await size(off, webp, "image/webp");
  assert.equal(strippedOf(off), 0, "a size stripped while on does not clean the original");
  const on = await upload();
  assert.equal(strippedOf(on), 1, "an upload while on is marked in its insert");
  await size(on, webp, "image/webp");
  assert.equal(strippedOf(on), 1, "a size added while on keeps the mark");
  await setAnon(false);
  await size(on, avif, "image/avif");
  assert.equal(strippedOf(on), 0, "a size added while off resets the mark");
  await setAnon(true);
});

test("stage + commit cleans an old item everywhere it is named", async () => {
  const it = await oldItem();
  const old = keysOf(it.id);
  const oldSize = old[1].split("/").pop();
  assert.ok((await stored(`/api/v1/media/${it.id}/original`)).includes(Buffer.from("Fixture")), "the old item has EXIF");
  // Other places that name it: the site icon, a theme option, an older revision.
  assert.equal((await call("PUT", "/api/v1/settings/site_icon", { body: { value: `/media/${it.id}/${it.name}` } })).status, 204);
  w.exec(`INSERT INTO extension_options (owner_kind, owner_id, key, value_json, updated_at) VALUES ('theme', 'spring', 'logo_test', '"/media/${it.id}/${oldSize}"', 1)`);
  w.exec(`INSERT INTO revisions (post_id, author_id, title, markdown, created_at) VALUES (${it.post}, 1, 'old', 'before ![x](/media/${it.id}/${it.name})', 1)`);
  const version = w.query(`SELECT version FROM posts WHERE id = ${it.post}`)[0].version;

  const body = await stageAll(it.id);
  assert.deepEqual(keysOf(it.id), old, "staging changes nothing in the row");
  assert.equal(strippedOf(it.id), 0, "an item uploaded while off is not marked");
  const r = await commit(it.id, body);
  assert.equal(r.status, 200, r.text);
  assert.equal(strippedOf(it.id), 1, "the commit marks the row in its row update");
  assert.deepEqual(r.json.old_keys_left, old, "the commit queues the old keys");
  assert.ok(r.json.d1_rows_read > 0, `D1 rows read: ${r.text}`);
  assert.ok(r.json.d1_rows_written > 0, `D1 rows written: ${r.text}`);
  assert.deepEqual(trashKeys(), [...old].sort());
  for (const k of old) assert.ok(r2Keys().includes(k), `${k} kept until the trash route`);
  assert.equal(row(it.id).sha256, null, "a cleaned original keeps no hash");
  await assertClean(it.id);
  const mine = r2Keys().filter((k) => old.includes(k));
  assert.deepEqual(mine, [], "the old objects are deleted by the trash route");
  const [orig, size] = keysOf(it.id).map((k) => k.split("/").pop());
  const p = w.query(`SELECT markdown, html, version FROM posts WHERE id = ${it.post}`)[0];
  for (const text of [p.markdown, p.html]) {
    assert.ok(!text.includes(it.name) && !text.includes(oldSize), text);
    assert.ok(text.includes(`/media/${it.id}/${orig}`), text);
  }
  assert.equal(p.version, version + 1, "the post's version moved");
  assert.match(w.query(`SELECT markdown FROM revisions WHERE post_id = ${it.post} AND title = 'old'`)[0].markdown, new RegExp(`/media/${it.id}/${orig}`));
  assert.equal(w.query("SELECT value_json FROM settings WHERE key = 'site_icon'")[0].value_json, `"/media/${it.id}/${orig}"`);
  assert.equal(w.query("SELECT value_json FROM extension_options WHERE key = 'logo_test'")[0].value_json, `"/media/${it.id}/${size}"`);
  const fts = w.query(`SELECT body FROM posts_fts WHERE rowid = ${it.post}`)[0].body;
  assert.ok(!fts.includes(it.name), "search text has no old name");
  await everythingRenders([it.slug]);
  const page = await (await fetch(`${w.url}/${it.slug}`)).text();
  assert.ok(page.includes(`/media/${it.id}/${orig}`), "the page shows the new name");
  assert.equal((await fetch(`${w.url}/media/${it.id}/${it.name}`)).status, 404, "the old URL is gone");
  assert.equal((await fetch(`${w.url}/media/${it.id}/${oldSize}`)).status, 404, "the old size URL is gone");
  // Stripped, it still draws the same picture: same size as the upload's header says.
  const out = await stored(`/api/v1/media/${it.id}/original`);
  assert.equal(out.readUInt16BE(0), 0xffd8, "still a JPEG");

  // Already clean: nothing is copied.
  const before = r2Keys();
  const again = await call("POST", `/api/v1/media/${it.id}/clean/stage`, { body: { part: "original" } });
  assert.equal(again.status, 200, again.text);
  assert.deepEqual(again.json, { clean: true, key: null, bytes: null, sha256: null, etag: null, stem: null });
  assert.deepEqual(r2Keys(), before);
});

/** A published post that only links item `it` (a Markdown link and an absolute URL, no image). */
async function linkPost(it) {
  const slug = `links-${it.id}`;
  const markdown = `See [the original](/media/${it.id}/${it.name}) or ${w.url}/media/${it.id}/${it.name}\n`;
  const post = await call("POST", "/api/v1/posts", { body: { lang: "en", slug, title: `Links ${it.id}`, status: "published", markdown } });
  assert.equal(post.status, 201, post.text);
  // Since media files (#286) a link to one of our items counts as the post using it; a clean renames the item's files, never its id, so the row stays right.
  assert.deepEqual(w.query(`SELECT media_id FROM post_media WHERE post_id = ${post.json.id}`), [{ media_id: it.id }], "a link lists the item it links");
  w.exec(`INSERT INTO revisions (post_id, author_id, title, markdown, created_at) VALUES (${post.json.id}, 1, 'link rev', '${markdown}', 1)`);
  return { slug, id: post.json.id };
}

test("a post that only links the original is renamed, and its links answer 200", async () => {
  const it = await oldItem();
  const link = await linkPost(it);
  const ftsBefore = w.query(`SELECT body FROM posts_fts WHERE rowid = ${link.id}`)[0].body;
  const r = await commit(it.id, await stageAll(it.id));
  assert.equal(r.status, 200, r.text);
  const orig = keysOf(it.id)[0].split("/").pop();
  const p = w.query(`SELECT markdown, html FROM posts WHERE id = ${link.id}`)[0];
  const rev = w.query(`SELECT markdown FROM revisions WHERE post_id = ${link.id} AND title = 'link rev'`)[0].markdown;
  for (const [where, text] of [["markdown", p.markdown], ["html", p.html], ["revision", rev]]) {
    assert.ok(!text.includes(it.name), `${where} keeps the old name: ${text}`);
    assert.ok(text.includes(`${w.url}/media/${it.id}/${orig}`), `${where} absolute URL renamed: ${text}`);
    assert.ok(text.includes(`(/media/${it.id}/${orig})`) || text.includes(`"/media/${it.id}/${orig}"`), `${where} link renamed: ${text}`);
  }
  const fts = w.query(`SELECT body FROM posts_fts WHERE rowid = ${link.id}`)[0].body;
  assert.ok(ftsBefore.includes(it.name), `the absolute URL is in the search text: ${ftsBefore}`);
  assert.ok(!fts.includes(it.name) && fts.includes(orig), `search text renamed: ${fts}`);
  // The clean renames files, not ids: the link still holds the item, no row is left on another id.
  assert.deepEqual(w.query(`SELECT media_id FROM post_media WHERE post_id = ${link.id}`), [{ media_id: it.id }]);
  await everythingRenders([link.slug, it.slug]);
});

test("pending webhook payloads, comments, a bio, a series description and an excerpt are renamed", async () => {
  const it = await oldItem();
  const path = `/media/${it.id}/${it.name}`;
  const other = await call("POST", "/api/v1/posts", { body: { lang: "en", slug: `excerpt-${it.id}`, title: "Excerpt", status: "published", markdown: "No media here.\n" } });
  assert.equal(other.status, 201, other.text);
  w.exec(`UPDATE posts SET excerpt = 'Cover: ${path}' WHERE id = ${other.json.id};
    INSERT INTO comments (post_id, author_name, body, body_html, status, created_at) VALUES (${it.post}, 'Ann', 'look ${path}', '<p><a href="${path}">look</a></p>', 'approved', ${T});
    UPDATE users SET bio = 'me: ${w.url}${path}' WHERE id = 1;
    INSERT INTO series (slug, title, description) VALUES ('s-${it.id}', 'S', 'banner ${path}');
    INSERT OR IGNORE INTO webhooks (id, url, events, secret, enabled, created_at) VALUES (900, 'https://example.com/h', 'post.published', 'k', 1, ${T});
    INSERT INTO webhook_deliveries (webhook_id, msg_id, event, payload, next_at_ms, created_at_ms) VALUES
      (900, 'msg_pending_${it.id}', 'post.published', '{"markdown":"${path}"}', ${T + DAY}, ${T}),
      (900, 'msg_done_${it.id}', 'post.published', '{"markdown":"${path}"}', NULL, ${T});`);
  const version = w.query(`SELECT version FROM posts WHERE id = ${other.json.id}`)[0].version;
  const r = await commit(it.id, await stageAll(it.id));
  assert.equal(r.status, 200, r.text);
  const now = `/media/${it.id}/${keysOf(it.id)[0].split("/").pop()}`;
  const comment = w.query(`SELECT body, body_html FROM comments WHERE post_id = ${it.post} AND author_name = 'Ann'`)[0];
  const got = {
    excerpt: w.query(`SELECT excerpt FROM posts WHERE id = ${other.json.id}`)[0].excerpt,
    comment: comment.body,
    commentHtml: comment.body_html,
    bio: w.query("SELECT bio FROM users WHERE id = 1")[0].bio,
    series: w.query(`SELECT description FROM series WHERE slug = 's-${it.id}'`)[0].description,
    pending: w.query(`SELECT payload FROM webhook_deliveries WHERE msg_id = 'msg_pending_${it.id}'`)[0].payload,
  };
  assert.deepEqual(got, {
    excerpt: `Cover: ${now}`,
    comment: `look ${now}`,
    commentHtml: `<p><a href="${now}">look</a></p>`,
    bio: `me: ${w.url}${now}`,
    series: `banner ${now}`,
    pending: `{"markdown":"${now}"}`,
  });
  const done = w.query(`SELECT payload FROM webhook_deliveries WHERE msg_id = 'msg_done_${it.id}'`)[0].payload;
  assert.equal(done, `{"markdown":"${path}"}`, "a finished delivery is history, not rewritten");
  assert.equal(w.query(`SELECT version FROM posts WHERE id = ${other.json.id}`)[0].version, version + 1, "an excerpt change moves the version");
  await everythingRenders([it.slug]);
});

test("a commit with a wrong etag or hash, a wrong key or another item's key changes nothing", async () => {
  const done = await oldItem();
  assert.equal((await commit(done.id, await stageAll(done.id))).status, 200);
  const it = await oldItem();
  const body = await stageAll(it.id);
  const snapshot = () => JSON.stringify([row(it.id), w.query(`SELECT markdown, html, version FROM posts WHERE id = ${it.post}`), trashKeys()]);
  const was = snapshot();
  const cases = [
    ["wrong etag", { ...body, original: { ...body.original, etag: "0".repeat(32) } }, 400],
    ["no etag", { ...body, original: { key: body.original.key, bytes: body.original.bytes, sha256: "0".repeat(64) } }, 400],
    ["wrong size sha256", { ...body, variants: body.variants.map((v) => ({ ...v, sha256: "0".repeat(64) })) }, 400],
    ["wrong bytes", { ...body, original: { ...body.original, bytes: body.original.bytes + 1 } }, 400],
    ["live key", { ...body, original: { ...body.original, key: row(it.id).r2_key } }, 400],
    ["other stem", { ...body, stem: "fedcba9876543210" }, 400],
    ["missing size", { ...body, variants: [] }, 400],
    ["no such copy", { ...body, original: { ...body.original, key: body.original.key.replace(/\/[^/]+\//, `/${"A".repeat(22)}/`) } }, 400],
    ["another item's keys", othersBody(done.id), 409],
  ];
  for (const [why, b, status] of cases) {
    const r = await commit(it.id, b);
    assert.equal(r.status, status, `${why}: ${r.text}`);
    if (status === 409) assert.equal(r.json.error, "media.clean_conflict", why);
    assert.equal(r.json.media_id, it.id, `${why}: the error names the item`);
    assert.equal(snapshot(), was, `${why}: nothing changed`);
  }
  await everythingRenders([it.slug, done.slug]);
  // The good body still commits.
  assert.equal((await commit(it.id, body)).status, 200);
  await assertClean(it.id);
});

test("discard refuses live keys and keeps keys an item uses", async () => {
  const it = await oldItem();
  const body = await stageAll(it.id);
  const live = row(it.id).r2_key;
  const bad = await call("POST", "/api/v1/media/clean/discard", { body: { keys: [body.original.key, live] } });
  assert.equal(bad.status, 400, bad.text);
  assert.ok(r2Keys().includes(body.original.key) && r2Keys().includes(live), "nothing deleted");
  assert.equal((await commit(it.id, body)).status, 200);
  const used = await call("POST", "/api/v1/media/clean/discard", { body: { keys: partsOf(body) } });
  assert.equal(used.status, 200, used.text);
  assert.deepEqual(used.json, { deleted: [], in_use: partsOf(body), young: [], failed: [] });
  await assertClean(it.id);
  await everythingRenders([it.slug]);
});

test("two cleans at once: one commit wins, the other is 409 and changes nothing", async () => {
  reset();
  const it = await oldItem();
  const a = await stageAll(it.id);
  const b = await stageAll(it.id);
  w.exec("INSERT INTO test_pause (point) VALUES ('clean:before_batch')");
  const held = commit(it.id, a);
  try {
    await until(() => w.query("SELECT holder FROM test_pause")[0]?.holder, "commit A held");
    const won = await commit(it.id, b);
    assert.equal(won.status, 200, won.text);
  } finally {
    w.exec("UPDATE test_pause SET released = 1");
  }
  const lost = await held;
  reset();
  assert.equal(lost.status, 409, lost.text);
  assert.equal(lost.json.error, "media.clean_conflict");
  assert.deepEqual(keysOf(it.id), partsOf(b), "the row holds the winner's copies");
  const md = w.query(`SELECT markdown, version FROM posts WHERE id = ${it.post}`)[0];
  assert.equal(md.markdown.match(/\/media\/\d+\/[0-9a-f]{16}\.jpg/g).length, 1, "rewritten once");
  assert.equal(md.markdown, `![Trip](/media/${it.id}/${partsOf(b)[0].split("/").pop()})\n`);
  // The loser cleans up its own copies.
  const d = await call("POST", "/api/v1/media/clean/discard", { body: { keys: partsOf(a) } });
  assert.equal(d.status, 200, d.text);
  assert.deepEqual(d.json, { deleted: partsOf(a), in_use: [], young: [], failed: [] });
  for (const k of partsOf(a)) assert.ok(!r2Keys().includes(k), `${k} discarded`);
  await assertClean(it.id);
  await everythingRenders([it.slug]);
});

/** Polls (bounded) until `ok()` holds. */
async function until(ok, what, ms = 8_000) {
  const end = Date.now() + ms;
  while (!ok()) {
    if (Date.now() > end) assert.fail(`timed out waiting for: ${what}`);
    await new Promise((r) => setTimeout(r, 20));
  }
}

// wrangler forwards the Worker's log a moment after the answer, so a log line is waited for.
const logged = (text, what) => until(() => w.log().includes(text), what);

const unreferenced = () => {
  const used = new Set(w.query("SELECT r2_key, variants_json FROM media").flatMap((r) => [r.r2_key, ...JSON.parse(r.variants_json).map((v) => v.key)]));
  return r2Keys().filter((k) => k.startsWith("media-clean/") && !used.has(k));
};

test("a failure after a stage put: the item is unchanged, a new run cleans it", async () => {
  reset();
  const it = await oldItem();
  const old = keysOf(it.id);
  const strays = unreferenced();
  w.exec("INSERT INTO test_fail (point) VALUES ('clean:staged')");
  const r = await call("POST", `/api/v1/media/${it.id}/clean/stage`, { body: { part: "original" } });
  reset();
  assert.equal(r.status, 500, r.text);
  assert.deepEqual(keysOf(it.id), old);
  await everythingRenders([it.slug]);
  // The client never learnt the copy's key: it stays until discarded by hand (documented).
  const orphan = unreferenced().filter((k) => !strays.includes(k));
  assert.equal(orphan.length, 1, "one staged copy left");
  assert.equal((await commit(it.id, await stageAll(it.id))).status, 200);
  await assertClean(it.id);
  await everythingRenders([it.slug]);
  assert.deepEqual((await call("POST", "/api/v1/media/clean/discard", { body: { keys: orphan } })).json.deleted, orphan);
});

test("a failure inside commit before the batch: nothing changes; discard and a new run finish", async () => {
  reset();
  const it = await oldItem();
  const old = keysOf(it.id);
  const body = await stageAll(it.id);
  w.exec("INSERT INTO test_fail (point) VALUES ('clean:before_batch')");
  const r = await commit(it.id, body);
  reset();
  assert.equal(r.status, 500, r.text);
  assert.deepEqual(keysOf(it.id), old);
  assert.deepEqual(trashKeys(), []);
  await everythingRenders([it.slug]);
  const d = await call("POST", "/api/v1/media/clean/discard", { body: { keys: partsOf(body) } });
  assert.deepEqual(d.json.deleted, partsOf(body));
  assert.equal((await commit(it.id, await stageAll(it.id))).status, 200);
  await assertClean(it.id);
  await everythingRenders([it.slug]);
});

test("a failure after the batch: posts show the new copies; the trash route finishes", async () => {
  reset();
  const it = await oldItem();
  const old = keysOf(it.id);
  const body = await stageAll(it.id);
  w.exec("INSERT INTO test_fail (point) VALUES ('clean:after_batch')");
  const r = await commit(it.id, body);
  reset();
  assert.equal(r.status, 500, r.text);
  assert.deepEqual(keysOf(it.id), partsOf(body), "the batch landed");
  assert.deepEqual(trashKeys(), [...old].sort(), "the old keys wait in media_trash");
  for (const k of old) assert.ok(r2Keys().includes(k), `${k} left`);
  await everythingRenders([it.slug]);
  const t = await trash();
  assert.equal(t.status, 200, t.text);
  assert.deepEqual(t.json, { deleted: [...old].sort(), failed: [], more: false, young: [] });
  for (const k of old) assert.ok(!r2Keys().includes(k), `${k} deleted`);
  await assertClean(it.id);
  await everythingRenders([it.slug]);
  // Nothing is deleted twice: the table is empty, a second call does nothing.
  assert.deepEqual((await trash()).json, { deleted: [], failed: [], more: false, young: [] });
});

test("trash deletes nothing while a file the item uses now is missing", async () => {
  reset();
  const it = await oldItem();
  const old = keysOf(it.id);
  const body = await stageAll(it.id);
  // A commit cut off after its batch: the row is on the copies, the old keys wait in the trash.
  w.exec("INSERT INTO test_fail (point) VALUES ('clean:after_batch')");
  assert.equal((await commit(it.id, body)).status, 500);
  reset();
  const missing = body.variants[0].key;
  const lost = lose(missing);
  try {
    const t = await trash();
    assert.equal(t.status, 409, t.text);
    assert.equal(t.json.error, "media.clean_missing");
    for (const k of old) assert.ok(r2Keys().includes(k), `${k} kept: it may be the only copy left`);
    assert.deepEqual(trashKeys(), [...old].sort(), "the trash rows stay");
    await logged(`media ${it.id}: ${missing}`, "the log names the item and the missing key");
  } finally {
    // A file left lost fails every later test with `media.clean_missing` (#522).
    lost.back();
  }
  // The file is back: the same call now finishes.
  await assertClean(it.id);
  await everythingRenders([it.slug]);
});

test("trash never deletes a key an item uses, as its original or as a size", async () => {
  const it = await oldItem();
  const [orig, size] = keysOf(it.id);
  w.exec(`INSERT INTO media_trash (key, media_id, at) VALUES ('${size}', ${it.id}, 1), ('${orig}', ${it.id}, 1)`);
  try {
    const t = await trash();
    assert.equal(t.status, 200, t.text);
    assert.deepEqual(t.json, { deleted: [], failed: [], more: false, young: [] });
    assert.ok(r2Keys().includes(size) && r2Keys().includes(orig), "both kept");
    await everythingRenders([it.slug]);
  } finally {
    w.exec(`DELETE FROM media_trash WHERE key IN ('${size}', '${orig}')`);
  }
});

/** Runs `held` until it holds at `point`, then `between()`, then releases it; its answer. */
async function holdAt(point, held, between) {
  reset();
  w.exec(`INSERT INTO test_pause (point) VALUES ('${point}')`);
  const run = held();
  try {
    await until(() => w.query("SELECT holder FROM test_pause")[0]?.holder, `${point} reached`);
    await between();
  } finally {
    w.exec("UPDATE test_pause SET released = 1");
  }
  const res = await run;
  reset();
  return res;
}
const version = () => w.query("SELECT content_version FROM site WHERE id = 1")[0].content_version;

test("a discard racing a commit: the commit undoes itself and the old image keeps showing", async () => {
  const it = await oldItem();
  const link = await linkPost(it);
  w.exec(`INSERT INTO comments (post_id, author_name, body, status, created_at) VALUES (${it.post}, 'Undo', 'see /media/${it.id}/${it.name}', 'approved', ${T})`);
  const linked = () => w.query(`SELECT (SELECT markdown || html FROM posts WHERE id = ${link.id}) || (SELECT body FROM comments WHERE author_name = 'Undo') AS t`)[0].t;
  const linkedBefore = linked();
  const old = keysOf(it.id);
  const body = await stageAll(it.id);
  const res = await holdAt("clean:before_batch", () => commit(it.id, body), async () => {
    const d = await call("POST", "/api/v1/media/clean/discard", { body: { keys: partsOf(body) } });
    assert.deepEqual(d.json.deleted, partsOf(body), "no row uses them yet, so they go");
  });
  assert.equal(linked(), linkedBefore, "the link-only post and the comment are back on the old name");
  assert.equal(res.status, 409, res.text);
  assert.equal(res.json.error, "media.clean_conflict");
  assert.deepEqual(keysOf(it.id), old, "the row is back on its old keys");
  assert.equal(strippedOf(it.id), 0, "the undo puts the old marker back");
  for (const k of old) assert.ok(r2Keys().includes(k), `${k} kept`);
  assert.deepEqual(trashKeys(), []);
  const md = w.query(`SELECT markdown, html FROM posts WHERE id = ${it.post}`)[0];
  assert.ok(md.markdown.includes(it.name) && md.html.includes(it.name), "the old name is back in the post");
  await everythingRenders([it.slug]);
  assert.equal((await commit(it.id, await stageAll(it.id))).status, 200);
  await assertClean(it.id);
  await everythingRenders([it.slug]);
});

test("discard keeps copies younger than five minutes", async () => {
  const w2 = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, bio, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', '', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(SESSION)}', 1, ${T}, ${T + DAY});`,
  });
  try {
    // Uploaded while the mode is off: an upload made with it on is already clean and stages nothing.
    const up = await call("POST", "/api/v1/media", { raw: fixture("photo.jpg"), query: { name: "x.jpg", mime: "image/jpeg", width: 64, height: 48 }, on: w2 });
    assert.equal(up.status, 201, up.text);
    assert.equal((await call("PUT", "/api/v1/settings/anonymity", { body: { value: true }, on: w2 })).status, 204);
    const s = await call("POST", `/api/v1/media/${up.json.id}/clean/stage`, { body: { part: "original" }, on: w2 });
    assert.equal(s.status, 200, s.text);
    const d = await call("POST", "/api/v1/media/clean/discard", { body: { keys: [s.json.key] }, on: w2 });
    assert.equal(d.status, 200, d.text);
    assert.deepEqual(d.json, { deleted: [], in_use: [], young: [s.json.key], failed: [] });
  } finally {
    await w2.stop();
  }
});

// version-moves: MediaCleanCommit
test("two commits with the same body: one 200, one 409; the version moves, the trash written once", async () => {
  const it = await oldItem();
  const old = keysOf(it.id);
  const body = await stageAll(it.id);
  const v0 = version();
  let won;
  const res = await holdAt("clean:before_batch", () => commit(it.id, body), async () => {
    won = await commit(it.id, body);
  });
  assert.equal(won.status, 200, won.text);
  assert.equal(res.status, 409, res.text);
  assert.equal(res.json.error, "media.clean_conflict");
  // The triggers of 0039 bump once per statement that changes a reader row, so the count is
  // not pinned: only that the winner moved it.
  assert.ok(version() > v0, "content_version moved");
  assert.deepEqual(trashKeys(), [...old].sort(), "the winner queued the old keys once; the loser none");
  await assertClean(it.id);
  for (const k of old) assert.ok(!r2Keys().includes(k), `${k} deleted`);
  await everythingRenders([it.slug]);
});

test("the same commit sent again after a lost answer is 200; the trash route deletes", async () => {
  reset();
  const it = await oldItem();
  const old = keysOf(it.id);
  const body = await stageAll(it.id);
  w.exec("INSERT INTO test_fail (point) VALUES ('clean:after_batch')");
  assert.equal((await commit(it.id, body)).status, 500);
  reset();
  const again = await commit(it.id, body);
  assert.equal(again.status, 200, again.text);
  assert.deepEqual(again.json, { old_keys_left: [], d1_rows_read: 0, d1_rows_written: 0 });
  for (const k of old) assert.ok(r2Keys().includes(k), `${k} kept: a commit deletes nothing`);
  await assertClean(it.id);
  for (const k of old) assert.ok(!r2Keys().includes(k), `${k} deleted`);
  await everythingRenders([it.slug]);
});

test("staging counts against the daily upload cap", async () => {
  const it = await oldItem();
  const before = r2Keys();
  assert.equal((await call("PUT", "/api/v1/settings/upload_daily_bytes", { body: { value: 0 } })).status, 204);
  try {
    const r = await call("POST", `/api/v1/media/${it.id}/clean/stage`, { body: { part: "original" } });
    assert.equal(r.status, 429, r.text);
    assert.equal(r.json.error, "media.daily_quota");
    assert.deepEqual(r2Keys(), before, "nothing written");
  } finally {
    assert.equal((await call("DELETE", "/api/v1/settings/upload_daily_bytes")).status, 204);
  }
  await everythingRenders([it.slug]);
});

test("a size added while a clean commits is refused, and the old name never comes back", async () => {
  const it = await oldItem();
  const oldDir = keysOf(it.id)[0].split("/").slice(0, 2).join("/") + "/";
  const body = await stageAll(it.id);
  const avif = fixture("photo.avif");
  const add = () => call("POST", `/api/v1/media/${it.id}/variants`, { raw: avif, query: { mime: "image/avif", width: 64, height: 48, sha256: sha(avif) } });
  const res = await holdAt("variant:before_swap", add, async () => {
    const c = await commit(it.id, body);
    assert.equal(c.status, 200, c.text);
  });
  assert.equal(res.status, 409, res.text);
  assert.equal(res.json.error, "media.clean_conflict");
  await assertClean(it.id);
  // The old objects go with the trash route; the refused size's object was deleted by its own request.
  assert.deepEqual(r2Keys().filter((k) => k.startsWith(oldDir)), [], "the refused size's object is deleted too");
  // Added again, it is named after the cleaned original.
  const again = await add();
  assert.equal(again.status, 201, again.text);
  for (const k of keysOf(it.id)) assert.match(k, /^media-clean\//);
  await everythingRenders([it.slug]);
});

test("a discard that HEADs before a commit lands keeps the copies; a spare copy of a committed stem too", async () => {
  const it = await oldItem();
  const body = await stageAll(it.id);
  // A size staged twice (a resend after a lost answer): the spare copy shares the run's stem.
  const spare = await call("POST", `/api/v1/media/${it.id}/clean/stage`, { body: { part: 0, stem: body.stem } });
  assert.equal(spare.status, 200, spare.text);
  assert.notEqual(spare.json.key, body.variants[0].key);
  const res = await holdAt("clean:discard_headed", () => call("POST", "/api/v1/media/clean/discard", { body: { keys: partsOf(body) } }), async () => {
    const c = await commit(it.id, body);
    assert.equal(c.status, 200, c.text);
  });
  assert.equal(res.status, 200, res.text);
  assert.deepEqual(res.json.deleted, [], "nothing the committed row names is deleted");
  assert.deepEqual(res.json.in_use, partsOf(body));
  for (const k of partsOf(body)) assert.ok(r2Keys().includes(k), `${k} kept`);
  const d = await call("POST", "/api/v1/media/clean/discard", { body: { keys: [spare.json.key] } });
  assert.equal(d.status, 200, d.text);
  assert.deepEqual(d.json, { deleted: [], in_use: [spare.json.key], young: [], failed: [] }, "kept by its stem");
  assert.ok(r2Keys().includes(spare.json.key));
  await assertClean(it.id);
  await everythingRenders([it.slug]);
});

/** Everything a commit may change for `items`, as one string. */
function batchState(items, { withVersion = true } = {}) {
  const each = items.map((it) => [
    w.query(`SELECT r2_key, variants_json, sha256, bytes, clean_run FROM media WHERE id = ${it.id}`),
    w.query(`SELECT markdown, html, excerpt, version FROM posts WHERE id = ${it.post}`),
    w.query(`SELECT markdown FROM revisions WHERE post_id = ${it.post} ORDER BY id`),
    w.query(`SELECT body, body_html FROM comments WHERE post_id = ${it.post} ORDER BY id`),
    w.query(`SELECT body FROM posts_fts WHERE rowid = ${it.post}`),
  ]);
  return JSON.stringify([each, trashKeys(), withVersion ? version() : null]);
}
/** Item `it` named in a comment and an older revision too. */
function moreNames(it) {
  const path = `/media/${it.id}/${it.name}`;
  w.exec(`INSERT INTO comments (post_id, author_name, body, status, created_at) VALUES (${it.post}, 'Batch', 'see ${path}', 'approved', ${T});
    INSERT INTO revisions (post_id, author_id, title, markdown, created_at) VALUES (${it.post}, 1, 'older', 'was ![x](${path})', 1);`);
}
/** Stages every item of `items`: the commit's `items`. */
async function stageItems(items) {
  const out = [];
  for (const it of items) out.push({ id: it.id, ...(await stageAll(it.id)) });
  return out;
}

test("a batch of three commits in one call: every item clean, the version moves", async () => {
  who = "otto";
  const items = [await oldItem(), await oldItem(), await oldItem()];
  for (const it of items) moreNames(it);
  const old = items.map((it) => keysOf(it.id));
  const bodies = await stageItems(items);
  const v0 = version();
  const r = await commitAll(bodies);
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(r.json.old_keys_left, old.flat(), "every item's old keys are queued");
  assert.ok(version() > v0, "the batch moved the content version");
  for (const [i, it] of items.entries()) {
    assert.deepEqual(keysOf(it.id), partsOf(bodies[i]));
    const orig = partsOf(bodies[i])[0].split("/").pop();
    const texts = [
      w.query(`SELECT markdown FROM posts WHERE id = ${it.post}`)[0].markdown,
      w.query(`SELECT markdown FROM revisions WHERE post_id = ${it.post} AND title = 'older'`)[0].markdown,
      w.query(`SELECT body FROM comments WHERE post_id = ${it.post} AND author_name = 'Batch'`)[0].body,
    ];
    for (const t of texts) assert.ok(t.includes(`/media/${it.id}/${orig}`) && !t.includes(it.name), t);
  }
  for (const it of items) await assertClean(it.id);
  await everythingRenders(items.map((it) => it.slug));
});

test("a batch whose middle item lost its race changes nothing for any of the three", async () => {
  who = "otto";
  const items = [await oldItem(), await oldItem(), await oldItem()];
  for (const it of items) moreNames(it);
  const bodies = await stageItems(items);
  const avif = fixture("photo.avif");
  let before;
  const res = await holdAt("clean:before_batch", () => commitAll(bodies), async () => {
    // A size added to the middle item after it was staged: its row no longer matches.
    const add = await call("POST", `/api/v1/media/${items[1].id}/variants`, { raw: avif, query: { mime: "image/avif", width: 64, height: 48, sha256: sha(avif) } });
    assert.equal(add.status, 201, add.text);
    before = batchState(items, { withVersion: false });
  });
  assert.equal(res.status, 409, res.text);
  assert.equal(res.json.error, "media.clean_conflict");
  assert.equal(res.json.media_id, items[1].id, "the error names the middle item");
  // The first item's rows moved and moved back inside the batch: the triggers of migration
  // 0039 bump the version for each move (a spare cache miss, never a stale page).
  assert.equal(batchState(items, { withVersion: false }), before, "no row, post, revision, comment, search text or trash entry changed");
  await everythingRenders(items.map((it) => it.slug));
  // Staged again, the same three commit.
  assert.equal((await commitAll(await stageItems(items))).status, 200);
  for (const it of items) await assertClean(it.id);
  await everythingRenders(items.map((it) => it.slug));
});

test("a copy gone after the batch undoes every item of it", async () => {
  who = "otto";
  const items = [await oldItem(), await oldItem(), await oldItem()];
  const old = items.map((it) => keysOf(it.id));
  const bodies = await stageItems(items);
  // The middle row reads 1 when the commit loads it, so an undo that writes 0 instead of the
  // value it read fails here.
  w.exec(`UPDATE media SET stripped = 1 WHERE id = ${items[1].id}`);
  const marks = items.map((it) => strippedOf(it.id));
  assert.deepEqual(marks, [0, 1, 0]);
  let lost;
  const res = await holdAt("clean:after_batch", () => commitAll(bodies), async () => {
    lost = lose(bodies[2].variants[0].key);
  });
  assert.equal(res.status, 409, res.text);
  assert.equal(res.json.error, "media.clean_conflict");
  assert.equal(res.json.media_id, items[2].id);
  for (const [i, it] of items.entries()) {
    assert.deepEqual(keysOf(it.id), old[i], `item ${i} is back on its old keys`);
    assert.equal(strippedOf(it.id), marks[i], `item ${i} is back on its old marker`);
  }
  assert.deepEqual(trashKeys(), []);
  await everythingRenders(items.map((it) => it.slug));
  lost.back();
});

test("an upload of the same bytes between the batch and its undo: the undo still puts the old image back", async () => {
  who = "otto";
  // An item stored while off with its hash (the client sent it), so dedupe knows it.
  await setAnon(false);
  const photo = fixture("photo.jpg");
  const query = { name: "same bytes.jpg", mime: "image/jpeg", width: 64, height: 48, sha256: sha(photo) };
  const up = await call("POST", "/api/v1/media", { raw: photo, query });
  assert.equal(up.status, 201, up.text);
  const name = up.json.src.split("/").pop();
  const slug = "same-bytes";
  const post = await call("POST", "/api/v1/posts", { body: { lang: "en", slug, title: "Same bytes", status: "published", markdown: `![Same](/media/${up.json.id}/${name})\n` } });
  assert.equal(post.status, 201, post.text);
  await setAnon(true);
  // The hash of the stored body (GPS is scrubbed even while off): what a retry is found by.
  const hash = row(up.json.id).sha256;
  assert.match(hash ?? "", /^[0-9a-f]{64}$/, "the row holds its hash");
  const old = keysOf(up.json.id);
  const body = await stageAll(up.json.id);
  let again;
  let lost;
  const res = await holdAt("clean:after_batch", () => commit(up.json.id, body), async () => {
    // The batch cleared the row's hash, so dedupe misses and the upload stores its own row
    // with (uploader, sha256, stripped 0): the hash the undo would put back.
    await setAnon(false);
    again = await call("POST", "/api/v1/media", { raw: photo, query });
    await setAnon(true);
    lost = lose(body.original.key);
  });
  assert.equal(again.status, 201, again.text);
  assert.notEqual(again.json.id, up.json.id, "dedupe missed: a new row");
  assert.equal(res.status, 409, res.text);
  assert.equal(res.json.error, "media.clean_conflict");
  assert.deepEqual(keysOf(up.json.id), old, "the row is back on its old keys");
  assert.equal(strippedOf(up.json.id), 0);
  assert.equal(row(up.json.id).sha256, null, "the hash stays with the newer row");
  assert.equal(row(again.json.id).sha256, hash, "the newer row is untouched");
  assert.deepEqual(trashKeys(), []);
  await everythingRenders([slug]);
  lost.back();
});

test("a batch over the file or item limit is 413 media.clean_too_many; duplicates are 400; nothing changes", async () => {
  who = "otto";
  const it = await oldItem();
  const body = await stageAll(it.id);
  const was = batchState([it]);
  // This item and 9 more of an original and one size each: 20 files, over 18.
  const many = [{ id: it.id, ...body }];
  for (let i = 0; i < 9; i++) many.push({ ...body, id: 900_000 + i, stem: `${i}`.repeat(16) });
  const r = await commitAll(many);
  assert.equal(r.status, 413, r.text);
  assert.equal(r.json.error, "media.clean_too_many");
  assert.equal(r.json.limit_objects, 18);
  assert.equal(r.json.objects, 20);
  assert.equal(r.json.limit_items, 6);
  assert.equal(r.json.items, 10);
  // 7 originals alone are only 7 files, under 18, but over 6 items: each item adds a text
  // search to every full scan, and 18 took 25 s of D1's 30 s at 15k posts.
  const originals = [{ id: it.id, ...body, variants: [] }];
  for (let i = 0; i < 6; i++) originals.push({ ...body, variants: [], id: 910_000 + i, stem: `${"abcdef"[i]}`.repeat(16) });
  const seven = await commitAll(originals);
  assert.equal(seven.status, 413, seven.text);
  assert.equal(seven.json.error, "media.clean_too_many");
  assert.equal(seven.json.items, 7);
  assert.equal(seven.json.objects, 7);
  const dup = await commitAll([{ id: it.id, ...body }, { id: it.id, ...body }]);
  assert.equal(dup.status, 400, dup.text);
  assert.equal(dup.json.media_id, it.id);
  assert.equal((await commitAll([])).status, 400);
  assert.equal(batchState([it]), was);
  assert.equal((await commit(it.id, body)).status, 200);
  await assertClean(it.id);
});

test("a batch sent again after a lost answer is 200 and lists nothing", async () => {
  who = "otto";
  reset();
  const items = [await oldItem(), await oldItem()];
  const old = items.map((it) => keysOf(it.id));
  const bodies = await stageItems(items);
  w.exec("INSERT INTO test_fail (point) VALUES ('clean:after_batch')");
  assert.equal((await commitAll(bodies)).status, 500);
  reset();
  const v = version();
  const again = await commitAll(bodies);
  assert.equal(again.status, 200, again.text);
  assert.deepEqual(again.json, { old_keys_left: [], d1_rows_read: 0, d1_rows_written: 0 });
  assert.equal(version(), v, "nothing written again");
  assert.deepEqual(trashKeys(), old.flat().sort(), "queued once, by the first send");
  for (const it of items) await assertClean(it.id);
  await everythingRenders(items.map((it) => it.slug));
});

/** Item `it` renamed to `1` (all hex, no extension: possible through the API), posts too. */
function nameItOne(it) {
  const [key] = keysOf(it.id);
  const to = key.split("/").slice(0, -1).concat("1").join("/");
  renameR2(w, key, to);
  const [from, one] = [`/media/${it.id}/${it.name}`, `/media/${it.id}/1`];
  w.exec(`UPDATE media SET r2_key = '${to}' WHERE id = ${it.id};
    UPDATE posts SET markdown = REPLACE(markdown, '${from}', '${one}'), html = REPLACE(html, '${from}', '${one}') WHERE id = ${it.post};
    UPDATE site SET content_version = content_version + 1 WHERE id = 1;`);
  assert.equal(keysOf(it.id)[0], to);
}
// Starts with the old name `1`: as the new original's name, `/media/<id>/1` would be cut out of
// every new path again by the commit's chained REPLACE.
const CLASH = "1f3a5c7e9b0d2f4a";

test("stage rolls a new stem when the old name `1` is the start of it, and the item cleans", async () => {
  reset();
  const it = await oldItem();
  nameItOne(it);
  await everythingRenders([it.slug]);
  w.exec(`INSERT INTO test_stem (stem, tries) VALUES ('${CLASH}', 1)`);
  const body = await stageAll(it.id);
  reset();
  assert.notEqual(body.stem, CLASH, "the clashing stem was rolled again");
  assert.ok(!body.stem.startsWith("1"), `a stem that starts with the old name: ${body.stem}`);
  const r = await commit(it.id, body);
  assert.equal(r.status, 200, r.text);
  await assertClean(it.id);
  await everythingRenders([it.slug]);
  const md = w.query(`SELECT markdown FROM posts WHERE id = ${it.post}`)[0].markdown;
  assert.equal(md, `![Trip](/media/${it.id}/${keysOf(it.id)[0].split("/").pop()})\n`);
});

test("stage gives up after 8 clashing stems and writes nothing", async () => {
  reset();
  const it = await oldItem();
  nameItOne(it);
  const before = r2Keys();
  w.exec(`INSERT INTO test_stem (stem, tries) VALUES ('${CLASH}', 8)`);
  const r = await call("POST", `/api/v1/media/${it.id}/clean/stage`, { body: { part: "original" } });
  reset();
  assert.equal(r.status, 500, r.text);
  assert.deepEqual(r2Keys(), before, "nothing written");
  await logged(`media ${it.id}: 8 random stems all clashed`, "the log says why");
  await everythingRenders([it.slug]);
});

test("commit refuses a body whose stem starts with the old name `1`; nothing changes", async () => {
  reset();
  const it = await oldItem();
  nameItOne(it);
  const body = await stageAll(it.id);
  // The same copies under a clashing stem, as a hand-made body would name them.
  const swap = (k) => k.replace(`/${body.stem}`, `/${CLASH}`);
  const bad = { ...body, stem: CLASH, original: { ...body.original, key: swap(body.original.key) }, variants: body.variants.map((v) => ({ ...v, key: swap(v.key) })) };
  // Real copies at those keys (same bytes, etag and hash), so only the stem check can refuse.
  for (const k of partsOf(body)) renameR2(w, k, swap(k));
  const snapshot = () => JSON.stringify([row(it.id), w.query(`SELECT markdown, html, version FROM posts WHERE id = ${it.post}`), trashKeys()]);
  const s0 = snapshot();
  const r = await commit(it.id, bad);
  for (const k of partsOf(body)) renameR2(w, swap(k), k);
  assert.equal(r.status, 400, r.text);
  assert.equal(r.json.error, "input.invalid");
  assert.equal(r.json.field, "stem");
  assert.equal(r.json.media_id, it.id);
  assert.equal(snapshot(), s0, "nothing changed");
  await everythingRenders([it.slug]);
  assert.equal((await commit(it.id, body)).status, 200, "the body as staged still commits");
  await assertClean(it.id);
});

test("trash keeps keys queued less than two minutes ago and lists them as young", async () => {
  reset();
  const it = await oldItem();
  const old = keysOf(it.id);
  const r = await commit(it.id, await stageAll(it.id));
  assert.equal(r.status, 200, r.text);
  const fresh = await trashNow();
  assert.equal(fresh.status, 200, fresh.text);
  assert.deepEqual(fresh.json, { deleted: [], failed: [], more: false, young: [...old].sort() });
  for (const k of old) assert.ok(r2Keys().includes(k), `${k} kept while young`);
  assert.deepEqual(trashKeys(), [...old].sort(), "the trash rows stay");
  // Just inside the window: still kept.
  w.exec(`UPDATE media_trash SET at = at - ${TRASH_AGE_MS - 5_000}`);
  assert.deepEqual((await trashNow()).json.young, [...old].sort());
  ageTrash();
  const aged = await trashNow();
  assert.deepEqual(aged.json, { deleted: [...old].sort(), failed: [], more: false, young: [] });
  for (const k of old) assert.ok(!r2Keys().includes(k), `${k} deleted once old enough`);
  await assertClean(it.id);
  await everythingRenders([it.slug]);
});

/** The status answer must be `expectedStatus()`, but its `rows_per_batch` adds a batch's own reads to the scans (the estimate test pins them against D1's count). */
function assertStatus(json) {
  const want = expectedStatus();
  const { rows_per_batch: got, ...rest } = json;
  const { rows_per_batch: scans, ...wantRest } = want;
  assert.deepEqual(rest, wantRest);
  // One batch: the item cap, or the file cap over the files an item has; no more than are left.
  const items = Math.min(json.left, Math.max(1, Math.min(6, Math.floor((18 * json.left) / Math.max(1, json.objects_left)))));
  const refs = w.query("SELECT COUNT(*) AS n FROM post_media p JOIN media m ON m.id = p.media_id WHERE m.stripped = 0")[0].n;
  const share = (n) => (json.left > 0 ? Math.ceil((n * items) / json.left) : 0);
  assert.equal(got, scans + ROWS_FIXED + ROWS_PER_ITEM * items + ROWS_PER_POST * share(refs) + ROWS_PER_FILE * share(json.objects_left), "the scans plus one batch");
}

/** What the status route should answer, counted here row by row. */
function expectedStatus(cost = true) {
  // Left means the server never marked the row stripped, whatever its key looks like.
  const left = w.query("SELECT variants_json FROM media WHERE stripped = 0 AND kind = 'picture'");
  const count = (t) => w.query(`SELECT COUNT(*) AS n FROM ${t}`)[0].n;
  // The tables every commit scans in full (decision 2026-12-06-clean-existing-media.md, Cost of the rewrite).
  const scanned = ["posts", "revisions", "posts_fts", "comments", "users", "series", "extension_options"];
  const pending = w.query("SELECT COUNT(*) AS n FROM webhook_deliveries WHERE next_at_ms IS NOT NULL")[0].n;
  return {
    left: left.length,
    objects_left: left.reduce((n, r) => n + 1 + JSON.parse(r.variants_json).length, 0),
    rows_per_batch: cost ? scanned.reduce((n, t) => n + count(t), pending) : null,
    trash_queued: count("media_trash"),
    files_kept: w.query("SELECT COUNT(*) AS n FROM media WHERE kind <> 'picture'")[0].n,
  };
}

test("status counts items left, their files, the rows a commit reads and the queued trash", async () => {
  reset();
  const it = await oldItem();
  const cheap = await call("GET", "/api/v1/media/clean/status");
  assert.equal(cheap.status, 200, cheap.text);
  assert.deepEqual(cheap.json, expectedStatus(false), "without cost=true the row counts are skipped");
  assert.equal(cheap.json.rows_per_batch, null);
  const s0 = await call("GET", "/api/v1/media/clean/status?cost=true");
  assert.equal(s0.status, 200, s0.text);
  assertStatus(s0.json);
  assert.ok(s0.json.left >= 1 && s0.json.rows_per_batch > 0, s0.text);
  const r = await commit(it.id, await stageAll(it.id));
  assert.equal(r.status, 200, r.text);
  const s1 = await call("GET", "/api/v1/media/clean/status?cost=true");
  assertStatus(s1.json);
  assert.equal(s1.json.left, s0.json.left - 1, "the cleaned item is no longer left");
  assert.equal(s1.json.objects_left, s0.json.objects_left - 2, "its original and its one size");
  assert.equal(s1.json.trash_queued, s0.json.trash_queued + 2, "its two old keys wait in the trash");
});

test("an upload made while the mode is on is already clean: not left, and stage writes nothing", async () => {
  reset();
  await setAnon(true);
  const before = await call("GET", "/api/v1/media/clean/status");
  assert.equal(before.status, 200, before.text);
  const up = await call("POST", "/api/v1/media", { raw: fixture("photo.jpg"), query: { name: "IMG_9 Olga.jpg", mime: "image/jpeg", width: 64, height: 48 } });
  assert.equal(up.status, 201, up.text);
  assert.match(row(up.json.id).r2_key, /^media\/[^/]+\/[0-9a-f]{16}\.jpg$/, "the upload got a random name");
  const keys = r2Keys();
  const after = await call("GET", "/api/v1/media/clean/status");
  assert.equal(after.json.left, before.json.left, "the new upload is not counted as left");
  assert.equal(after.json.objects_left, before.json.objects_left);
  const s = await call("POST", `/api/v1/media/${up.json.id}/clean/stage`, { body: { part: "original" } });
  assert.equal(s.status, 200, s.text);
  assert.equal(s.json.clean, true, s.text);
  assert.deepEqual(r2Keys(), keys, "stage wrote nothing");
});

test("an old image whose name is 16 hex characters is still left, and stage copies it", async () => {
  reset();
  await setAnon(false);
  const named = async (fixtureName, name, mime) => {
    const up = await call("POST", "/api/v1/media", { raw: fixture(fixtureName), query: { name, mime, width: 64, height: 48 } });
    assert.equal(up.status, 201, up.text);
    assert.match(row(up.json.id).r2_key, new RegExp(`^media/[^/]+/${name.replace(".", "\\.")}$`), "the name is kept while off");
    assert.equal(strippedOf(up.json.id), 0);
    return up.json.id;
  };
  // A photo with GPS, and one with nothing to strip: both look like uploads made under the mode.
  const gps = await named("photo.jpg", "0123456789abcdef.jpg", "image/jpeg");
  const plain = await named("plain.png", "fedcba9876543210.png", "image/png");
  await setAnon(true);
  const s = await call("GET", "/api/v1/media/clean/status");
  assert.equal(s.status, 200, s.text);
  assert.deepEqual(s.json, expectedStatus(false), "both count as left");
  for (const id of [gps, plain]) {
    const keys = r2Keys();
    const o = await call("POST", `/api/v1/media/${id}/clean/stage`, { body: { part: "original" } });
    assert.equal(o.status, 200, o.text);
    assert.equal(o.json.clean, false, o.text);
    assert.match(o.json.key, /^media-clean\//);
    assert.deepEqual(r2Keys(), [...keys, o.json.key].sort(), "stage wrote one copy");
  }
});

// Constants of the estimate (`ROWS_FIXED`, `ROWS_PER_ITEM` in crates/worker/src/d1/media_clean.rs).
const ROWS_FIXED = 25;
const ROWS_PER_ITEM = 3;
const ROWS_PER_POST = 22;
const ROWS_PER_FILE = 1;
/** Copies an R2 object under another key (same bytes), as a size the item "has". */
function copyR2(from, to) {
  r2(w, (db) => {
    const o = db.prepare("SELECT * FROM _mf_objects WHERE key = ?").get(from);
    const cols = Object.keys(o);
    db.prepare(`INSERT INTO _mf_objects (${cols.join(", ")}) VALUES (${cols.map(() => "?").join(", ")})`).run(...cols.map((c) => (c === "key" ? to : o[c])));
  });
}
/** Gives item `it` 8 sizes (9 files), copies of its one real size. */
function eightSizes(it) {
  const list = JSON.parse(row(it.id).variants_json);
  const first = list[0];
  for (let j = 1; j < 8; j++) {
    const key = first.key.replace(/-(\d+)-/, (_, wd) => `-${Number(wd) + j}-`);
    copyR2(first.key, key);
    list.push({ ...first, key, width: first.width + j });
  }
  w.exec(`UPDATE media SET variants_json = '${JSON.stringify(list)}' WHERE id = ${it.id}`);
}
/** Item `it` shown in `extra` more posts, each with an older revision naming it. */
async function morePosts(it, extra) {
  for (let j = 0; j < extra; j++) {
    const post = await call("POST", "/api/v1/posts", { body: { lang: "en", slug: `${it.slug}-more-${j}`, title: `More ${j}`, status: "published", markdown: `![x](/media/${it.id}/${it.name})\n` } });
    assert.equal(post.status, 201, post.text);
    w.exec(`INSERT INTO revisions (post_id, author_id, title, markdown, created_at) VALUES (${post.json.id}, 1, 'older', 'was ![x](/media/${it.id}/${it.name})', 1)`);
  }
  w.exec(`INSERT INTO revisions (post_id, author_id, title, markdown, created_at) VALUES (${it.post}, 1, 'older', 'was ![x](/media/${it.id}/${it.name})', 1)`);
}

test("the status estimate covers what a commit reads, and is not far above it", async () => {
  // The write limit counts per user (300 a minute) and each item takes about 10 writes: the
  // cases are shared between two owners.
  who = "otto";
  // `rows_per_batch` of a status taken with exactly `k` items left is one batch of the items
  // the client packs; D1's own count of that commit is the truth.
  const measure = async (k, { posts = 1, nine = false, hooks = false } = {}) => {
    w.exec("UPDATE media SET stripped = 1");
    const items = [];
    for (let i = 0; i < k; i++) {
      const it = await oldItem();
      if (posts > 1) await morePosts(it, posts - 1);
      if (nine) eightSizes(it);
      if (hooks) {
        w.exec(`INSERT INTO webhook_deliveries (webhook_id, msg_id, event, payload, next_at_ms, created_at_ms) VALUES (900, 'path_${it.id}', 'post.published', '{"markdown":"![x](/media/${it.id}/${it.name})"}', ${T + DAY}, ${T})`);
      }
      items.push(it);
    }
    const st = await call("GET", "/api/v1/media/clean/status?cost=true");
    assert.equal(st.json.left, k, st.text);
    const r = await commitAll(await stageItems(items));
    assert.equal(r.status, 200, r.text);
    return { estimate: st.json.rows_per_batch, real: r.json.d1_rows_read };
  };
  const table = [];
  const check = async (site, k, opts) => {
    const { estimate, real } = await measure(k, opts);
    table.push(`${site} ${k} item(s): estimate ${estimate}, real ${real}, ratio ${(estimate / real).toFixed(2)}`);
    assert.ok(estimate >= real, `estimate ${estimate} is below the real ${real} (${site}, ${k} items)`);
    assert.ok(estimate <= real * 1.5, `estimate ${estimate} is over 1.5x the real ${real} (${site}, ${k} items)`);
  };
  try {
    for (const k of [1, 2, 6]) await check("small", k);
    // One image in 3 posts, each post with a revision and a search row.
    await check("3 posts per image", 2, { posts: 3 });
    who = "pia";
    await check("3 posts per image", 6, { posts: 3 });
    // An item with an original and 8 sizes (9 files): two fill a batch.
    await check("9 files", 2, { nine: true });
    who = "session";
    // A bigger site: 50 posts with search rows, 3 revisions and 2 comments each, pending
    // webhook deliveries (some naming the items).
    for (let p = 0; p < 50; p++) {
      w.exec(`INSERT INTO posts (translation_group, kind, lang, slug, title, markdown, html, excerpt, status, author_id, created_at, updated_at, published_at, version) VALUES ('g-${p}', 'post', 'en', 'bulk-${p}', 'Bulk ${p}', 'text', '<p>t</p>', 'e', 'published', 1, ${T}, ${T}, ${T}, 1)`);
    }
    w.exec(`INSERT INTO posts_fts (rowid, title, body) SELECT id, title, markdown FROM posts WHERE slug LIKE 'bulk-%';
      INSERT INTO revisions (post_id, author_id, title, markdown, created_at) SELECT id, 1, 'r', 'rev', 1 FROM posts, (SELECT 1 UNION SELECT 2 UNION SELECT 3);
      INSERT INTO comments (post_id, author_name, body, status, created_at) SELECT id, 'c', 'hello', 'approved', ${T} FROM posts, (SELECT 1 UNION SELECT 2);
      INSERT OR IGNORE INTO webhooks (id, url, events, secret, enabled, created_at) VALUES (900, 'https://example.com/h', 'post.published', 'k', 1, ${T});
      INSERT INTO webhook_deliveries (webhook_id, msg_id, event, payload, next_at_ms, created_at_ms) SELECT 900, 'est_' || id, 'post.published', '{}', ${T + DAY}, ${T} FROM posts WHERE id % 2 = 0`);
    for (const k of [1, 2, 6]) await check("big", k, { hooks: true });
    who = "pia";
    await check("big, 3 posts per image", 6, { posts: 3, hooks: true });
  } finally {
    console.log(`status estimate vs D1 rows read\n${table.join("\n")}`);
  }
});
