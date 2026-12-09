// A language change at 8,500 and 15,000 posts can never pass the D1 Free day's 100,000 rows
// (crates/worker/src/api/v1/lang_guard.rs): at 8,500 posts (4,250 in fr) adding or dropping fr
// is allowed and D1 bills less than the day; at 15,000 posts (6,000 in fr) adding fr would bill
// about 87,000 rows, its bound passes the day, so it is refused before any write, with nothing
// changed, and dropping fr (about 24,000 rows) is allowed. The 2,000-post case, the budgets of
// tokens and the owner's session are in lang-guard.test.mjs. Measured on this fixture, 3 tags
// per post: add 14.5 rows per post of the language, drop 3.9 (docs/decisions/
// 2026-12-09-language-change-guard.md).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { test } from "node:test";
import { d1Exec, startWorker } from "./harness.mjs";

const T = Date.now();
const DAY = 86_400_000;
const FREE_DAY = 100_000;
const SESSION = randomBytes(32).toString("base64url");
const sha = (s) => createHash("sha256").update(s).digest("hex");

/** A Worker holding `n` published posts, `fr` of them in fr and the rest in en, one group each, 3 tags each. */
async function site(n, fr) {
  const w = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(SESSION)}', 1, ${T}, ${T + DAY});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('site_languages', '["en","vi"]', ${T});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '"by_lang"', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`,
  });
  d1Exec(
    w.state,
    `WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < 50)
       INSERT INTO tags (id, slug, name) SELECT i, 'g' || i, 'G ' || i FROM s;
     INSERT INTO series (id, slug, title) VALUES (1, 'sr', 'S');
     WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < ${n})
     INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at, series_id, series_position)
     SELECT i, 'post', i, CASE WHEN i <= ${fr} THEN 'fr' ELSE 'en' END, 'c' || i, 'published', ${T - DAY} + i, 1,
            'Post ' || i, 'Words.', '<p>Words.</p>', ${T}, ${T}, CASE WHEN i % 3 = 0 THEN 1 END, i FROM s;
     INSERT OR IGNORE INTO post_tags SELECT id, id % 50 + 1 FROM posts;
     INSERT OR IGNORE INTO post_tags SELECT id, (id * 7) % 50 + 1 FROM posts;
     INSERT OR IGNORE INTO post_tags SELECT id, (id * 13) % 50 + 1 FROM posts;`,
  );
  return w;
}

async function put(w, value) {
  const res = await fetch(`${w.url}/api/v1/settings/site_languages`, {
    method: "PUT",
    headers: { origin: w.url, "content-type": "application/json", cookie: `__Host-plumblog_session=${SESSION}` },
    body: JSON.stringify({ value }),
  });
  const raw = await res.text();
  return { status: res.status, json: raw ? JSON.parse(raw) : null, raw };
}

/** Runs `fn`; returns its answer and the Worker log lines it produced, once the log has been quiet. */
async function logged(w, fn, until) {
  const quiet = async () => {
    let len = -1;
    for (let still = 0; still < 500; still += 100) {
      await new Promise((r) => setTimeout(r, 100));
      if (w.log().length !== len) [len, still] = [w.log().length, -100];
    }
  };
  await quiet();
  const start = w.log().length;
  const out = await fn();
  for (let i = 0; i < 100 && !until.test(w.log().slice(start)); i++) await new Promise((r) => setTimeout(r, 100));
  await quiet();
  return { out, log: w.log().slice(start) };
}

const bound = (log) => Number(log.match(/lang_budget (?:allowed|refused)[^\n]* estimated_rows=(\d+)/)?.[1]);
const billed = (log) => Number(log.match(/d1\.batch put_setting statements=\d+ rows_written=(\d+)/)?.[1]);
const state = (w) => ({
  setting: w.query("SELECT value_json FROM settings WHERE key = 'site_languages'")[0]?.value_json,
  listing: w.query("SELECT lang, COUNT(*) AS n FROM listing GROUP BY lang ORDER BY lang"),
});

test("8,500 posts: adding and dropping fr are allowed, D1 bills less than the day, and the bound sits above it", async () => {
  const w = await site(8_500, 4_250);
  try {
    const add = await logged(w, () => put(w, ["en", "vi", "fr"]), /put_setting/);
    assert.equal(add.out.status, 204, add.out.raw);
    const written = billed(add.log);
    console.log(`8,500 posts, add fr: bound ${bound(add.log)}, D1 billed ${written}`);
    assert.ok(written < FREE_DAY && bound(add.log) >= written && bound(add.log) < FREE_DAY);
    assert.equal(state(w).listing.find((r) => r.lang === "fr")?.n, 4_250);
    const drop = await logged(w, () => put(w, ["en", "vi"]), /put_setting/);
    assert.equal(drop.out.status, 204, drop.out.raw);
    console.log(`8,500 posts, drop fr: bound ${bound(drop.log)}, D1 billed ${billed(drop.log)}`);
    assert.ok(billed(drop.log) < FREE_DAY && bound(drop.log) >= billed(drop.log));
    assert.ok(!state(w).listing.some((r) => r.lang === "fr"));
  } finally {
    await w.stop();
  }
});

test("15,000 posts: adding fr is refused before any write with the plain 'a whole day is not enough' answer; dropping it is allowed", async () => {
  const w = await site(15_000, 6_000);
  try {
    const before = state(w);
    const add = await logged(w, () => put(w, ["en", "vi", "fr"]), /lang_budget/);
    assert.equal(add.out.status, 429, add.out.raw);
    assert.equal(add.out.json.error, "settings.languages_over_d1");
    assert.equal(add.out.json.limit_rows, FREE_DAY);
    assert.ok(add.out.json.estimated_rows > FREE_DAY, add.out.raw);
    assert.equal(add.out.json.resets_at, undefined, "no tomorrow helps: the change is over a whole day");
    assert.deepEqual(state(w), before, "nothing saved, no listing row written");
    assert.doesNotMatch(add.log, /put_setting/, "the settings save never ran");
    // The refusal reads counters and one seek of the language's posts, never the posts or listing rows.
    assert.ok(Number(add.log.match(/lang_budget refused[^\n]* rows_read=(\d+)/)?.[1]) < 8_000, add.log);
    // The refused add would have billed about 87,000 rows, under the day: the bound is coarse on purpose. Set the list by hand (no guard) so fr has its listing, then drop it through the API.
    d1Exec(w.state, "UPDATE settings SET value_json = '[\"en\",\"vi\",\"fr\"]' WHERE key = 'site_languages'");
    const drop = await logged(w, () => put(w, ["en", "vi"]), /put_setting/);
    assert.equal(drop.out.status, 204, drop.out.raw);
    console.log(`15,000 posts, drop fr: bound ${bound(drop.log)}, D1 billed ${billed(drop.log)}`);
    assert.ok(billed(drop.log) < FREE_DAY && bound(drop.log) >= billed(drop.log));
  } finally {
    await w.stop();
  }
});
