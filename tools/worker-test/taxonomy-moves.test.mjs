// Tag and series usage, merges and slug changes through the real Worker and local D1, the redirect
// list's pages, and the owner's redirect writes refusing loops. Each refusal is checked by status,
// code and field, and every write by who may make it.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { d1Query, startWorker } from "./harness.mjs";

const T = Date.now();
const DAY = 86_400_000;
const sha = (s) => createHash("sha256").update(s).digest("hex");
const mint = () => `plb_${randomBytes(32).toString("base64url")}`;
const OWNER = mint();
const WRITER = mint();
const READ = mint();

let w;
before(async () => {
  w = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}),
        (2, 'will', 'will', 'Will', 'writer', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (1, 1, 'boss', '${sha(OWNER)}', 'owner', ${T}, NULL, NULL),
        (2, 2, 'pen', '${sha(WRITER)}', 'writer', ${T}, NULL, NULL),
        (3, 1, 'eyes', '${sha(READ)}', 'read', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T}), ('site_languages', '["en","vi"]', ${T});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '"by_lang"', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`,
  });
});
after(async () => {
  await w?.stop();
});

async function api(method, path, body, token = OWNER) {
  const res = await fetch(`${w.url}/api/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${token}`, origin: w.url, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const raw = await res.text();
  return { status: res.status, raw, json: raw ? JSON.parse(raw) : null };
}
const ok = async (method, path, body, status = 200, token = OWNER) => {
  const r = await api(method, path, body, token);
  assert.equal(r.status, status, `${method} ${path}: ${r.raw}`);
  return r.json;
};
/** A refusal: status, error code and the field it names. */
const refused = (r, status, code, field) => {
  assert.equal(r.status, status, r.raw);
  assert.deepEqual(r.json, field === undefined ? { error: code } : { error: code, field }, r.raw);
};
const get = (path) => fetch(`${w.url}${path}`, { redirect: "manual" });
/** The reader's answer: status and the path it points at. */
const answer = async (path) => {
  const r = await get(path);
  const loc = r.headers.get("location");
  return [r.status, loc && new URL(loc, w.url).pathname];
};
let n = 0;
const post = (extra = {}) => {
  const body = {
    lang: "en",
    slug: `p-${++n}`,
    title: `Post ${n}`,
    markdown: "Some words here.",
    status: "published",
    published_at: T - DAY,
    ...extra,
  };
  // A draft has no publication time.
  if (body.status === "draft") delete body.published_at;
  return ok("POST", "/posts", body, 201);
};
const tag = (slug) => ok("POST", "/tags", { slug, name: slug }, 201);
/** Migration 0016's counter tables equal a recount of the listed posts (published, kind `post`),
 * so a write path the triggers miss (an `INSERT OR REPLACE`, whose implicit delete fires no
 * trigger) fails here instead of drifting until the next deploy's heal. */
const LISTED = "p.status = 'published' AND p.kind = 'post'";
const countsAgree = (step) => {
  const rows = (sql) => d1Query(w.state, `SELECT group_concat(r, ', ') AS v FROM (SELECT k || ' ' || id || ' ' || lang || ' ' || n AS r FROM (${sql}) ORDER BY 1)`)[0].v;
  const stored = rows("SELECT 't' AS k, tag_id AS id, lang, posts AS n FROM tag_counts WHERE posts <> 0 UNION ALL SELECT 's', series_id, lang, posts FROM series_counts WHERE posts <> 0");
  const recount = rows(`SELECT 't' AS k, pt.tag_id AS id, p.lang, COUNT(*) AS n FROM post_tags pt JOIN posts p ON p.id = pt.post_id WHERE ${LISTED} GROUP BY pt.tag_id, p.lang
    UNION ALL SELECT 's', p.series_id, p.lang, COUNT(*) FROM posts p WHERE p.series_id IS NOT NULL AND ${LISTED} GROUP BY p.series_id, p.lang`);
  assert.equal(stored, recount, `${step}: tag_counts and series_counts equal a recount`);
};
const series = (slug) => ok("POST", "/series", { slug, title: slug }, 201);

test("usage counts the tag's posts that are not trashed, pages left out, exactly", async () => {
  const t = await tag("count-me");
  const s = await series("count-series");
  const made = [];
  for (const status of ["published", "draft", "published", "published"]) {
    made.push(await post({ status, tags: [t.id], series_id: s.id }));
  }
  await post({ kind: "page", tags: [t.id], series_id: s.id });
  await ok("POST", `/posts/${made[3].id}/trash`, {});
  // The truth, read from the database the Worker writes.
  const [{ c }] = d1Query(
    w.state,
    `SELECT COUNT(*) AS c FROM post_tags pt JOIN posts p ON p.id = pt.post_id WHERE pt.tag_id = ${t.id} AND p.kind = 'post' AND p.status <> 'trashed'`,
  );
  assert.equal(c, 3);
  assert.deepEqual(await ok("GET", `/tags/${t.id}/usage`), { posts: c });
  assert.deepEqual(await ok("GET", `/series/${s.id}/usage`), { posts: 3 });
  // A read-only token may read it.
  assert.deepEqual(await ok("GET", `/tags/${t.id}/usage`, undefined, 200, READ), { posts: 3 });
  await refused(await api("GET", "/tags/999999/usage"), 404, "store.not_found");
  await refused(await api("GET", "/series/999999/usage"), 404, "store.not_found");
});

test("a tag merge moves every post once, deletes the source and redirects its pages", async () => {
  const [src, into, other] = [await tag("js"), await tag("javascript"), await tag("web")];
  const a = await post({ tags: [src.id, other.id] });
  const b = await post({ tags: [src.id, into.id], status: "draft" });
  const vi = await post({ lang: "vi", tags: [src.id] });
  // Listed and already on the target: the case a REPLACE would count twice.
  const both = await post({ tags: [src.id, into.id] });

  await refused(await api("POST", `/tags/${src.id}/merge`, { into: src.id }), 400, "input.invalid", "into");
  await refused(await api("POST", `/tags/${src.id}/merge`, { into: 999999 }), 400, "input.invalid", "into");
  await refused(await api("POST", "/tags/999999/merge", { into: into.id }), 404, "store.not_found");
  await refused(await api("POST", `/tags/${src.id}/merge`, { into: into.id }, READ), 403, "auth.forbidden");
  assert.deepEqual(await ok("GET", `/tags/${src.id}`), src, "refusals changed nothing");

  assert.equal((await answer("/tag/js"))[0], 200);
  const merged = await ok("POST", `/tags/${src.id}/merge`, { into: into.id });
  assert.deepEqual(merged, into);
  await refused(await api("GET", `/tags/${src.id}`), 404, "store.not_found");
  for (const [p, tags] of [
    [a, [into.id, other.id].sort((x, y) => x - y)],
    [b, [into.id]],
    [vi, [into.id]],
    [both, [into.id]],
  ]) {
    const got = await ok("GET", `/posts/${p.id}`);
    assert.deepEqual(got.tags, tags, `post ${p.slug}`);
    assert.equal(got.version, p.version + 1, `post ${p.slug} version`);
  }
  assert.deepEqual(await ok("GET", `/tags/${into.id}/usage`), { posts: 4 });
  countsAgree("tag merge");
  assert.deepEqual(await answer("/tag/js"), [301, "/tag/javascript"]);
  assert.deepEqual(await answer("/vi/tag/js"), [301, "/vi/tag/javascript"]);
  assert.equal((await answer("/tag/javascript"))[0], 200);

  const log = await ok("GET", "/log?q=tag.merge");
  assert.ok(
    log.entries.some((e) => e.fields.some((f) => f.key === "action" && f.value === "tag.merge")),
    JSON.stringify(log),
  );
});

test("a writer may merge series; posts join the end of the target in reading order", async () => {
  const [src, into] = [await series("basics"), await series("guide")];
  const g1 = await post({ series_id: into.id, series_position: 1 });
  const late = await post({ series_id: src.id, series_position: 2 });
  const early = await post({ series_id: src.id, series_position: 1 });
  await refused(await api("POST", `/series/${src.id}/merge`, { into: src.id }, WRITER), 400, "input.invalid", "into");
  const merged = await ok("POST", `/series/${src.id}/merge`, { into: into.id }, 200, WRITER);
  assert.deepEqual(merged, into);
  const pos = async (p) => {
    const got = await ok("GET", `/posts/${p.id}`);
    return [got.series_id, got.series_position, got.version - p.version];
  };
  assert.deepEqual(
    [await pos(g1), await pos(early), await pos(late)],
    [
      [into.id, 1, 0],
      [into.id, 2, 1],
      [into.id, 3, 1],
    ],
  );
  await refused(await api("GET", `/series/${src.id}`), 404, "store.not_found");
  assert.deepEqual(await answer("/series/basics"), [301, "/series/guide"]);
  countsAgree("series merge");
});

test("deleting a tag or a series keeps the counters equal to a recount, in both languages", async () => {
  const [t, keep] = [await tag("gone-tag"), await tag("kept-tag")];
  const s = await series("gone-series");
  await post({ tags: [t.id, keep.id], series_id: s.id });
  await post({ lang: "vi", tags: [t.id], series_id: s.id });
  await post({ tags: [t.id], series_id: s.id, status: "draft" });
  countsAgree("before the deletes");
  await ok("DELETE", `/tags/${t.id}`, undefined, 204);
  countsAgree("tag delete");
  await ok("DELETE", `/series/${s.id}`, undefined, 204);
  countsAgree("series delete");
});

test("a tag or series slug change keeps the old reader URLs working", async () => {
  const t = await tag("old-tag");
  const s = await series("old-series");
  await post({ tags: [t.id], series_id: s.id });
  await post({ lang: "vi", tags: [t.id], series_id: s.id });
  await tag("taken");
  await refused(await api("PATCH", `/tags/${t.id}`, { slug: "taken" }), 409, "store.conflict", "slug");
  assert.equal((await answer("/tag/old-tag"))[0], 200, "a refused rename moved nothing");

  await ok("PATCH", `/tags/${t.id}`, { slug: "new-tag" });
  await ok("PATCH", `/series/${s.id}`, { slug: "new-series" });
  assert.deepEqual(await answer("/tag/old-tag"), [301, "/tag/new-tag"]);
  assert.deepEqual(await answer("/en/tag/old-tag"), [301, "/tag/new-tag"]);
  assert.deepEqual(await answer("/vi/tag/old-tag"), [301, "/vi/tag/new-tag"]);
  assert.deepEqual(await answer("/series/old-series"), [301, "/series/new-series"]);
  assert.equal((await answer("/tag/new-tag"))[0], 200);
  const rows = (await ok("GET", "/redirects?limit=100")).redirects.map((r) => `${r.from} -> ${r.to}`);
  for (const want of ["/en/tag/old-tag -> /en/tag/new-tag", "/vi/series/old-series -> /vi/series/new-series"]) {
    assert.ok(rows.includes(want), `${want} in ${JSON.stringify(rows)}`);
  }
});

test("redirects page by from path; without limit the first page is the default 20, never every row", async () => {
  for (let i = 0; i < 25; i++) await ok("PUT", "/redirects", { from: `/zz/p${String(i).padStart(2, "0")}`, to: "/" }, 204);
  const first = await ok("GET", "/redirects");
  assert.equal(first.redirects.length, 20, "the default page, not the whole table");
  assert.ok(first.next_cursor, "a cursor to the rest");
  const all = await ok("GET", "/redirects?limit=100");
  assert.equal(all.next_cursor, null);
  const want = all.redirects.map((r) => r.from);
  assert.ok(want.length >= 25);
  assert.deepEqual(first.redirects.map((r) => r.from), want.slice(0, 20));
  const seen = [];
  let cursor = null;
  let pages = 0;
  do {
    const r = await ok("GET", `/redirects?limit=2${cursor ? `&cursor=${cursor}` : ""}`);
    assert.ok(r.redirects.length <= 2);
    seen.push(...r.redirects.map((x) => x.from));
    cursor = r.next_cursor;
    pages++;
  } while (cursor);
  assert.deepEqual(seen, want);
  assert.equal(pages, Math.ceil(want.length / 2));
  await refused(await api("GET", "/redirects?limit=0"), 400, "input.invalid", "limit");
  await refused(await api("GET", "/redirects?limit=101"), 400, "input.invalid", "limit");
  await refused(await api("GET", `/redirects?cursor=${Buffer.from("nope").toString("base64url")}`), 400, "input.invalid", "cursor");
});

test("the owner's redirect writes refuse loops, live pages and other roles", async () => {
  await ok("PUT", "/redirects", { from: "/loop-a", to: "/loop-b" }, 204);
  const before = (await ok("GET", "/redirects?limit=100")).redirects;
  await refused(await api("PUT", "/redirects", { from: "/loop-b", to: "/loop-a" }), 400, "redirect.loop", "to");
  // The other spelling of the same URLs, and a trailing slash, are the same loop.
  await refused(await api("PUT", "/redirects", { from: "/en/loop-b", to: "/loop-a/" }), 400, "redirect.loop", "to");
  await refused(await api("PUT", "/redirects", { from: "/loop-b", to: "/en/loop-a" }), 400, "redirect.loop", "to");
  assert.deepEqual((await ok("GET", "/redirects?limit=100")).redirects, before, "a refused write changes nothing");
  // Rows an older build left in a cycle: a walk the reader refuses is refused here too.
  w.exec(`INSERT INTO redirects (from_path, to_path, created_at) VALUES ('/cy1', '/cy2', ${T}), ('/cy2', '/cy1', ${T})`);
  await refused(await api("PUT", "/redirects", { from: "/cy0", to: "/cy1" }), 400, "redirect.loop", "to");
  // A target that leads elsewhere is fine.
  await ok("PUT", "/redirects", { from: "/loop-c", to: "/loop-d" }, 204);

  const live = await post({ slug: "live-page" });
  await refused(await api("PUT", "/redirects", { from: `/${live.slug}`, to: "/elsewhere" }), 400, "redirect.from_live", "from");
  await refused(await api("PUT", "/redirects", { from: "/w", to: "/x" }, WRITER), 403, "auth.forbidden");
  await refused(await api("PUT", "/redirects", { from: "/w", to: "/x" }, READ), 403, "auth.forbidden");
});

test("an edit replaces its row in one write: same row in another spelling, reversal, stale", async () => {
  const rows = async (prefix) => (await ok("GET", "/redirects?limit=100")).redirects.map((r) => `${r.from} -> ${r.to}`).filter((l) => l.startsWith(prefix));
  // The same row under a trailing slash: still one row, and the reader still answers.
  await ok("PUT", "/redirects", { from: "/ed-old", to: "/ed-new" }, 204);
  await ok("PUT", "/redirects", { from: "/ed-old/", to: "/ed-newer", replaces: "/ed-old" }, 204);
  assert.deepEqual(await rows("/ed-old"), ["/ed-old -> /ed-newer"]);
  assert.deepEqual(await answer("/ed-old"), [301, "/ed-newer"]);
  // The same row under the other encoding, both ways round.
  await ok("PUT", "/redirects", { from: "/ed-caf\u00e9", to: "/ed-x" }, 204);
  await ok("PUT", "/redirects", { from: "/ed-caf%C3%A9", to: "/ed-y", replaces: "/ed-caf%C3%A9" }, 204);
  await ok("PUT", "/redirects", { from: "/ed-caf\u00e9", to: "/ed-z", replaces: "/ed-caf%C3%A9" }, 204);
  assert.deepEqual(await rows("/ed-caf"), ["/ed-caf%C3%A9 -> /ed-z"]);
  assert.deepEqual(await answer("/ed-caf%C3%A9"), [301, "/ed-z"]);
  // A reversal names the row it replaces; without that it is still a loop.
  await ok("PUT", "/redirects", { from: "/ed-a", to: "/ed-b" }, 204);
  await refused(await api("PUT", "/redirects", { from: "/ed-b", to: "/ed-a" }), 400, "redirect.loop", "to");
  assert.deepEqual(await rows("/ed-"), ["/ed-a -> /ed-b", "/ed-caf%C3%A9 -> /ed-z", "/ed-old -> /ed-newer"]);
  await ok("PUT", "/redirects", { from: "/ed-b", to: "/ed-a", replaces: "/ed-a" }, 204);
  assert.deepEqual(await rows("/ed-"), ["/ed-b -> /ed-a", "/ed-caf%C3%A9 -> /ed-z", "/ed-old -> /ed-newer"]);
  assert.deepEqual(await answer("/ed-b"), [301, "/ed-a"]);
  // A row someone else already removed: the edit still writes the new one.
  await ok("PUT", "/redirects", { from: "/ed-c", to: "/ed-d", replaces: "/ed-gone" }, 204);
  assert.deepEqual(await rows("/ed-c -"), ["/ed-c -> /ed-d"]);
  // A bad replaces is refused like a bad from, and the same roles may edit as may write.
  await refused(await api("PUT", "/redirects", { from: "/ed-e", to: "/ed-f", replaces: "nope" }), 400, "input.invalid", "replaces");
  await refused(await api("PUT", "/redirects", { from: "/ed-e", to: "/ed-f", replaces: "/ed-c" }, WRITER), 403, "auth.forbidden");
  assert.deepEqual(await rows("/ed-c -"), ["/ed-c -> /ed-d"]);
});
