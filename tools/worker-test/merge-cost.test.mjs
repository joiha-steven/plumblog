// What a tag merge costs D1: `meta.rows_written` of the merge batch, summed (the test build logs
// it as `d1.batch merge_taxon statements=N rows_written=M`, crates/worker/src/d1/mod.rs), for a
// tag on 0, 100 and 2,000 posts. The bound is the measured value plus a small margin, so a
// change that writes more per post shows. Also: one failing statement undoes the whole batch.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { d1Exec, d1Query, startWorker } from "./harness.mjs";

const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const OWNER = `plb_${randomBytes(32).toString("base64url")}`;

let w;
before(async () => {
  w = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (1, 1, 'boss', '${sha(OWNER)}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T}), ('site_languages', '["en","vi"]', ${T});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '"by_lang"', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`,
  });
});
after(async () => {
  await w?.stop();
});

async function api(method, path, body) {
  const res = await fetch(`${w.url}/api/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${OWNER}`, origin: w.url, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const raw = await res.text();
  return { status: res.status, raw, json: raw ? JSON.parse(raw) : null };
}
const mkTag = async (slug) => {
  const r = await api("POST", "/tags", { slug, name: slug });
  assert.equal(r.status, 201, r.raw);
  return r.json;
};
const count = (sql) => Object.values(d1Query(w.state, sql)[0])[0];

/**
 * `n` published posts (every 4th in Vietnamese, so the merge writes redirects for two languages)
 * linked to `src`; every 5th also linked to `into`. Written straight into D1: the API would take
 * minutes for 2,000 posts. Ids start at `base`.
 */
function seed(base, n, src, into) {
  if (n === 0) return;
  d1Exec(
    w.state,
    `WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < ${n})
     INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
     SELECT ${base} + i, 'post', ${base} + i, CASE WHEN i % 4 = 0 THEN 'vi' ELSE 'en' END, 'c${base}-' || i, 'published', ${T - 1000}, 1,
            'Post ' || i, 'Words.', '<p>Words.</p>', ${T}, ${T} FROM s;
     WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < ${n})
     INSERT INTO post_tags (post_id, tag_id) SELECT ${base} + i, ${src} FROM s;
     WITH RECURSIVE s(i) AS (SELECT 5 UNION ALL SELECT i + 5 FROM s WHERE i + 5 <= ${n})
     INSERT INTO post_tags (post_id, tag_id) SELECT ${base} + i, ${into} FROM s;`,
  );
}

/** Merges and returns the summed rows_written the Worker logged for that one batch. */
async function mergeCost(src, into) {
  const before = w.log().length;
  const r = await api("POST", `/tags/${src.id}/merge`, { into: into.id });
  assert.equal(r.status, 200, r.raw);
  const find = () => [...w.log().slice(before).matchAll(/d1\.batch merge_taxon statements=(\d+) rows_written=(\d+) parts=(\S+)/g)];
  // wrangler forwards the Worker's log a moment after the answer.
  for (let i = 0; i < 50 && find().length === 0; i++) await new Promise((r) => setTimeout(r, 100));
  const lines = find();
  assert.equal(lines.length, 1, "exactly one merge batch");
  return { statements: Number(lines[0][1]), rows: Number(lines[0][2]), parts: lines[0][3] };
}

// Measured on local D1 (miniflare, SQLite): 0 posts 1 row, 100 posts 894, 2,000 posts 17,614, about
// 8.8 per post: 1 version bump, 4 per new link (row + `post_tags_tag` entry, and the counter
// trigger of migration 0016 raising the target's `tag_counts` row + its `tag_counts_lang` entry;
// posts that already carry the target add none), 1 per cascaded link delete (its counter
// decrement matches nothing: the source's counter rows go by cascade first, 1 each), plus the tag
// row and 4 redirect rows; and migration 0019's reader listings: each post here is alone in its
// group, so it lists in both site languages, and each of the source's tag rows moves to the target
// (2 per language: the row and its `tag_listing_page` entry, `merge_tags_listing`), or is deleted
// when the post has both (1 per language). Before 0019 it was 528 and 10,408 (per-row triggers
// alone, without the merge's set move, 35,208); before the counters (#247) 366 and 7,206.
// Migration 0025 (strict by_lang pages) adds one `tag_listing_native` entry to each tag row moved
// or deleted in the post's own language (1 per post here): 976 and 19,216 now, +82 and +1,602.
// Bounds are measured + ~5%. Real D1 bills a deleted row once too, index entries aside (PR #247's
// drill).
const CASES = [
  { n: 0, max: 5 },
  { n: 100, max: 1030 },
  { n: 2000, max: 20200 },
];

for (const [k, { n, max }] of CASES.entries()) {
  test(`merging a tag on ${n} posts writes at most ${max} D1 rows`, async () => {
    const src = await mkTag(`src-${n}`);
    const into = await mkTag(`into-${n}`);
    seed((k + 1) * 100_000, n, src.id, into.id);
    const { statements, rows, parts } = await mergeCost(src, into);
    console.log(`merge-cost posts=${n} statements=${statements} rows_written=${rows} per_post=${n ? (rows / n).toFixed(2) : "-"} parts=${parts}`);
    assert.ok(rows <= max, `rows_written ${rows} > ${max}`);
    const expectLinks = n ? n : 0;
    // Every post ends linked to `into` once; the merged tag is gone.
    assert.equal(count(`SELECT COUNT(*) FROM post_tags WHERE tag_id = ${into.id}`), expectLinks);
    assert.equal(count(`SELECT COUNT(*) FROM tags WHERE id = ${src.id}`), 0);
  });
}

test("one failing statement in the merge batch undoes the whole merge", async () => {
  const src = await mkTag("atomic-src");
  const into = await mkTag("atomic-into");
  seed(900_000, 40, src.id, into.id);
  const snap = () => ({
    versions: count("SELECT SUM(version) FROM posts WHERE id > 900000"),
    srcLinks: count(`SELECT COUNT(*) FROM post_tags WHERE tag_id = ${src.id}`),
    intoLinks: count(`SELECT COUNT(*) FROM post_tags WHERE tag_id = ${into.id}`),
    redirects: count("SELECT COUNT(*) FROM redirects"),
    tag: count(`SELECT COUNT(*) FROM tags WHERE id = ${src.id}`),
    bump: count("SELECT content_version FROM site WHERE id = 1"),
  });
  const before = snap();
  // The batch's last statement (DELETE FROM tags) fails after the others have written.
  d1Exec(w.state, "CREATE TRIGGER refuse_tag_delete BEFORE DELETE ON tags BEGIN SELECT RAISE(ABORT, 'refused for the test'); END;");
  const bad = await api("POST", `/tags/${src.id}/merge`, { into: into.id });
  assert.equal(bad.status, 500, bad.raw);
  assert.deepEqual(snap(), before, "nothing changed");
  d1Exec(w.state, "DROP TRIGGER refuse_tag_delete;");
  const good = await api("POST", `/tags/${src.id}/merge`, { into: into.id });
  assert.equal(good.status, 200, good.raw);
  assert.equal(snap().tag, 0);
});
