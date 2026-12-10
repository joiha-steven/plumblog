// guides/export.md end to end (issue #657): a site with posts in every status, tags, a series, redirects
// with a folder rule, comments, users and media (one whose stored file is gone) is exported by walking
// the guide's steps (tools/worker-test/export-walk.mjs); the files that come out are checked against
// what the site holds. A small page size forces the cursors the guide says to follow.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { deflateSync } from "node:zlib";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";
import { exportSite } from "./export-walk.mjs";
import { importSite, parsePost } from "./export-import.mjs";
import { r2 } from "./r2.mjs";

const sha = (s) => createHash("sha256").update(s).digest("hex");
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const READ = `plb_${randomBytes(32).toString("base64url")}`;

// A decodable RGBA PNG of random pixels, so a changed byte shows.
const crc = (buf) => {
  let c = 0xffffffff;
  for (const b of buf) {
    c ^= b;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  }
  return (c ^ 0xffffffff) >>> 0;
};
const u32 = (n) => Buffer.from([n >>> 24, (n >>> 16) & 255, (n >>> 8) & 255, n & 255]);
const chunk = (type, data) => {
  const td = Buffer.concat([Buffer.from(type), data]);
  return Buffer.concat([u32(data.length), td, u32(crc(td))]);
};
const png = (w, h) =>
  Buffer.concat([
    Buffer.from("\x89PNG\r\n\x1a\n", "latin1"),
    chunk("IHDR", Buffer.concat([u32(w), u32(h), Buffer.from([8, 6, 0, 0, 0])])),
    chunk("IDAT", deflateSync(Buffer.concat(Array.from({ length: h }, () => Buffer.concat([Buffer.from([0]), randomBytes(w * 4)]))))),
    chunk("IEND", Buffer.alloc(0)),
  ]);

const seed = `INSERT INTO users (id, login, slug, display_name, bio, role, password_hash, disabled_at, created_at, updated_at) VALUES
      (1, 'olga', 'olga', 'Olga', 'Owner bio', 'owner', 'pbkdf2$1000$aa$bb', NULL, 1, 1),
      (2, 'will', 'will', 'Will', '', 'writer', NULL, NULL, 2, 2);
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
      (1, 1, 'owner', '${sha(TOKEN)}', 'owner', 1, NULL, NULL), (2, 1, 'reader', '${sha(READ)}', 'read', 1, NULL, NULL);`;

let w;
let fresh; // an empty site the export is brought back into
let dir;
before(async () => {
  dir = mkdtempSync(join(tmpdir(), "plumblog-export-"));
  w = await startWorker({ seedSql: seed });
  fresh = await startWorker({ seedSql: seed });
});
after(async () => {
  await w?.stop();
  await fresh?.stop();
  if (dir) rmSync(dir, { recursive: true, force: true });
});

const as = (token, site = () => w) => async (path, { method = "GET", body, raw, query = "" } = {}) => {
  const { url } = site();
  const headers = { authorization: `Bearer ${token}`, origin: url };
  if (body !== undefined) headers["content-type"] = "application/json";
  if (raw !== undefined) headers["content-type"] = "application/octet-stream";
  const res = await fetch(`${url}/api/v1${path}${query}`, { method, headers, body: body === undefined ? raw : JSON.stringify(body) });
  const bytes = Buffer.from(await res.arrayBuffer());
  const text = bytes.toString("utf8");
  return { status: res.status, bytes, text, json: (res.headers.get("content-type") ?? "").startsWith("application/json") && text ? JSON.parse(text) : null };
};
const owner = as(TOKEN);
const ok = async (p, o) => {
  const r = await owner(p, o);
  assert.ok(r.status < 300, `${o?.method ?? "GET"} ${p}: ${r.status} ${r.text}`);
  return r.json;
};

const BODIES = {
  hello: "# Hello\n\nA **bold** line with \"quotes\", a colon: and a --- rule below.\n\n---\n\nUnicode: caf\u00e9, \u65e5\u672c\u8a9e.\n",
  second: "Second post.\n",
  notes: "A draft.\n",
  gone: "In the trash.\n",
};
const media = []; // {id, bytes, missing}

test("seed: posts in every status, tags, a series, redirects and a folder rule, comments, media", async () => {
  const SETTINGS = { site_title: "Olga's notes", site_description: "Things I made", site_footer: "(c) Olga", site_per_page: 7, site_comments: false };
  for (const [k, value] of Object.entries(SETTINGS)) await ok(`/settings/${k}`, { method: "PUT", body: { value } });
  const rust = await ok("/tags", { method: "POST", body: { slug: "rust", name: "Rust" } });
  const notes = await ok("/tags", { method: "POST", body: { slug: "notes", name: "Notes" } });
  const series = await ok("/series", { method: "POST", body: { slug: "journey", title: "Journey" } });
  const mk = (slug, extra) => ok("/posts", { method: "POST", body: { slug, title: slug === "hello" ? 'Hello: "world"' : slug, markdown: BODIES[slug], ...extra } });
  const hello = await mk("hello", { status: "published", tags: [rust.id, notes.id], series_id: series.id, excerpt: "The first one" });
  await mk("second", { status: "published", published_at: Date.now() - 86_400_000 });
  await mk("notes", {});
  const gone = await mk("gone", { status: "published" });
  await ok(`/posts/${gone.id}/trash`, { method: "POST" });
  await ok("/redirects", { method: "PUT", body: { from: "/2019/05/hello/", to: "/hello" } });
  await ok("/redirects", { method: "PUT", body: { from: "/category/*", to: "/tag/*" } });
  w.exec(`INSERT INTO comments (id, post_id, parent_id, author_name, body, body_html, status, created_at) VALUES
    (1, ${hello.id}, NULL, 'Ann', 'First', '<p>First</p>', 'approved', 10),
    (2, ${hello.id}, 1, 'Bo', 'Reply', '<p>Reply</p>', 'spam', 20);`);
  for (const [name, px, py] of [["a.png", 24, 16], ["b.png", 30, 20]]) {
    const bytes = png(px, py);
    const up = await ok("/media", { method: "POST", query: `?name=${name}&mime=image/png&width=${px}&height=${py}`, raw: bytes });
    media.push({ id: up.id, bytes, missing: false });
  }
  // The second one's stored file is gone: a 404 on its original, which the guide says to list, not stop on.
  const [{ r2_key: key }] = w.query(`SELECT r2_key FROM media WHERE id = ${media[1].id}`);
  assert.equal(r2(w, (db) => db.prepare("DELETE FROM _mf_objects WHERE key = ?").run(key).changes, 0), 1);
  media[1].missing = true;
});

const files = (sub) => readdirSync(join(dir, sub), { recursive: true }).map(String).sort();
const read = (rel) => readFileSync(join(dir, rel));

test("the export, two rows to a page: one Markdown file per post, the body unchanged, the trash left out and said so", async () => {
  const report = await exportSite({ get: as(TOKEN), dir, limit: 2 });
  assert.deepEqual(files("posts"), ["en", "en/gone.md".replace("gone", "hello"), "en/notes.md", "en/second.md"].sort());
  assert.equal(report.posts_seen, 4);
  assert.equal(report.posts_written, 3);
  assert.deepEqual(report.skipped.map((s) => s.why), ["trashed"]);
  for (const slug of ["hello", "second", "notes"]) {
    const text = read(`posts/en/${slug}.md`).toString("utf8");
    assert.ok(text.endsWith(`\n---\n\n${BODIES[slug]}`), `${slug}: the body follows the front matter unchanged: ${JSON.stringify(text.slice(-60))}`);
  }
  // The front matter says what the site holds for each post, read back through the API.
  for (const slug of ["hello", "second", "notes"]) {
    const { meta } = parsePost(read(`posts/en/${slug}.md`).toString("utf8"));
    const post = (await owner(`/posts/${meta.id}`)).json;
    assert.equal(meta.title, post.title);
    assert.deepEqual([meta.lang, meta.slug, meta.status], [post.lang, post.slug, post.status]);
    assert.equal(meta.published_at ? Date.parse(meta.published_at) : null, post.published_at);
    assert.deepEqual(meta.tags, post.tag_names.map((n) => n.toLowerCase()));
    assert.equal(String(meta.translation_group), String(post.translation_group));
  }
  // The format an importer or a person reads, on the real file: key order, quoting, the tag list.
  assert.match(read("posts/en/hello.md").toString("utf8"), /^---\nid: \d+\ntitle: "Hello: \\"world\\""\nlang: en\nslug: hello\nstatus: published\npublished_at: \d{4}-\d\d-\d\dT[\d:.]+Z\ntags: \[rust, notes\]\nseries: journey\ntranslation_group: \d+\nexcerpt: "The first one"\n---\n\n# Hello/);
  assert.equal(parsePost(read("posts/en/hello.md").toString("utf8")).meta.series, "journey");
  assert.equal(parsePost(read("posts/en/hello.md").toString("utf8")).meta.excerpt, "The first one");
});

test("media: each original is the bytes uploaded; the one whose file is gone is listed as missing", async () => {
  const [a, b] = media;
  assert.deepEqual(files("media"), [String(a.id), `${a.id}/a.png`].sort());
  assert.ok(read(`media/${a.id}/a.png`).equals(a.bytes), "the bytes as uploaded");
  const out = JSON.parse(read("export.json"));
  assert.deepEqual(out.report.media_missing, [b.id]);
  assert.equal(out.report.media_written, 1);
});

test("export.json: tags, series, redirects with the folder rule, media metadata, comments of every status, users, log, settings; no secret", async () => {
  const out = JSON.parse(read("export.json"));
  assert.match(out.exported_at, /^\d{4}-\d\d-\d\dT/);
  assert.deepEqual(out.tags.map((t) => t.slug).sort(), ["notes", "rust"]);
  assert.deepEqual(out.series.map((s) => s.slug), ["journey"]);
  assert.deepEqual(out.redirects.map((r) => [r.from, r.to]), [["/2019/05/hello", "/hello"]]); // the trailing slash is not kept: a row needs none
  assert.deepEqual(out.folders.map((r) => [r.from, r.to]), [["/category/*", "/tag/*"]]);
  assert.equal(out.media.length, 2);
  assert.deepEqual(out.comments.map((c) => [c.id, c.status, c.parent_id]).sort(), [[1, "approved", null], [2, "spam", 1]]);
  assert.deepEqual(out.users.map((u) => u.login).sort(), ["olga", "will"]);
  assert.ok(out.log.length > 0, "the log is there");
  assert.deepEqual(out.settings.settings, { site_title: "Olga's notes", site_description: "Things I made", site_footer: "(c) Olga", site_per_page: 7, site_comments: false });
  assert.ok(out.plugins.plugins.some((p) => p.name === "custom-css"), "the plugin list is there");
  const raw = readFileSync(join(dir, "export.json"), "utf8");
  for (const secret of ["pbkdf2", "password_hash", TOKEN, READ, "token_hash"]) assert.ok(!raw.includes(secret), `no ${secret} in the export`);
});

test("a page size of 100, as the guide says, gives the same files; the trash comes along when asked", async () => {
  const again = mkdtempSync(join(tmpdir(), "plumblog-export-"));
  try {
    const report = await exportSite({ get: as(TOKEN), dir: again, limit: 100, withTrash: true });
    assert.equal(report.posts_written, 4);
    assert.deepEqual(readdirSync(join(again, "posts/en")).sort(), ["gone.md", "hello.md", "notes.md", "second.md"]);
    assert.ok(readFileSync(join(again, "posts/en/hello.md")).equals(read("posts/en/hello.md")), "same file at either page size");
  } finally {
    rmSync(again, { recursive: true, force: true });
  }
});

test("the way back: the export imported into an empty site brings posts, tags, series, media bytes, redirects and settings back", async () => {
  const there = as(TOKEN, () => fresh);
  const call = (method, path, o) => there(path, { method, ...o });
  const left = await importSite({ call, dir });
  // Only the media whose stored file was gone is missing; comments, users and the log have no write route.
  assert.deepEqual(left, [`media ${media[1].id}: no file in the export`]);
  const list = async (get, path, key) => (await get(`${path}?limit=100`)).json[key];
  const here = as(TOKEN);
  const slugs = async (get) => (await list(get, "/posts", "posts")).map((p) => `${p.lang}/${p.slug}`).sort();
  assert.deepEqual(await slugs(there), ["en/hello", "en/notes", "en/second"]); // the trash stayed behind
  for (const slug of ["hello", "second", "notes"]) {
    const [was, now] = await Promise.all([here, there].map(async (get) => {
      const row = (await list(get, "/posts", "posts")).find((p) => p.slug === slug);
      return (await get(`/posts/${row.id}`)).json;
    }));
    const pick = ({ title, lang, slug: sl, status, published_at, markdown, tag_names, excerpt, series_id }) => ({ title, lang, sl, status, published_at, markdown, tag_names, excerpt, has_series: series_id !== null });
    assert.deepEqual(pick(now), pick(was), slug);
  }
  const helloNow = (await there("/posts", { query: "?limit=100" })).json.posts.find((p) => p.slug === "hello");
  assert.equal((await list(there, "/series", "series")).find((s) => s.id === helloNow.series_id).slug, "journey");
  assert.deepEqual((await list(there, "/tags", "tags")).map((t) => t.slug).sort(), ["notes", "rust"]);
  assert.deepEqual(helloNow.tags.length, 2);
  const [first] = await list(there, "/media", "media");
  assert.ok((await there(`/media/${first.id}/original`)).bytes.equals(media[0].bytes), "the media original is the same bytes");
  assert.deepEqual((await there("/settings")).json.settings, (await here("/settings")).json.settings);
  const rd = (await there("/redirects", { query: "?limit=100" })).json;
  assert.deepEqual([rd.redirects.map((r) => r.from), rd.folders.map((r) => r.from)], [["/2019/05/hello"], ["/category/*"]]);
});

test("a read token gets the posts, taxonomy and media but is refused the comments, users and log (the guide's token notes)", async () => {
  const get = as(READ);
  for (const p of ["/posts", "/tags", "/series", "/redirects", "/media"]) assert.equal((await get(p, { query: "?limit=100" })).status, 200, p);
  for (const p of ["/settings", "/themes/spring/options", "/plugins"]) assert.equal((await get(p)).status, 200, p);
  for (const p of ["/comments", "/users", "/log"]) assert.equal((await get(p, { query: "?limit=100" })).status, 403, p);
});
