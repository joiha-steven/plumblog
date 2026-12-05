// Cleaning existing media for anonymity mode (docs/ARCHITECTURE.md, Anonymity mode, "Cleaning
// existing media") through the real Worker, local D1 and R2: an item uploaded while the mode was
// off keeps its metadata and real name; stage + commit replaces it with stripped copies under
// media-clean/, rewrites every place its name is stored, and deletes the old objects. Refusals,
// a lost race, and a failure injected at each step (PLUMBLOG_TEST_PAUSES, tables test_pause and
// test_fail) must all leave every post showing its image, and finishing must reach the clean state.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { after, before, test } from "node:test";

import { r2File, startWorker } from "./harness.mjs";

const DAY = 86_400_000;
const T = Date.now();
const sha = (b) => createHash("sha256").update(b).digest("hex");
const SESSION = randomBytes(32).toString("base64url");
const WRITER = randomBytes(32).toString("base64url");
const fixture = (n) => readFileSync(new URL(`./fixtures/gps/${n}`, import.meta.url));
const TELLS = ["Fixture", "http://ns.adobe.com", "GPS"];

let w;
before(async () => {
  w = await startWorker({
    // Discard keeps copies younger than five minutes; here every copy is old enough (the guard has its own test).
    vars: { PLUMBLOG_TEST_PAUSES: "1", PLUMBLOG_TEST_DISCARD_AGE_MS: "0" },
    seedSql: `INSERT INTO users (id, login, slug, display_name, bio, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', '', 'owner', NULL, NULL, ${T}, ${T}),
        (2, 'wren', 'wren', 'Wren', '', 'writer', NULL, NULL, ${T}, ${T});
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(SESSION)}', 1, ${T}, ${T + DAY}), ('${sha(WRITER)}', 2, ${T}, ${T + DAY});`,
  });
  reset();
});
after(async () => {
  await w?.stop();
});

const call = async (method, path, { body, auth = "session", raw, query, on = w } = {}) => {
  const headers = { origin: on.url };
  if (auth === "session") headers.cookie = `__Host-plumblog_session=${SESSION}`;
  if (auth === "writer") headers.cookie = `__Host-plumblog_session=${WRITER}`;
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
  w.exec("CREATE TABLE IF NOT EXISTS test_pause (point TEXT PRIMARY KEY, holder TEXT, released INTEGER NOT NULL DEFAULT 0); DELETE FROM test_pause; CREATE TABLE IF NOT EXISTS test_fail (point TEXT PRIMARY KEY); DELETE FROM test_fail;");
const row = (id) => w.query(`SELECT r2_key, variants_json, sha256 FROM media WHERE id = ${id}`)[0];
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
  return { stem: o.json.stem, original: { key: o.json.key, bytes: o.json.bytes, sha256: o.json.sha256 }, variants };
}
/** A commit body naming the copies item `id` already uses (its stem, keys, sizes and hashes). */
function othersBody(id) {
  const r = w.query(`SELECT r2_key, bytes, sha256, variants_json FROM media WHERE id = ${id}`)[0];
  const sizes = JSON.parse(r.variants_json);
  const original = { key: r.r2_key, bytes: r.bytes, sha256: r.sha256 ?? sha(Buffer.alloc(0)) };
  return { stem: r.r2_key.split("/").pop().slice(0, 16), original, variants: sizes.map((v, index) => ({ index, key: v.key, bytes: v.bytes, sha256: v.sha256 })) };
}
const partsOf = (body) => [body.original.key, ...body.variants.map((v) => v.key)];
const commit = (id, body) => call("POST", `/api/v1/media/${id}/clean/commit`, { body });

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

/** Item `id` is clean: only media-clean/ objects of its own in R2, nothing in the trash, no metadata. */
async function assertClean(id) {
  const keys = keysOf(id);
  for (const k of keys) assert.match(k, /^media-clean\/[A-Za-z0-9_-]{22}\/[0-9a-f]{16}(-\d+-[0-9a-f]{64})?\.(jpg|webp)$/, k);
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
  ["POST", "/api/v1/media/1/clean/commit", { stem: "0123456789abcdef", original: {}, variants: [] }],
  ["POST", "/api/v1/media/clean/discard", { keys: [] }],
  ["POST", "/api/v1/media/clean/trash", undefined],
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
  const r = await commit(it.id, body);
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(r.json, { old_keys_left: [] });
  await assertClean(it.id);
  const mine = r2Keys().filter((k) => old.includes(k));
  assert.deepEqual(mine, [], "the old objects are deleted");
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
  assert.deepEqual(again.json, { clean: true, key: null, bytes: null, sha256: null, stem: null });
  assert.deepEqual(r2Keys(), before);
});

/** A published post that only links item `it` (a Markdown link and an absolute URL, no image). */
async function linkPost(it) {
  const slug = `links-${it.id}`;
  const markdown = `See [the original](/media/${it.id}/${it.name}) or ${w.url}/media/${it.id}/${it.name}\n`;
  const post = await call("POST", "/api/v1/posts", { body: { lang: "en", slug, title: `Links ${it.id}`, status: "published", markdown } });
  assert.equal(post.status, 201, post.text);
  assert.deepEqual(w.query(`SELECT media_id FROM post_media WHERE post_id = ${post.json.id}`), [], "a link alone lists no media");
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

test("a commit with a wrong hash, a wrong key or another item's key changes nothing", async () => {
  const done = await oldItem();
  assert.equal((await commit(done.id, await stageAll(done.id))).status, 200);
  const it = await oldItem();
  const body = await stageAll(it.id);
  const snapshot = () => JSON.stringify([row(it.id), w.query(`SELECT markdown, html, version FROM posts WHERE id = ${it.post}`), trashKeys()]);
  const was = snapshot();
  const cases = [
    ["wrong sha256", { ...body, original: { ...body.original, sha256: "0".repeat(64) } }, 400],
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

for (const point of ["clean:after_batch", "clean:mid_delete"]) {
  test(`a failure at ${point}: posts show the new copies; the trash route finishes`, async () => {
    reset();
    const it = await oldItem();
    const old = keysOf(it.id);
    const body = await stageAll(it.id);
    w.exec(`INSERT INTO test_fail (point) VALUES ('${point}')`);
    const r = await commit(it.id, body);
    reset();
    assert.equal(r.status, 500, r.text);
    assert.deepEqual(keysOf(it.id), partsOf(body), "the batch landed");
    assert.deepEqual(trashKeys(), [...old].sort(), "the old keys wait in media_trash");
    const left = old.filter((k) => r2Keys().includes(k));
    assert.equal(left.length, point === "clean:after_batch" ? 2 : 1, "old objects left");
    await everythingRenders([it.slug]);
    const t = await call("POST", "/api/v1/media/clean/trash");
    assert.equal(t.status, 200, t.text);
    assert.deepEqual(t.json, { deleted: [...old].sort(), failed: [], more: false });
    for (const k of old) assert.ok(!r2Keys().includes(k), `${k} deleted`);
    await assertClean(it.id);
    await everythingRenders([it.slug]);
    // Nothing is deleted twice: the table is empty, a second call does nothing.
    assert.deepEqual((await call("POST", "/api/v1/media/clean/trash")).json, { deleted: [], failed: [], more: false });
  });
}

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
    assert.equal((await call("PUT", "/api/v1/settings/anonymity", { body: { value: true }, on: w2 })).status, 204);
    const up = await call("POST", "/api/v1/media", { raw: fixture("photo.jpg"), query: { name: "x.jpg", mime: "image/jpeg", width: 64, height: 48 }, on: w2 });
    assert.equal(up.status, 201, up.text);
    const s = await call("POST", `/api/v1/media/${up.json.id}/clean/stage`, { body: { part: "original" }, on: w2 });
    assert.equal(s.status, 200, s.text);
    const d = await call("POST", "/api/v1/media/clean/discard", { body: { keys: [s.json.key] }, on: w2 });
    assert.equal(d.status, 200, d.text);
    assert.deepEqual(d.json, { deleted: [], in_use: [], young: [s.json.key], failed: [] });
  } finally {
    await w2.stop();
  }
});

test("two commits with the same body: one 200, one 409; one bump, the trash written once", async () => {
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
  assert.equal(version(), v0 + 1, "content_version bumped once");
  assert.deepEqual(trashKeys(), [], "the loser wrote no trash rows back");
  for (const k of old) assert.ok(!r2Keys().includes(k), `${k} deleted`);
  await assertClean(it.id);
  await everythingRenders([it.slug]);
});

test("the same commit sent again after a lost answer is 200 and finishes the deletes", async () => {
  reset();
  const it = await oldItem();
  const old = keysOf(it.id);
  const body = await stageAll(it.id);
  w.exec("INSERT INTO test_fail (point) VALUES ('clean:after_batch')");
  assert.equal((await commit(it.id, body)).status, 500);
  reset();
  const again = await commit(it.id, body);
  assert.equal(again.status, 200, again.text);
  assert.deepEqual(again.json, { old_keys_left: [] });
  for (const k of old) assert.ok(!r2Keys().includes(k), `${k} deleted`);
  await assertClean(it.id);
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
  assert.deepEqual(r2Keys().filter((k) => k.startsWith(oldDir)), [], "the refused size's object is deleted too");
  await assertClean(it.id);
  // Added again, it is named after the cleaned original.
  const again = await add();
  assert.equal(again.status, 201, again.text);
  for (const k of keysOf(it.id)) assert.match(k, /^media-clean\//);
  await everythingRenders([it.slug]);
});
