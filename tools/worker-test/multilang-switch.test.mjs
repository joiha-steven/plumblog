// The `multilang` setting through the real Worker and local D1 (migration 0021): only "off" or
// "by_lang" is stored; by_lang -> off drops the other languages' listing rows and keeps the
// main language's (each group once), off -> by_lang builds them again equal to before, and
// the stored `site_languages` never changes. Turning off is refused while two posts listed in
// the main language share a slug (off serves them all at `/<slug>`), naming the pairs. A
// writer may not change it. Fixture: 600 posts in en+vi groups, three site languages.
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
  // post 9001 alone in vi with slug `c1`, the slug of en post 1: both are listed in en.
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
       VALUES (9001, 'post', 9001, 'vi', 'c1', 'published', ${T - DAY}, 1, 'Clash', 'Words.', '<p>Words.</p>', ${T}, ${T});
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

/** Runs `fn`; returns its answer and the Worker log lines it produced (wrangler forwards them a moment late). */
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

let built;
test("the setting reads back and only the two words are stored", async () => {
  built = tables();
  assert.deepEqual(perLang(), [{ lang: "en", n: 301 }, { lang: "fr", n: 301 }, { lang: "vi", n: 301 }]);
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
    assert.deepEqual(r.json.clashes, [[1, 9001]]);
    assert.match(log, /multilang off refused settings\.multilang_slug_clash: 1 pairs listed in en/);
  }
  assert.equal(stored("multilang"), '"by_lang"');
  assert.equal(stored("site_languages"), LANGS);
  assert.deepEqual(tables(), built, "nothing written");
});

test("by_lang -> off -> by_lang: main-language rows kept, the others dropped then rebuilt equal, site_languages kept", async () => {
  w.exec("UPDATE posts SET slug = 'c1-vi' WHERE id = 9001");
  built = tables();
  const enRows = rows("SELECT * FROM listing WHERE lang = 'en' ORDER BY grp");
  const enTags = rows("SELECT * FROM tag_listing WHERE lang = 'en' ORDER BY grp, tag_id");

  const off = await logged(() => call("PUT", "multilang", "off"), /d1\.batch put_setting/);
  assert.equal(off.out.status, 204, off.out.raw);
  const offCost = saveCost(off.log);
  assert.deepEqual(perLang(), [{ lang: "en", n: 301 }], "every group once, in en");
  assert.equal(rows("SELECT * FROM listing WHERE lang = 'en' ORDER BY grp"), enRows);
  assert.equal(rows("SELECT * FROM tag_listing WHERE lang = 'en' ORDER BY grp, tag_id"), enTags);
  assert.equal(w.query("SELECT COUNT(*) AS n FROM listing_counts WHERE lang <> 'en'")[0].n, 0);
  assert.equal(stored("site_languages"), LANGS);
  assert.equal((await call("GET", "")).json.settings.multilang, "off");

  // While off the list is only kept: editing it changes no listing row.
  const before = tables();
  const edit = await logged(() => call("PUT", "site_languages", ["en", "de"]), /d1\.batch put_setting/);
  assert.equal(edit.out.status, 204, edit.out.raw);
  assert.ok(saveCost(edit.log).written <= 3, `only the setting: ${edit.log}`);
  assert.deepEqual(tables(), before);
  assert.equal((await call("PUT", "site_languages", JSON.parse(LANGS))).status, 204);

  const on = await logged(() => call("PUT", "multilang", "by_lang"), /d1\.batch put_setting/);
  assert.equal(on.out.status, 204, on.out.raw);
  const onCost = saveCost(on.log);
  assert.deepEqual(tables(), built, "rebuilt equal to the build before the switch");
  assert.equal(stored("site_languages"), LANGS);
  console.log(`multilang off: ${offCost.written} rows written, ${offCost.read} read; by_lang: ${onCost.written} written, ${onCost.read} read`);
  assert.ok(offCost.written > 0 && onCost.written > 0);
});

test("the reader follows: off serves the main language only", async () => {
  assert.equal((await call("PUT", "multilang", "off")).status, 204);
  const vi = await fetch(`${w.url}/vi/`, { redirect: "manual" });
  assert.notEqual(vi.status, 200, "vi is not a home while off");
  assert.equal((await fetch(`${w.url}/`)).status, 200);
  assert.equal((await call("DELETE", "multilang")).status, 204, "deleting while off is no change");
  assert.equal(stored("multilang"), undefined);
  assert.deepEqual(perLang(), [{ lang: "en", n: 301 }], "no row reads as off");
  assert.equal((await call("PUT", "multilang", "by_lang")).status, 204);
  assert.deepEqual(tables(), built);
});
