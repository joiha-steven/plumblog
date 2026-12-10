// What the reader listings of migration 0019 add to each write, as D1 bills it: `meta.rows_written`
// of every batch a write makes (the test build logs `d1.batch <what> statements=N rows_written=M`,
// crates/worker/src/d1/mod.rs), summed. Each write runs twice on the same 2,000-post site with 3
// languages: with the 0019 triggers, then with them dropped (the schema a Worker before 0019 ran on).
// Writes that change no listing (a draft's autosave, a re-save, a title edit) must cost the same.
// The caller's daily write cap is raised: both rounds together pass the default 25,000 rows.
// The table is printed; SQLite-level counts of the same writes: crates/cli/tests/listing/cost.rs.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { d1Exec, d1Query, startWorker } from "./harness.mjs";

const T = Date.now();
const DAY = 86_400_000;
const OWNER = `plb_${randomBytes(32).toString("base64url")}`;
const sha = (s) => createHash("sha256").update(s).digest("hex");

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

async function api(method, path, body) {
  const res = await fetch(`${w.url}/api/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${OWNER}`, origin: w.url, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const raw = await res.text();
  return { status: res.status, raw, json: raw ? JSON.parse(raw) : null };
}
async function ok(method, path, body, status = 200) {
  const r = await api(method, path, body);
  assert.equal(r.status, status, `${method} ${path}: ${r.raw}`);
  return r.json;
}

/** Runs `fn` and returns the rows_written summed over the batches the Worker logged meanwhile. */
async function billed(fn) {
  const start = w.log().length;
  const out = await fn();
  const find = () => [...w.log().slice(start).matchAll(/d1\.batch (\S+) statements=\d+ rows_written=(\d+)/g)];
  // wrangler forwards the Worker's log a moment after the answer.
  for (let i = 0; i < 50 && find().length === 0; i++) await new Promise((r) => setTimeout(r, 100));
  await new Promise((r) => setTimeout(r, 200));
  const lines = find();
  assert.ok(lines.length > 0, "the write logged its batch");
  return { rows: lines.reduce((n, m) => n + Number(m[2]), 0), batches: lines.map((m) => m[1]).join("+"), out };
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

/** The same writes, on a fresh post and fresh tags; returns `{ name: rows_written }`. */
async function writes(base, languages = true) {
  seed(base);
  const tags = [1, 2, 3, 4, 5, 6].map((i) => base + i);
  const out = {};
  const run = async (name, fn) => {
    const r = await billed(fn);
    out[name] = r.rows;
    return r.out;
  };
  let p = await run("create a draft, 5 tags + series", () =>
    ok("POST", "/posts", { lang: "en", slug: `d${base}`, title: "Draft", markdown: "Words.", status: "draft", tags: tags.slice(0, 5), series_id: base }, 201),
  );
  const patch = (body) => ok("PATCH", `/posts/${p.id}`, { expected_version: p.version, ...body });
  p = await run("draft autosave (title, body)", () => patch({ title: "Draft 2", markdown: "More words." }));
  p = await run("publish it (5 tags + series, own group: 3 languages)", () => patch({ status: "published", published_at: T - 1000 }));
  p = await run("re-save, nothing changed", () => patch({ title: p.title }));
  p = await run("title and body edit", () => patch({ title: "Edited", markdown: "Edited words." }));
  p = await run("re-save with one tag swapped", () => patch({ tags: [...tags.slice(0, 4), tags[5]] }));
  await run("trash", () => ok("POST", `/posts/${p.id}/trash`));
  // The admin's tag merge (PR #243): a tag on all 2,000 posts into one on every 5th.
  d1Exec(
    w.state,
    `INSERT INTO tags (id, slug, name) VALUES (${base + 90}, 'm${base}', 'M'), (${base + 91}, 'n${base}', 'N');
     INSERT INTO post_tags (post_id, tag_id) SELECT id, ${base + 90} FROM posts WHERE id > ${base} AND id <= ${base} + 2000;
     INSERT INTO post_tags (post_id, tag_id) SELECT id, ${base + 91} FROM posts WHERE id > ${base} AND id <= ${base} + 2000 AND id % 5 = 0;`,
  );
  await run("tag merge, 2,000 posts", () => ok("POST", `/tags/${base + 90}/merge`, { into: base + 91 }));
  // The language changes spend the day's D1 budget (the guard refuses a third round): the
  // measurement of 0025's indexes alone leaves them out.
  if (!languages) return out;
  await run("languages 3 -> 2", () => ok("PUT", "/settings/site_languages", { value: ["en", "vi"] }, 204));
  await run("languages 2 -> 3", () => ok("PUT", "/settings/site_languages", { value: ["en", "vi", "fr"] }, 204));
  await run("settings save, languages unchanged", () => ok("PUT", "/settings/site_languages", { value: ["en", "vi", "fr"] }, 204));
  return out;
}

test("migration 0019 adds no D1 write to a save that changes no listing", { timeout: 600_000 }, async () => {
  const withListing = await writes(100_000);
  // Migration 0025's six partial indexes (strict by_lang pages): the same writes without them.
  const names25 = ["listing_home_native", "listing_author_native", "listing_series_native", "tag_listing_native", "listing_counts_tag_native", "listing_counts_series_native"];
  d1Exec(w.state, names25.map((n) => `DROP INDEX ${n};`).join("\n"));
  const without25 = await writes(300_000, false);
  const names = d1Query(w.state, "SELECT name FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'listing\\_%' ESCAPE '\\'").map((r) => r.name);
  // 0019's 16 (0021/0022 recreate some under the same names) and 0022's 6 capture triggers.
  assert.equal(names.length, 22);
  d1Exec(w.state, names.map((n) => `DROP TRIGGER ${n};`).join("\n"));
  const without = await writes(200_000);
  console.log(`${"write (D1 rows_written, 2,000 posts, 3 languages)".padEnd(58)} ${"no 0019".padStart(8)} ${"0019".padStart(8)} ${"+0025".padStart(8)}`);
  for (const k of Object.keys(withListing)) console.log(`${k.padEnd(58)} ${String(without[k]).padStart(8)} ${String(without25[k] ?? "-").padStart(8)} ${String(withListing[k]).padStart(8)}`);
  for (const k of ["draft autosave (title, body)", "re-save, nothing changed", "title and body edit", "settings save, languages unchanged", "create a draft, 5 tags + series"]) {
    assert.equal(withListing[k], without[k], k);
  }
  // main before this change (its save deleted and re-inserted every tag link), measured the same
  // way: autosave 33, re-save 50, title edit 54. The tag-diff save makes them cheaper, never dearer.
  for (const [k, main] of [["draft autosave (title, body)", 33], ["re-save, nothing changed", 50], ["title and body edit", 54]]) {
    assert.ok(withListing[k] <= main, `${k}: ${withListing[k]} > main's ${main}`);
  }
  // PM bound for one post: languages x (1 + tags) listing rows plus a counter per row and key,
  // each billed with its index entries (listing: 3 indexes, tag rows and tag/series counters: 1).
  for (const [k, tagsOf] of [["publish it (5 tags + series, own group: 3 languages)", 5], ["trash", 5], ["re-save with one tag swapped", 1]]) {
    const extra = without25[k] - without[k];
    const bound = 3 * (4 + 2 * tagsOf) + 3 * (1 + 1 + 2 + 2 * tagsOf);
    assert.ok(extra <= bound, `${k}: +${extra} > ${bound}`);
    // 0025: an entry in each native index for the one row written in the post's own language
    // (home, author, series), and per tag one for its tag row and two for its counter row (an
    // update of an indexed row is a delete and an insert). Measured: publish +18, trash +7,
    // one tag swapped +3.
    const native = withListing[k] - without25[k];
    const nativeBound = 3 + 3 * tagsOf + 2;
    assert.ok(native <= nativeBound, `${k}: 0025 adds ${native} > ${nativeBound}`);
  }
  // Saves that change no listing stay free with the indexes too.
  // (the languages rows are not measured without 0025: they would spend the day's D1 budget)
  for (const k of ["draft autosave (title, body)", "re-save, nothing changed", "title and body edit", "create a draft, 5 tags + series"]) {
    assert.equal(withListing[k], without25[k], `${k}: 0025 adds nothing`);
  }
});
