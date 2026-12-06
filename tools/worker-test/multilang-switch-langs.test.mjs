// The multilang flips' budget estimate (crates/worker/src/api/v1/lang_budget.rs,
// crates/worker/src/d1/frozen_diff.rs) on a larger site with four languages, so turning off
// freezes three: the rows D1 wrote and read for each flip, against the estimate, through the
// real Worker and local D1. Turning on rebuilds only the groups changed while off (migration
// 0022): after no edit it reads a few hundred rows, not the languages. Fixture: 2,000 posts in
// 1,000 groups (each an en post and a vi, fr or de one), 3 of 50 tags each, every 3rd in a
// series.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { d1Exec, startWorker } from "./harness.mjs";

const T = Date.now();
const DAY = 86_400_000;
const TODAY = Math.floor(T / DAY);
const OWNER = `plb_${randomBytes(32).toString("base64url")}`;
const sha = (s) => createHash("sha256").update(s).digest("hex");
const LANGS = '["en","vi","fr","de"]';

let w;
before(async () => {
  w = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (1, 1, 'boss', '${sha(OWNER)}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('site_languages', '${LANGS}', ${T});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '"by_lang"', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`,
  });
  d1Exec(
    w.state,
    `WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < 50)
       INSERT INTO tags (id, slug, name) SELECT i, 'g' || i, 'G ' || i FROM s;
     INSERT INTO series (id, slug, title) VALUES (1, 'sr', 'S');
     WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < 2000)
     INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at, series_id, series_position)
     SELECT i, 'post', (i + 1) / 2, CASE WHEN i % 2 = 1 THEN 'en' WHEN i % 6 = 0 THEN 'vi' WHEN i % 6 = 2 THEN 'fr' ELSE 'de' END,
            'c' || i, 'published', ${T - DAY} + i, 1, 'Post ' || i, 'Words.', '<p>Words.</p>', ${T}, ${T}, CASE WHEN i % 3 = 0 THEN 1 END, i FROM s;
     INSERT OR IGNORE INTO post_tags SELECT id, id % 50 + 1 FROM posts;
     INSERT OR IGNORE INTO post_tags SELECT id, (id * 7) % 50 + 1 FROM posts;
     INSERT OR IGNORE INTO post_tags SELECT id, (id * 13) % 50 + 1 FROM posts;`,
  );
});
after(async () => {
  await w?.stop();
});

async function put(value) {
  const res = await fetch(`${w.url}/api/v1/settings/multilang`, {
    method: "PUT",
    headers: { authorization: `Bearer ${OWNER}`, origin: w.url, "content-type": "application/json" },
    body: JSON.stringify({ value }),
  });
  return { status: res.status, raw: await res.text() };
}

/** Runs `fn`; returns its answer and the Worker log lines it produced (wrangler forwards them a moment late). */
async function logged(fn, until) {
  const start = w.log().length;
  const out = await fn();
  for (let i = 0; i < 50 && !until.test(w.log().slice(start)); i++) await new Promise((r) => setTimeout(r, 100));
  await new Promise((r) => setTimeout(r, 200));
  return { out, log: w.log().slice(start) };
}

/** Leaves the token `left` rows of its day, under a cap the bound of turning on passes, so the guard reads the diff. */
const leave = (left) =>
  w.exec(`UPDATE settings SET value_json = '25000' WHERE key = 'write_daily_rows';
    INSERT INTO rate_counts (key, minute, n, day, day_rows) VALUES ('write:user:1', 0, 1, ${TODAY}, ${25_000 - left})
    ON CONFLICT (key) DO UPDATE SET day = ${TODAY}, day_rows = ${25_000 - left}`);

async function flip(value, what) {
  const { out, log } = await logged(() => put(value), /d1\.batch put_setting/);
  assert.equal(out.status, 204, out.raw);
  const b = log.match(/lang_budget allowed[^\n]* estimated_rows=(\d+) estimated_reads=(\d+)/);
  const m = log.match(/d1\.batch put_setting statements=\d+ rows_written=(\d+)[^\n]* rows_read=(\d+) guard_rows_read=(\d+)/);
  assert.ok(b && m, log);
  const [est, reads, written, read, guard] = [b[1], b[2], m[1], m[2], m[3]].map(Number);
  const off = (e, g) => Math.abs(e - g) / Math.max(g, 1);
  console.log(`${what}: estimated ${est} rows written, D1 ${written} (${(off(est, written) * 100).toFixed(1)}% off); estimated ${reads} read, D1 ${read} (${(off(reads, read) * 100).toFixed(1)}% off)`);
  assert.ok(off(est, written) <= 0.1, `${what}: rows ${est} vs ${written}`);
  assert.ok(off(reads, read) <= 0.15, `${what}: reads ${reads} vs ${read}`);
  // `read` is the whole batch (the estimate counts the slug guard's scan of the live posts too); `listing` is what the rebuild reads, without it.
  return { log, read, listing: read - guard, guard };
}

test("three frozen languages: turning off and on again after edits, each estimate within 10% (writes) and 15% (reads) of D1", async () => {
  // Under the bound of en's fallback rows from the counters (about 21,600 here, the real count
  // is 0: every group has an en post), so the guard counts them (migration 0028).
  leave(3_000);
  const off = await flip("off", "multilang off, 2,000 posts, 3 frozen");
  assert.match(off.log, /fallback=read:en:Fallbacks \{ rows: 0,/);
  // No frozen row is read; 0028's fallback step reads each published group once (its post
  // and its en row) to find those with no en row: about 2 reads per post.
  assert.ok(off.listing < 400 + 3 * 2_000, `turning off reads no frozen row: ${off.listing}`);
  // The guard looks at every live post once: about 5 reads each (2,000 posts here).
  assert.ok(off.guard > 4 * 2_000 && off.guard < 6 * 2_000, `the slug guard read ${off.guard} rows`);
  assert.deepEqual(w.query("SELECT lang FROM listing_frozen ORDER BY lang").map((r) => r.lang), ["de", "fr", "vi"]);
  leave(3_000);
  const none = await flip("by_lang", "multilang on after 0 edits, 3 frozen");
  assert.match(none.log, /diff=dirty /);
  // No edit: the settings and the empty set, never the frozen languages' rows (a full
  // rebuild reads about 94,000 here).
  // Plus 0028's purge, which walks en's 1,000 rows once for fallback rows (none here).
  assert.ok(none.read < 1_000 + 1_000, `turning on after no edit reads ${none.read} rows`);
  leave(3_000);
  await flip("off", "multilang off again");
  // 200 edits (10%): dates, tags swapped, posts trashed, new posts.
  w.exec(`UPDATE posts SET published_at = published_at + 5 WHERE id BETWEEN 101 AND 150;
    DELETE FROM post_tags WHERE post_id BETWEEN 201 AND 250;
    INSERT OR IGNORE INTO post_tags SELECT id, (id * 3) % 50 + 1 FROM posts WHERE id BETWEEN 201 AND 250;
    UPDATE posts SET status = 'trashed', trashed_from = 'published' WHERE id BETWEEN 301 AND 350;
    WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < 50)
      INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
      SELECT 9000 + i, 'post', 9000 + i, CASE i % 4 WHEN 0 THEN 'en' WHEN 1 THEN 'vi' WHEN 2 THEN 'fr' ELSE 'de' END, 'n' || i, 'published', ${T} + i, 1, 'New', 'Words.', '<p>Words.</p>', ${T}, ${T} FROM s;
    INSERT OR IGNORE INTO post_tags SELECT id, id % 50 + 1 FROM posts WHERE id > 9000;`);
  leave(5_000);
  const on = await flip("by_lang", "multilang on after 200 edits, 3 frozen");
  assert.match(on.log, /diff=dirty /);
  assert.ok(on.read < 30_000, `200 edits read ${on.read} rows, not the whole languages`);
});
