// The `multilang` setting through the real Worker and local D1 (migration 0021): only "off" or
// "by_lang" is stored; by_lang -> off keeps every listing row and freezes the other languages
// (nothing maintains or reads them; the main language lists each group once: migration 0028
// builds its fallback rows, here the one vi-only group, and turning on deletes them), off -> by_lang
// makes them right as a diff of the groups changed while off (0022; whole when that set was
// lost), equal to a fresh build, and the stored `site_languages` never
// changes. Turning off is refused while two posts listed in
// the main language share a slug (off serves them all at `/<slug>`), naming the pairs. A
// writer may not change it. The budget guard's estimate of each flip (crates/worker/src/d1/
// frozen_diff.rs) is held to the rows D1 wrote and read, after no edit and after edits. Fixture: 600 posts in en+vi groups, three site languages.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { d1Exec, startWorker } from "./harness.mjs";

const T = Date.now();
const DAY = 86_400_000;
const OWNER = `plb_${randomBytes(32).toString("base64url")}`;
const WRITER = `plb_${randomBytes(32).toString("base64url")}`;
const sha = (s) => createHash("sha256").update(s).digest("hex");
const LANGS = '["en","vi","fr"]';

let w;
before(async () => {
  w = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}), (2, 'wren', 'wren', 'Wren', 'writer', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (1, 1, 'boss', '${sha(OWNER)}', 'owner', ${T}, NULL, NULL), (2, 2, 'pen', '${sha(WRITER)}', 'writer', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('site_languages', '${LANGS}', ${T});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '"by_lang"', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`,
  });
  // 600 published posts in groups of two (en, vi), 3 of 20 tags each, every 3rd in a series;
  // post 9001 alone in vi with slug `c1`, the slug of en post 1: both are listed in en; page 9002
// alone in fr with slug `c3`, en post 3's: off would serve both at `/c3`.
  d1Exec(
    w.state,
    `WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < 20)
       INSERT INTO tags (id, slug, name) SELECT i, 'g' || i, 'G ' || i FROM s;
     INSERT INTO series (id, slug, title) VALUES (1, 'sr', 'S');
     WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < 600)
     INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at, series_id, series_position)
     SELECT i, 'post', (i + 1) / 2, CASE WHEN i % 2 = 0 THEN 'vi' ELSE 'en' END, 'c' || i, 'published', ${T - DAY} + i, 1,
            'Post ' || i, 'Words.', '<p>Words.</p>', ${T}, ${T}, CASE WHEN i % 3 = 0 THEN 1 END, i FROM s;
     INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
       VALUES (9001, 'post', 9001, 'vi', 'c1', 'published', ${T - DAY}, 1, 'Clash', 'Words.', '<p>Words.</p>', ${T}, ${T}),
       (9002, 'page', 9002, 'fr', 'c3', 'published', ${T - DAY}, 1, 'Page', 'Words.', '<p>Words.</p>', ${T}, ${T});
     INSERT OR IGNORE INTO post_tags SELECT id, id % 20 + 1 FROM posts;
     INSERT OR IGNORE INTO post_tags SELECT id, (id * 7) % 20 + 1 FROM posts;
     INSERT OR IGNORE INTO post_tags SELECT id, (id * 13) % 20 + 1 FROM posts;`,
  );
});
after(async () => {
  await w?.stop();
});

async function call(method, key, value, token = OWNER) {
  const res = await fetch(`${w.url}/api/v1/settings${key ? `/${key}` : ""}`, {
    method,
    headers: { authorization: `Bearer ${token}`, origin: w.url, "content-type": "application/json" },
    body: value === undefined ? undefined : JSON.stringify({ value }),
  });
  const raw = await res.text();
  return { status: res.status, json: raw ? JSON.parse(raw) : null, raw };
}

/** Runs `fn`; returns its answer and the Worker log lines it produced (wrangler forwards them a moment late). Every save before a measured one goes through it too, so a late line is never read as the next save's. */
async function logged(fn, until) {
  const start = w.log().length;
  const out = await fn();
  for (let i = 0; i < 50 && !until.test(w.log().slice(start)); i++) await new Promise((r) => setTimeout(r, 100));
  await new Promise((r) => setTimeout(r, 200));
  return { out, log: w.log().slice(start) };
}

const rows = (sql) => JSON.stringify(w.query(sql));
/** Every listing row, tag row and counter, in order: equal snapshots are equal tables. */
const tables = () => ({
  listing: rows("SELECT * FROM listing ORDER BY grp, lang"),
  tags: rows("SELECT * FROM tag_listing ORDER BY grp, lang, tag_id"),
  counts: rows("SELECT * FROM listing_counts WHERE entries <> 0 OR native <> 0 ORDER BY kind, lang, key_id"),
});
const perLang = () => w.query("SELECT lang, COUNT(*) AS n FROM listing GROUP BY lang ORDER BY lang");
const stored = (key) => w.query(`SELECT value_json FROM settings WHERE key = '${key}'`)[0]?.value_json;
/** The written rows and reads of the settings save (`d1.batch put_setting ...`). */
function saveCost(log) {
  const m = log.match(/d1\.batch (?:put|delete)_setting statements=\d+ rows_written=(\d+)[^\n]* rows_read=(\d+)/);
  assert.ok(m, `a settings batch in:\n${log}`);
  return { written: Number(m[1]), read: Number(m[2]) };
}

/** The budget line of a flip: `lang_budget allowed ... estimated_rows=N estimated_reads=E ...`. */
function budgetLine(log) {
  const m = log.match(/lang_budget allowed[^\n]* estimated_rows=(\d+) estimated_reads=(\d+)/);
  assert.ok(m, `a lang_budget line in:\n${log}`);
  return { rows: Number(m[1]), reads: Number(m[2]) };
}

/** The guard's estimate against what D1 billed for the save, as tools/worker-test/lang-budget.test.mjs holds it: writes within 10%, reads within 15%. */
function assertEstimate(log, what) {
  const est = budgetLine(log);
  const got = saveCost(log);
  // The guard's inputs (the counters left out), for refitting.
  console.log((log.match(/lang_budget allowed[^\n]*/)?.[0] ?? "").replace(/counters=\[.*?\] frozen_diffs/, "frozen_diffs"));
  const off = (e, g) => Math.abs(e - g) / Math.max(g, 1);
  console.log(`${what}: estimated ${est.rows} rows written, D1 ${got.written} (${(off(est.rows, got.written) * 100).toFixed(1)}% off); estimated ${est.reads} read, D1 ${got.read} (${(off(est.reads, got.read) * 100).toFixed(1)}% off)`);
  assert.ok(off(est.rows, got.written) <= 0.1, `${what}: rows ${est.rows} vs ${got.written}`);
  assert.ok(off(est.reads, got.read) <= 0.15, `${what}: reads ${est.reads} vs ${got.read}`);
  return got;
}

const TODAY = Math.floor(T / DAY);
/** Leaves the owner's token `left` rows of its day (cap 25,000): under the bound of turning on (about 17,000 here), so the guard reads the diff; 25,000 leaves room for the bound, so it skips the read. */
const leave = (left) =>
  w.exec(`INSERT INTO rate_counts (key, minute, n, day, day_rows) VALUES ('write:user:1', 0, 1, ${TODAY}, ${25_000 - left})
    ON CONFLICT (key) DO UPDATE SET day = ${TODAY}, day_rows = ${25_000 - left}`);

let built;
test("the setting reads back and only the two words are stored", async () => {
  built = tables();
  // by_lang keeps native rows only (migration 0028): en's 300 groups, vi's 300 and post 9001;
  // fr has a page, no post, so no row.
  assert.deepEqual(perLang(), [{ lang: "en", n: 300 }, { lang: "vi", n: 301 }]);
  const all = await call("GET", "");
  assert.equal(all.status, 200, all.raw);
  assert.equal(all.json.settings.multilang, "by_lang");
  for (const bad of ["maybe", "BY_LANG", "", 7, true, null, ["off"]]) {
    const r = await call("PUT", "multilang", bad);
    assert.equal(r.status, 400, `${JSON.stringify(bad)}: ${r.raw}`);
    assert.equal(r.json.error, "settings.multilang_invalid");
    assert.equal(r.json.field, "value");
  }
  assert.equal(stored("multilang"), '"by_lang"');
  assert.deepEqual(tables(), built, "a refused value writes nothing");
});

test("a writer may not change it", async () => {
  for (const [method, value] of [["PUT", "off"], ["DELETE", undefined]]) {
    const r = await call(method, "multilang", value, WRITER);
    assert.equal(r.status, 403, r.raw);
  }
  assert.equal(stored("multilang"), '"by_lang"');
});

test("turning off is refused while two posts listed in the main language share a slug, naming them", async () => {
  for (const [method, value] of [["PUT", "off"], ["DELETE", undefined]]) {
    const { out: r, log } = await logged(() => call(method, "multilang", value), /multilang off refused/);
    assert.equal(r.status, 409, r.raw);
    assert.equal(r.json.error, "settings.multilang_slug_clash");
    assert.deepEqual(r.json.clashes, [[1, 9001], [3, 9002]]);
    const ids = [1, 3, 9001, 9002];
    assert.deepEqual(r.json.clash_posts.map((p) => p.id), ids);
    for (const p of r.json.clash_posts) {
      const [row] = w.query(`SELECT title, slug, lang FROM posts WHERE id = ${p.id}`);
      assert.deepEqual({ title: p.title, slug: p.slug, lang: p.lang }, row);
      assert.ok(p.title && p.slug && p.lang, JSON.stringify(p));
    }
    assert.match(log, /multilang off refused settings\.multilang_slug_clash: 2 pairs of live posts share a slug/);
  }
  assert.equal(stored("multilang"), '"by_lang"');
  assert.equal(stored("site_languages"), LANGS);
  assert.deepEqual(tables(), built, "nothing written");
});

test("turning off is refused while a live post or page, in any language, has a router-owned slug, naming it", async () => {
  // The clashes above renamed away: only the reserved word is left to refuse.
  w.exec("UPDATE posts SET slug = 'c1-vi' WHERE id = 9001; UPDATE posts SET slug = 'c3-fr' WHERE id = 9002");
  const before = tables();
  const add = (id, kind, status, lang) =>
    w.exec(`INSERT INTO posts (id, kind, translation_group, lang, slug, status, trashed_from, published_at, author_id, title, markdown, html, created_at, updated_at)
      VALUES (${id}, '${kind}', ${id}, '${lang}', 'tag', '${status}', ${status === "trashed" ? "'published'" : "NULL"}, ${T}, 1, 'Tag', 'x', '<p>x</p>', ${T}, ${T})`);
  // by_lang allows vi `tag` at /vi/tag; off would serve it at /tag, where the router answers.
  for (const [id, kind, status, lang] of [[9003, "post", "published", "vi"], [9004, "post", "scheduled", "fr"], [9005, "page", "published", "fr"], [9006, "post", "published", "en"]]) {
    add(id, kind, status, lang);
    const withTag = tables();
    const r = await call("PUT", "multilang", "off");
    assert.equal(r.status, 409, `${lang} ${kind} ${status}: ${r.raw}`);
    assert.equal(r.json.error, "settings.multilang_slug_clash");
    assert.equal(r.json.post_id, id);
    assert.equal(stored("multilang"), '"by_lang"');
    assert.deepEqual(tables(), withTag, "nothing written");
    w.exec(`DELETE FROM posts WHERE id = ${id}`);
  }
  // A draft is no loss: off is allowed, and back.
  add(9007, "post", "draft", "vi");
  let r = await call("PUT", "multilang", "off");
  assert.equal(r.status, 204, r.raw);
  r = await call("PUT", "multilang", "by_lang");
  assert.equal(r.status, 204, r.raw);
  w.exec("DELETE FROM posts WHERE id = 9007");
  // A trashed post is no live holder either.
  add(9008, "post", "trashed", "vi");
  r = await call("PUT", "multilang", "off");
  assert.equal(r.status, 204, r.raw);
  r = await call("PUT", "multilang", "by_lang");
  assert.equal(r.status, 204, r.raw);
  w.exec("DELETE FROM posts WHERE id = 9008");
  assert.deepEqual(tables(), before);
});

test("by_lang -> off -> by_lang: every row kept and the others frozen, then rebuilt equal after edits, site_languages kept", async () => {
  w.exec("UPDATE posts SET slug = 'c1-vi' WHERE id = 9001; UPDATE posts SET slug = 'c3-fr' WHERE id = 9002");
  built = tables();
  const enRows = rows("SELECT * FROM listing WHERE lang = 'en' ORDER BY grp");
  const enTags = rows("SELECT * FROM tag_listing WHERE lang = 'en' ORDER BY grp, tag_id");
  const others = () => rows("SELECT * FROM listing WHERE lang <> 'en' ORDER BY grp, lang") + rows("SELECT * FROM tag_listing WHERE lang <> 'en' ORDER BY grp, lang, tag_id");
  const othersBuilt = others();

  // Less left than the bound of en's fallbacks from the counters (about 6,000 here): the guard counts them.
  leave(3_000);
  const off = await logged(() => call("PUT", "multilang", "off"), /d1\.batch put_setting/);
  assert.equal(off.out.status, 204, off.out.raw);
  const offCost = assertEstimate(off.log, "multilang off, 600 posts");
  assert.match(off.log, /lang_budget allowed[^\n]* fallback=read:en:Fallbacks \{ rows: 1,/);
  assert.equal(others(), othersBuilt, "nothing dropped: vi and fr frozen");
  // The one group with no en post (vi-only post 9001) gets its fallback row in en, and its tag rows.
  assert.deepEqual(w.query("SELECT grp, post_id, native FROM listing WHERE lang = 'en' AND native = 0"), [{ grp: 9001, post_id: 9001, native: 0 }]);
  assert.ok(offCost.written <= 30, `the setting, the version, two frozen marks, their runs, the run's start, en's one fallback row with its tag rows and counters, its mark: ${off.log}`);
  assert.deepEqual(w.query("SELECT grp FROM listing_dirty"), [{ grp: 0 }], "the dirty set starts empty, with its run");
  assert.deepEqual(w.query("SELECT lang FROM listing_frozen ORDER BY lang"), [{ lang: "fr" }, { lang: "vi" }]);
  assert.equal(rows("SELECT * FROM listing WHERE lang = 'en' AND native = 1 ORDER BY grp"), enRows);
  assert.equal(rows("SELECT * FROM tag_listing WHERE lang = 'en' AND native = 1 ORDER BY grp, tag_id"), enTags);
  assert.equal(stored("site_languages"), LANGS);
  assert.equal((await call("GET", "")).json.settings.multilang, "off");

  // While off the list is only kept: editing it changes no listing row.
  const before = tables();
  const edit = await logged(() => call("PUT", "site_languages", ["en", "de"]), /d1\.batch put_setting/);
  assert.equal(edit.out.status, 204, edit.out.raw);
  assert.ok(saveCost(edit.log).written <= 3, `only the setting: ${edit.log}`);
  assert.deepEqual(tables(), before);
  // Waited for its log line: a late one would be read as the flip's save below.
  assert.equal((await logged(() => call("PUT", "site_languages", JSON.parse(LANGS)), /d1\.batch put_setting/)).out.status, 204);

  // Writes while off reach en only; the frozen rows stay as they were.
  const frozenRows = () => rows("SELECT * FROM listing WHERE lang <> 'en' ORDER BY grp, lang") + rows("SELECT * FROM tag_listing WHERE lang <> 'en' ORDER BY grp, lang, tag_id") + rows("SELECT * FROM listing_counts WHERE lang <> 'en' ORDER BY kind, lang, key_id");
  const frozen = frozenRows();
  w.exec(`UPDATE posts SET published_at = ${T} WHERE id IN (11, 12); UPDATE posts SET status = 'trashed', trashed_from = 'published' WHERE id = 21;
    DELETE FROM post_tags WHERE post_id = 31; INSERT OR IGNORE INTO post_tags VALUES (32, 5), (32, 6);`);
  assert.equal(frozenRows(), frozen, "no trigger maintains frozen rows");
  assert.notDeepEqual(tables(), built);

  leave(3_000);
  const on = await logged(() => call("PUT", "multilang", "by_lang"), /d1\.batch put_setting/);
  assert.equal(on.out.status, 204, on.out.raw);
  const onCost = assertEstimate(on.log, "multilang on after 6 edits");
  // A fresh build of the edited site: the tables emptied, then the same list saved with other
  // spacing, so the settings trigger builds every language from nothing (none has a home row).
  const diffed = tables();
  w.exec(`DELETE FROM tag_listing; DELETE FROM listing; DELETE FROM listing_counts;
    UPDATE settings SET value_json = '["en", "vi", "fr"]' WHERE key = 'site_languages';
    UPDATE settings SET value_json = '${LANGS}' WHERE key = 'site_languages';`);
  assert.equal(w.query("SELECT COUNT(*) AS n FROM listing_frozen")[0].n, 0);
  built = tables();
  assert.deepEqual(diffed, built, "the diff equals a fresh build");
  assert.equal(stored("site_languages"), LANGS);
  console.log(`multilang off: ${offCost.written} rows written, ${offCost.read} read; by_lang: ${onCost.written} written, ${onCost.read} read`);
  assert.ok(offCost.written > 0 && onCost.written > 0);
});

test("the reader follows: off serves the main language only", async () => {
  leave(25_000);
  assert.equal((await logged(() => call("PUT", "multilang", "off"), /d1\.batch put_setting/)).out.status, 204);
  const vi = await fetch(`${w.url}/vi/`, { redirect: "manual" });
  assert.notEqual(vi.status, 200, "vi is not a home while off");
  assert.equal((await fetch(`${w.url}/`)).status, 200);
  // Nothing reads frozen rows: corrupt them, and every reader output stays the same. Each
  // settings save bumps the content version, so both rounds render afresh.
  const PATHS = ["/", "/page/2", "/tag/g1", "/tag", "/series/sr", "/series", "/author/olga", "/search?q=post", "/feed.xml", "/rss.xml", "/feed.json", "/sitemap.xml", "/llms.txt"];
  const outputs = async () => {
    assert.equal((await call("PUT", "site_footer", `v${Math.random()}`)).status, 204);
    const out = [];
    for (const p of PATHS) {
      const r = await fetch(`${w.url}${p}`, { redirect: "manual" });
      out.push(`${p} ${r.status} ${(await r.text()).replace(/v0\.[0-9]+/g, "")}`);
    }
    return out;
  };
  const clean = await outputs();
  // Hand edits: the dirty set is emptied too (its run row with it), so turning on cannot
  // trust it and rebuilds the frozen languages whole.
  w.exec(`UPDATE listing SET published_at = 0, post_id = 2 WHERE lang <> 'en';
    UPDATE tag_listing SET published_at = 0 WHERE lang <> 'en';
    UPDATE listing_counts SET entries = entries + 50, native = native + 50 WHERE lang <> 'en';
    DELETE FROM listing_dirty;`);
  const dirty = await outputs();
  for (let i = 0; i < PATHS.length; i++) assert.equal(dirty[i], clean[i], PATHS[i]);
  assert.equal((await call("DELETE", "multilang")).status, 204, "deleting while off is no change");
  assert.equal(stored("multilang"), undefined);
  assert.equal(w.query("SELECT COUNT(*) AS n FROM listing_frozen")[0].n, 2, "no row reads as off: still frozen");
  assert.equal((await logged(() => call("PUT", "multilang", "by_lang"), /d1\.batch put_setting/)).out.status, 204);
  assert.deepEqual(tables(), built, "the corrupted frozen rows are rebuilt right");
});

test("turning on again costs what changed while off: the estimate holds D1's rows written and read after 0 edits and after edits to 10% of the posts", async () => {
  assert.equal((await logged(() => call("PUT", "multilang", "by_lang"), /d1\.batch put_setting/)).out.status, 204);
  built = tables();
  const flip = async (value, what) => {
    // Under the bounds of turning on and of en's fallbacks: the guard reads the diff and counts them.
    leave(3_000);
    const r = await logged(() => call("PUT", "multilang", value), /d1\.batch put_setting/);
    assert.equal(r.out.status, 204, r.out.raw);
    return assertEstimate(r.log, what);
  };
  await flip("off", "multilang off again");
  const none = await flip("by_lang", "multilang on after 0 edits");
  assert.ok(none.written <= 40, `the setting, the version, two marks, their runs, the run's start, the fallback rows of en (post 9001's group, and group 11's since post 21 went) deleted with their tag rows and counters, the mark: ${none.written}`);
  // No edit, nothing read but the settings and the set: a full rebuild reads about 20,000.
  assert.ok(none.read < 1_000, `turning on after no edit reads ${none.read} rows`);
  assert.deepEqual(tables(), built, "nothing to change");

  // 60 edits (10% of 600 posts): 15 titles (no listing row), 15 posts' tags swapped, 15 new
  // posts in new groups (5 in vi), 15 posts trashed (en or vi: a group keeps its other post).
  await flip("off", "multilang off before 60 edits");
  w.exec(`UPDATE posts SET title = title || ' (edited)' WHERE id BETWEEN 101 AND 115;
    DELETE FROM post_tags WHERE post_id BETWEEN 201 AND 215;
    INSERT OR IGNORE INTO post_tags SELECT id, (id * 3) % 20 + 1 FROM posts WHERE id BETWEEN 201 AND 215;
    WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < 15)
      INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
      SELECT 9100 + i, 'post', 9100 + i, CASE WHEN i % 3 = 0 THEN 'vi' ELSE 'en' END, 'n' || i, 'published', ${T} + i, 1, 'New', 'Words.', '<p>Words.</p>', ${T}, ${T} FROM s;
    INSERT OR IGNORE INTO post_tags SELECT id, id % 20 + 1 FROM posts WHERE id BETWEEN 9101 AND 9115;
    UPDATE posts SET status = 'trashed', trashed_from = 'published' WHERE id BETWEEN 301 AND 315;`);
  const sixty = await flip("by_lang", "multilang on after 60 edits");
  assert.ok(sixty.read < 10_000, `60 edits read ${sixty.read} rows, not the whole languages`);
  assert.equal(w.query("SELECT COUNT(*) AS n FROM listing_dirty")[0].n, 0, "the set is emptied");
  const diffed = tables();
  // The same edits on a fresh build: equal.
  w.exec(`DELETE FROM tag_listing; DELETE FROM listing; DELETE FROM listing_counts;
    UPDATE settings SET value_json = '["en", "vi", "fr"]' WHERE key = 'site_languages';
    UPDATE settings SET value_json = '${LANGS}' WHERE key = 'site_languages';`);
  assert.deepEqual(diffed, tables(), "the diff equals a fresh build");
});

test("a lost dirty set: when the bound of turning on fits what is left, the diff is not read: the bound is reserved, then settled to the real rows", async () => {
  assert.equal((await logged(() => call("PUT", "multilang", "off"), /d1\.batch put_setting/)).out.status, 204);
  w.exec("UPDATE posts SET published_at = published_at + 3 WHERE id BETWEEN 401 AND 420; DELETE FROM listing_dirty");
  leave(25_000);
  const { out, log } = await logged(() => call("PUT", "multilang", "by_lang"), /d1\.batch put_setting/);
  assert.equal(out.status, 204, out.raw);
  const line = log.match(/lang_budget allowed[^\n]* diff=(\w+) estimated_rows=(\d+)[^\n]* rows_read=(\d+)/);
  assert.ok(line, log);
  console.log(line[0]);
  const [, diff, est, guardRead] = line;
  const got = saveCost(log);
  console.log(`diff ${diff}: reserved ${est} (the bound), D1 wrote ${got.written}; the guard read ${guardRead} rows`);
  assert.equal(diff, "skipped");
  assert.ok(Number(est) > got.written, "the bound is above the real rows");
  assert.ok(Number(guardRead) < 1_000, `no diff read: ${guardRead}`);
  await new Promise((r) => setTimeout(r, 300));
  const day = w.query("SELECT day_rows FROM rate_counts WHERE key = 'write:user:1'")[0].day_rows;
  assert.ok(day < Number(est), `settled to the real rows: ${day} < ${est}`);
  // With 3,000 left the same bound does not fit, so the guard reads the diff.
  assert.equal((await logged(() => call("PUT", "multilang", "off"), /d1\.batch put_setting/)).out.status, 204);
  w.exec("DELETE FROM listing_dirty");
  leave(3_000);
  const again = await logged(() => call("PUT", "multilang", "by_lang"), /d1\.batch put_setting/);
  assert.equal(again.out.status, 204, again.out.raw);
  assert.match(again.log, /lang_budget allowed[^\n]* diff=read /);
});
