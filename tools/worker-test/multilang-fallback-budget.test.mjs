// The budget guard of a multilang flip since migration 0028 (crates/worker/src/api/v1/
// lang_budget.rs, crates/worker/src/d1/frozen_diff.rs `Fallbacks`): turning by_lang off builds
// the main language's fallback rows (`native = 0`), turning it on deletes them. The flip is all
// or nothing: over what is left today it is refused before any write (settings, listing rows,
// counters and marks identical); allowed, D1's rows written and read stay within 10% and 15% of
// the estimate, after edits made while off too, and for a new main language while off.
// Fixture: 1,050 posts in en, vi and fr; 400 groups have no en post (200 vi only, 150 fr only,
// 50 vi + fr), 1 to 3 of 30 tags a post (every tag used by en posts too), every 4th post in a series.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { d1Exec, startWorker } from "./harness.mjs";

const T = Date.now();
const DAY = 86_400_000;
const TODAY = Math.floor(T / DAY);
const OWNER = `plb_${randomBytes(32).toString("base64url")}`;
const sha = (s) => createHash("sha256").update(s).digest("hex");
const LANGS = '["en","vi","fr"]';
const KEY = "write:user:1";
const CAP = 25_000;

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
  const post = (from, to, group, lang) => `WITH RECURSIVE s(i) AS (SELECT ${from} UNION ALL SELECT i + 1 FROM s WHERE i < ${to})
     INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at, series_id, series_position)
     SELECT i, 'post', ${group}, ${lang}, 'c' || i, 'published', ${T - DAY} + i, 1, 'Post ' || i, 'Words.', '<p>Words.</p>', ${T}, ${T},
            CASE WHEN i % 4 = 0 THEN 1 END, i FROM s;`;
  d1Exec(
    w.state,
    `WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < 30)
       INSERT INTO tags (id, slug, name) SELECT i, 'g' || i, 'G ' || i FROM s;
     INSERT INTO series (id, slug, title) VALUES (1, 'sr', 'S');
     ${post(1, 600, "(i + 1) / 2", "CASE WHEN i % 2 = 0 THEN 'vi' ELSE 'en' END")}
     ${post(1001, 1200, "i", "'vi'")}
     ${post(2001, 2150, "i", "'fr'")}
     ${post(3001, 3100, "(i + 1) / 2", "CASE WHEN i % 2 = 0 THEN 'fr' ELSE 'vi' END")}
     INSERT OR IGNORE INTO post_tags SELECT id, (id / 2) % 30 + 1 FROM posts;
     INSERT OR IGNORE INTO post_tags SELECT id, (id / 2 * 7 + 3) % 30 + 1 FROM posts WHERE id % 3 >= 1;
     INSERT OR IGNORE INTO post_tags SELECT id, (id / 2 * 13 + 5) % 30 + 1 FROM posts WHERE id % 3 = 2;`,
  );
});
after(async () => {
  await w?.stop();
});

async function put(key, value) {
  const res = await fetch(`${w.url}/api/v1/settings/${key}`, {
    method: "PUT",
    headers: { authorization: `Bearer ${OWNER}`, origin: w.url, "content-type": "application/json" },
    body: JSON.stringify({ value }),
  });
  const raw = await res.text();
  return { status: res.status, retryAfter: res.headers.get("retry-after"), json: raw ? JSON.parse(raw) : null, raw };
}

/** Runs `fn`; its answer and the Worker log lines it produced (wrangler forwards them a moment late). */
async function logged(fn, until) {
  const start = w.log().length;
  const out = await fn();
  for (let i = 0; i < 50 && !until.test(w.log().slice(start)); i++) await new Promise((r) => setTimeout(r, 100));
  await new Promise((r) => setTimeout(r, 200));
  return { out, log: w.log().slice(start) };
}

const rows = (sql) => JSON.stringify(w.query(sql));
/** Everything a flip could write; `live`: counters at zero left out (the triggers keep them, a fresh build makes none). */
const snapshot = (live = false) => ({
  settings: rows("SELECT key, value_json FROM settings WHERE key IN ('multilang', 'site_lang', 'site_languages') ORDER BY key"),
  listing: rows("SELECT * FROM listing ORDER BY grp, lang"),
  tags: rows("SELECT * FROM tag_listing ORDER BY grp, lang, tag_id"),
  counts: rows(`SELECT * FROM listing_counts ${live ? "WHERE entries <> 0 OR native <> 0" : ""} ORDER BY kind, lang, key_id`),
  frozen: rows("SELECT * FROM listing_frozen ORDER BY lang") + rows("SELECT * FROM listing_frozen_since ORDER BY lang"),
  fallbacks: rows("SELECT * FROM listing_fallbacks ORDER BY lang"),
  dirty: rows("SELECT * FROM listing_dirty ORDER BY grp"),
});
const count = (sql) => w.query(sql)[0].n;
const fallbackRows = (lang) => count(`SELECT COUNT(*) AS n FROM listing WHERE lang = '${lang}' AND native = 0`);
const leave = (left) =>
  w.exec(`INSERT INTO rate_counts (key, minute, n, day, day_rows) VALUES ('${KEY}', 0, 1, ${TODAY}, ${CAP - left})
    ON CONFLICT (key) DO UPDATE SET day = ${TODAY}, day_rows = ${CAP - left}`);
const spendD1 = (n) =>
  w.exec(`INSERT INTO rate_counts (key, minute, n, day, day_rows) VALUES ('write:user:999', 0, 1, ${TODAY}, ${n})
    ON CONFLICT (key) DO UPDATE SET day = ${TODAY}, day_rows = ${n}`);

/** The budget line: verdict, how the fallback build was estimated, the estimate. */
function budgetLine(log) {
  const m = log.match(/lang_budget (allowed|refused)[^\n]* fallback=(\S+) [^\n]* estimated_rows=(\d+) estimated_reads=(\d+)/);
  assert.ok(m, `a lang_budget line in:\n${log}`);
  return { verdict: m[1], fallback: m[2], rows: Number(m[3]), reads: Number(m[4]) };
}

function saveCost(log) {
  const m = log.match(/d1\.batch (?:put|delete)_setting statements=\d+ rows_written=(\d+)[^\n]* rows_read=(\d+)/);
  assert.ok(m, `a settings batch in:\n${log}`);
  return { written: Number(m[1]), read: Number(m[2]) };
}

/** The estimate against what D1 billed: writes within 10%, reads within 15%, either way. */
function assertEstimate(log, what) {
  const est = budgetLine(log);
  const got = saveCost(log);
  // The guard's inputs (the counters left out) and the save's statements, for refitting.
  console.log((log.match(/lang_budget allowed[^\n]*/)?.[0] ?? "").replace(/counters=\[.*?\] frozen_diffs/, "frozen_diffs"));
  console.log(log.match(/d1\.batch (?:put|delete)_setting [^\n]*/)?.[0] ?? "");
  const off = (e, g) => Math.abs(e - g) / Math.max(g, 1);
  console.log(`${what}: fallback=${est.fallback}; estimated ${est.rows} rows written, D1 ${got.written} (${(off(est.rows, got.written) * 100).toFixed(1)}% off); estimated ${est.reads} read, D1 ${got.read} (${(off(est.reads, got.read) * 100).toFixed(1)}% off)`);
  assert.ok(off(est.rows, got.written) <= 0.1, `${what}: rows ${est.rows} vs ${got.written}`);
  assert.ok(off(est.reads, got.read) <= 0.15, `${what}: reads ${est.reads} vs ${got.read}`);
  return { est, got };
}

/** Refused with `code`: the numbers a client needs, nothing written, the save never ran. */
async function assertRefused(key, value, code, what) {
  const before = snapshot();
  const { out, log } = await logged(() => put(key, value), /lang_budget/);
  assert.equal(out.status, 429, `${what}: ${out.raw}`);
  assert.equal(out.json.error, code, out.raw);
  for (const n of ["estimated_rows", "limit_rows", "left_rows", "resets_at"]) assert.equal(typeof out.json[n], "number", `${what}: ${n} in ${out.raw}`);
  assert.ok(out.json.estimated_rows > out.json.left_rows, out.raw);
  assert.equal(out.json.resets_at, (TODAY + 1) * DAY);
  assert.ok(Number(out.retryAfter) > 0, "Retry-After until 00:00 UTC");
  assert.doesNotMatch(log, /d1\.batch (put|delete)_setting/, `${what}: the settings save never ran`);
  assert.deepEqual(snapshot(), before, `${what}: nothing written`);
  const line = budgetLine(log);
  assert.equal(line.verdict, "refused");
  console.log(`${what}: refused ${code}, estimated ${out.json.estimated_rows} rows, ${out.json.left_rows} left of ${out.json.limit_rows} (fallback=${line.fallback})`);
  return out.json;
}

/** The tables emptied, then the list saved again with other spacing: the triggers build every listed language from nothing. */
function freshBuild() {
  w.exec(`DELETE FROM tag_listing; DELETE FROM listing; DELETE FROM listing_counts;
    UPDATE settings SET value_json = '["en", "vi", "fr"]' WHERE key = 'site_languages';
    UPDATE settings SET value_json = '${LANGS}' WHERE key = 'site_languages';`);
  return snapshot(true);
}

let offEstimate;
test("turning off over what is left today is refused before any write, by the caller's budget and by D1's day", async () => {
  assert.equal(count("SELECT COUNT(*) AS n FROM listing WHERE native = 0"), 0, "by_lang holds no fallback row");
  leave(100);
  const budget = await assertRefused("multilang", "off", "settings.languages_over_budget", "off, 100 rows left");
  assert.equal(budget.limit_rows, CAP);
  offEstimate = budget.estimated_rows;
  leave(CAP);
  spendD1(100_000 - 100);
  const d1 = await assertRefused("multilang", "off", "settings.languages_over_d1", "off, D1's day spent");
  assert.equal(d1.limit_rows, 100_000);
  spendD1(0);
});

test("turning off builds the main language's fallback rows; the counted estimate holds D1's rows", async () => {
  // Less left than the bound from the counters, more than the count: the guard counts.
  leave(Math.ceil(offEstimate * 1.1) + 50);
  const { out, log } = await logged(() => put("multilang", "off"), /d1\.batch put_setting/);
  assert.equal(out.status, 204, out.raw);
  const { est } = assertEstimate(log, "by_lang -> off, 400 groups without en");
  assert.match(est.fallback, /^read:en:/, "the fallback rows were counted");
  assert.equal(fallbackRows("en"), 400);
  assert.equal(fallbackRows("vi") + fallbackRows("fr"), 0, "frozen as they were: native only");
  assert.equal(rows("SELECT lang FROM listing_fallbacks"), '[{"lang":"en"}]');
  // Saved again with the same value: nothing to build, no estimate.
  const again = await logged(() => put("multilang", "off"), /d1\.batch put_setting/);
  assert.equal(again.out.status, 204);
  assert.doesNotMatch(again.log, /lang_budget/);
});

test("turning on after edits while off deletes the fallbacks and thaws vi and fr; the estimate holds, and over budget nothing changes", async () => {
  // Edits while off: an en translation for 10 vi-only groups (fallback -> native), 10 fr-only
  // posts trashed (fallbacks gone), 10 new vi-only posts (new fallbacks), tags swapped on 10
  // fallback originals, dates of 10 vi posts.
  w.exec(`WITH RECURSIVE s(i) AS (SELECT 1001 UNION ALL SELECT i + 1 FROM s WHERE i < 1010)
      INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
      SELECT 5000 + i, 'post', i, 'en', 'e' || i, 'published', ${T} + i, 1, 'En', 'Words.', '<p>Words.</p>', ${T}, ${T} FROM s;
    INSERT OR IGNORE INTO post_tags SELECT id, id % 30 + 1 FROM posts WHERE id > 6000 AND id <= 6010;
    UPDATE posts SET status = 'trashed', trashed_from = 'published' WHERE id BETWEEN 2001 AND 2010;
    WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < 10)
      INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
      SELECT 7000 + i, 'post', 7000 + i, 'vi', 'n' || i, 'published', ${T} + i, 1, 'New', 'Words.', '<p>Words.</p>', ${T}, ${T} FROM s;
    INSERT OR IGNORE INTO post_tags SELECT id, (id * 3) % 30 + 1 FROM posts WHERE id BETWEEN 7001 AND 7010;
    DELETE FROM post_tags WHERE post_id BETWEEN 1101 AND 1110;
    INSERT OR IGNORE INTO post_tags SELECT id, (id * 11) % 30 + 1 FROM posts WHERE id BETWEEN 1101 AND 1110;
    UPDATE posts SET published_at = published_at + 5 WHERE id IN (2, 4, 6, 8, 10, 12, 14, 16, 18, 20);`);
  assert.equal(fallbackRows("en"), 400 - 10 - 10 + 10, "the triggers kept en's fallbacks right while off");
  leave(50);
  await assertRefused("multilang", "by_lang", "settings.languages_over_budget", "on, 50 rows left");
  leave(CAP);
  const { out, log } = await logged(() => put("multilang", "by_lang"), /d1\.batch put_setting/);
  assert.equal(out.status, 204, out.raw);
  assertEstimate(log, "off -> by_lang after 50 edits");
  assert.equal(count("SELECT COUNT(*) AS n FROM listing WHERE native = 0") + count("SELECT COUNT(*) AS n FROM tag_listing WHERE native = 0"), 0);
  assert.equal(count("SELECT COUNT(*) AS n FROM listing_fallbacks"), 0);
  const flipped = snapshot(true);
  assert.deepEqual(flipped, freshBuild(), "equal to a fresh by_lang build");
});

test("a new main language while by_lang builds nothing: native rows only", async () => {
  const before = snapshot();
  const { out, log } = await logged(() => put("site_lang", "vi"), /d1\.batch put_setting/);
  assert.equal(out.status, 204, out.raw);
  assert.doesNotMatch(log, /lang_budget/, "the listed languages do not change: no estimate");
  assert.ok(saveCost(log).written <= 3, `the setting and the version: ${log}`);
  assert.equal(count("SELECT COUNT(*) AS n FROM listing WHERE native = 0"), 0);
  assert.equal(snapshot().listing, before.listing);
  assert.equal((await logged(() => put("site_lang", "en"), /d1\.batch put_setting/)).out.status, 204);
});

test("a new main language while off: vi thawed from the dirty set and its fallbacks built, then en again, then on; each estimate holds", async () => {
  leave(CAP);
  assert.equal((await logged(() => put("multilang", "off"), /d1\.batch put_setting/)).out.status, 204);
  // A few edits while off, so the dirty set is not empty.
  w.exec(`UPDATE posts SET published_at = published_at + 7 WHERE id IN (1, 3, 1150, 2100, 3001);`);
  // vi lacks the 140 fr-only groups left; its bound from the counters is far above that.
  leave(4_000);
  const vi = await logged(() => put("site_lang", "vi"), /d1\.batch put_setting/);
  assert.equal(vi.out.status, 204, vi.out.raw);
  const { est } = assertEstimate(vi.log, "site_lang en -> vi while off");
  assert.match(est.fallback, /^read:vi:/);
  assert.equal(fallbackRows("vi"), 140);
  assert.equal(rows("SELECT lang FROM listing_fallbacks ORDER BY lang"), '[{"lang":"en"},{"lang":"vi"}]');
  // Back to en: frozen with its fallbacks and marked, so only its thaw.
  leave(CAP);
  const en = await logged(() => put("site_lang", "en"), /d1\.batch put_setting/);
  assert.equal(en.out.status, 204, en.out.raw);
  const back = budgetLine(en.log);
  assert.equal(back.fallback, "none", "en is marked: nothing to build");
  const on = await logged(() => put("multilang", "by_lang"), /d1\.batch put_setting/);
  assert.equal(on.out.status, 204, on.out.raw);
  assertEstimate(on.log, "off -> by_lang, en and vi fallbacks");
  assert.equal(count("SELECT COUNT(*) AS n FROM listing WHERE native = 0"), 0);
  assert.deepEqual(snapshot(true), freshBuild(), "equal to a fresh by_lang build");
});

test("published posts in a language no longer listed get en fallbacks when turning off: counted, never left to the counters' bound", async () => {
  // 1,000 published de posts, each its own group with 2 tags; de is not in site_languages, so
  // by_lang lists none of them and no counter knows them, yet turning off builds an en row for
  // each group. A bound from the counters would miss them.
  w.exec(`WITH RECURSIVE s(i) AS (SELECT 20001 UNION ALL SELECT i + 1 FROM s WHERE i < 21000)
      INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
      SELECT i, 'post', i, 'de', 'd' || i, 'published', ${T} + i, 1, 'De', 'Words.', '<p>Words.</p>', ${T}, ${T} FROM s;
    INSERT OR IGNORE INTO post_tags SELECT id, id % 30 + 1 FROM posts WHERE id BETWEEN 20001 AND 21000;
    INSERT OR IGNORE INTO post_tags SELECT id, (id * 7 + 2) % 30 + 1 FROM posts WHERE id BETWEEN 20001 AND 21000;`);
  assert.equal(count("SELECT COUNT(*) AS n FROM listing WHERE lang = 'de'"), 0);
  // A full day left: whatever the guard estimates fits, so it is held to D1's real rows.
  leave(CAP);
  spendD1(0);
  const off = await logged(() => put("multilang", "off"), /d1\.batch put_setting/);
  assert.equal(off.out.status, 204, off.out.raw);
  const { est } = assertEstimate(off.log, "by_lang -> off, 1,000 posts in an unlisted language");
  assert.match(est.fallback, /^read:en:/, "counted, not bounded");
  assert.equal(count("SELECT COUNT(*) AS n FROM listing WHERE lang = 'en' AND grp BETWEEN 20001 AND 21000 AND native = 0"), 1_000);
  leave(CAP);
  const on = await logged(() => put("multilang", "by_lang"), /d1\.batch put_setting/);
  assert.equal(on.out.status, 204, on.out.raw);
  assertEstimate(on.log, "off -> by_lang, their fallbacks deleted");
  assert.equal(count("SELECT COUNT(*) AS n FROM listing WHERE native = 0"), 0);
});
