// Migration 0028 (issue #332): while multilang is "by_lang" no listing row stands in for a missing
// translation (`native = 0`), so a publish writes only the rows of the post's own language. D1's
// `meta.rows_written` of each write, summed over the batches the Worker logs (as in
// listing-cost.test.mjs), on the same 2,000-post, 3-language site: first with 0028's triggers,
// then with the bodies from before it put back (0019's posts insert, 0021's posts delete and
// update, 0022's settings triggers), on fresh posts. The table is printed.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { after, before, test } from "node:test";
import { d1Exec, d1Query, startWorker } from "./harness.mjs";

const T = Date.now();
const DAY = 86_400_000;
const OWNER = `plb_${randomBytes(32).toString("base64url")}`;
const sha = (s) => createHash("sha256").update(s).digest("hex");
const migration = (name) => readFileSync(new URL(`../../migrations/${name}`, import.meta.url), "utf8");

let w;
before(async () => {
  w = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (1, 1, 'boss', '${sha(OWNER)}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T}), ('site_languages', '["en","vi","fr"]', ${T}),
        ('write_daily_rows', '1000000', ${T});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '"by_lang"', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`,
  });
});
after(async () => {
  await w?.stop();
});

async function ok(method, path, body, status = 200) {
  const res = await fetch(`${w.url}/api/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${OWNER}`, origin: w.url, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const raw = await res.text();
  assert.equal(res.status, status, `${method} ${path}: ${raw}`);
  return raw ? JSON.parse(raw) : null;
}

/** Runs `fn`; the rows_written summed over the batches the Worker logged meanwhile. */
async function billed(fn) {
  const start = w.log().length;
  const out = await fn();
  const find = () => [...w.log().slice(start).matchAll(/d1\.batch (\S+) statements=\d+ rows_written=(\d+)/g)];
  // wrangler forwards the Worker's log a moment after the answer.
  for (let i = 0; i < 50 && find().length === 0; i++) await new Promise((r) => setTimeout(r, 100));
  await new Promise((r) => setTimeout(r, 200));
  const lines = find();
  assert.ok(lines.length > 0, "the write logged its batch");
  // Each batch line names its statements' rows (`parts=`), printed for the PR's breakdown.
  const parts = [...w.log().slice(start).matchAll(/d1\.batch \S+ statements=\d+ rows_written=\d+ parts=(\S+)/g)].map((m) => m[1]);
  return { rows: lines.reduce((n, m) => n + Number(m[2]), 0), out, parts };
}

/** 2,000 published posts in groups of two (en, vi), 3 tags each of 50, every 3rd in a series. */
function seed(base) {
  d1Exec(
    w.state,
    `WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < 50)
       INSERT INTO tags (id, slug, name) SELECT ${base} + i, 'g${base}-' || i, 'G ' || i FROM s;
     INSERT INTO series (id, slug, title) VALUES (${base}, 'sr${base}', 'S');
     WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < 2000)
     INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at, series_id, series_position)
     SELECT ${base} + i, 'post', ${base} + (i + 1) / 2, CASE WHEN i % 2 = 0 THEN 'vi' ELSE 'en' END, 'c${base}-' || i, 'published', ${T - DAY} + i, 1,
            'Post ' || i, 'Words.', '<p>Words.</p>', ${T}, ${T}, CASE WHEN i % 3 = 0 THEN ${base} END, i FROM s;
     INSERT OR IGNORE INTO post_tags (post_id, tag_id) SELECT id, ${base} + id % 50 + 1 FROM posts WHERE id > ${base} AND id <= ${base} + 2000;
     INSERT OR IGNORE INTO post_tags (post_id, tag_id) SELECT id, ${base} + (id * 7) % 50 + 1 FROM posts WHERE id > ${base} AND id <= ${base} + 2000;
     INSERT OR IGNORE INTO post_tags (post_id, tag_id) SELECT id, ${base} + (id * 13) % 50 + 1 FROM posts WHERE id > ${base} AND id <= ${base} + 2000;`,
  );
}

/** A post with 5 tags and a series, alone in its group, published, then trashed: rows each. */
async function writes(base) {
  seed(base);
  const tags = [1, 2, 3, 4, 5].map((i) => base + i);
  const out = {};
  let p = await ok("POST", "/posts", { lang: "en", slug: `d${base}`, title: "Draft", markdown: "Words.", status: "draft", tags, series_id: base }, 201);
  const patch = (body) => ok("PATCH", `/posts/${p.id}`, { expected_version: p.version, ...body });
  const counters = () => d1Query(w.state, "SELECT kind, lang, key_id, entries, native FROM listing_counts ORDER BY 1, 2, 3");
  const c0 = counters();
  let r = await billed(() => patch({ status: "published", published_at: T - 1000 }));
  out["publish, 5 tags + series"] = r.rows;
  console.log(`publish batches (base ${base}): ${r.parts.join(" ")}`);
  // Per language: the post's listing and tag rows, and the counter rows the publish moved.
  const c1 = counters();
  const key = (c) => `${c.kind}/${c.lang}/${c.key_id}`;
  const was = new Map(c0.map((c) => [key(c), `${c.entries}/${c.native}`]));
  const moved = c1.filter((c) => was.get(key(c)) !== `${c.entries}/${c.native}`);
  const perLang = {};
  for (const lang of ["en", "vi", "fr"]) {
    perLang[lang] = {
      listing: d1Query(w.state, `SELECT COUNT(*) AS n FROM listing WHERE post_id = ${p.id} AND lang = '${lang}'`)[0].n,
      tag_listing: d1Query(w.state, `SELECT COUNT(*) AS n FROM tag_listing WHERE post_id = ${p.id} AND lang = '${lang}'`)[0].n,
      counters: moved.filter((c) => c.lang === lang).map(key),
    };
  }
  console.log(`publish rows per language (base ${base}): ${JSON.stringify(perLang)}`);
  out.perLang = perLang;
  p = r.out;
  // A vi translation of it: its group now has a post in vi too.
  r = await billed(() =>
    ok("POST", "/posts", { lang: "vi", slug: `v${base}`, title: "Translation", markdown: "Words.", status: "published", published_at: T - 900, tags, series_id: base, translation_of: p.id }, 201),
  );
  out["publish its vi translation, 5 tags + series"] = r.rows;
  r = await billed(() => ok("POST", `/posts/${p.id}/trash`));
  out["trash the en post"] = r.rows;
  return out;
}

const fallbacks = () =>
  d1Query(w.state, "SELECT (SELECT COUNT(*) FROM listing WHERE native = 0) + (SELECT COUNT(*) FROM tag_listing WHERE native = 0) AS n")[0].n;

/** The triggers as they were before 0028: 0019's posts insert, 0021's posts delete and update, 0022's settings triggers. */
function triggersBefore0028() {
  const pick = (file, name) => {
    const sql = migration(file);
    const at = sql.indexOf(`CREATE TRIGGER IF NOT EXISTS ${name} `);
    assert.ok(at >= 0, `${name} in ${file}`);
    return sql.slice(at, sql.indexOf("\nEND;", at) + 5);
  };
  const old = [
    ["0019_listing.sql", "listing_post_insert"],
    ["0021_multilang.sql", "listing_post_delete"],
    ["0021_multilang.sql", "listing_post_update"],
    ["0022_multilang_dirty.sql", "listing_langs_insert"],
    ["0022_multilang_dirty.sql", "listing_langs_update"],
    ["0022_multilang_dirty.sql", "listing_langs_delete"],
  ];
  d1Exec(w.state, old.map(([f, n]) => `DROP TRIGGER ${n};\n${pick(f, n)}`).join("\n"));
}

test("by_lang writes no fallback row: a publish's D1 rows before and after 0028", { timeout: 600_000 }, async () => {
  assert.equal(fallbacks(), 0, "a by_lang site holds no fallback row");
  const now = await writes(100_000);
  // 0028: an en post alone in its group gets no row and moves no counter in vi or fr.
  for (const lang of ["vi", "fr"]) {
    assert.deepEqual(now.perLang[lang], { listing: 0, tag_listing: 0, counters: [] }, lang);
  }
  delete now.perLang;
  assert.equal(fallbacks(), 0, "the writes left no fallback row");
  triggersBefore0028();
  const was = await writes(200_000);
  delete was.perLang;
  assert.ok(fallbacks() > 0, "the old triggers wrote fallback rows: the round measured them");
  console.log(`${"write (D1 rows_written, 2,000 posts, 3 languages, by_lang)".padEnd(62)} ${"before".padStart(8)} ${"0028".padStart(8)}`);
  for (const k of Object.keys(now)) console.log(`${k.padEnd(62)} ${String(was[k]).padStart(8)} ${String(now[k]).padStart(8)}`);
  // A post alone in its group: before, a row in each of the 3 languages (2 fallbacks) with its 5
  // tag rows and their counters; now its own language's only. At the least the 2 fallback rows
  // and their 10 tag rows are no longer written (measured: 120 -> 68).
  const k = "publish, 5 tags + series";
  assert.ok(now[k] <= was[k] - 12, `${k}: ${now[k]} is not 12 under ${was[k]}`);
  for (const k of Object.keys(now)) assert.ok(now[k] <= was[k], `${k}: ${now[k]} > ${was[k]} before`);
});
