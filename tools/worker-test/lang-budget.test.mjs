// A change of site languages is held to the day's D1 writes before anything is written
// (crates/worker/src/api/v1/lang_budget.rs): its listing rebuild (migration 0019's settings
// triggers) is estimated from the listing counters, then refused when it passes what the
// caller's daily budget has left (a token) or what D1's Free day has left (everyone, the
// owner's session included). A refusal must leave settings and listings as they were and cost
// only small reads; an allowed change must build or drop the listing, and the estimate must
// stay close to what D1 billed. Fixture: tools/worker-test/listing-cost.test.mjs's 2,000 posts, in en and fr.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { d1Exec, startWorker } from "./harness.mjs";

const T = Date.now();
const DAY = 86_400_000;
const TODAY = Math.floor(T / DAY);
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const SESSION = randomBytes(32).toString("base64url");
const COOKIE = "__Host-plumblog_session";
const sha = (s) => createHash("sha256").update(s).digest("hex");
const TOKEN_KEY = "write:user:1";
const CAP = 25_000; // the default `write_daily_rows`

let w;
before(async () => {
  w = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (1, 1, 'agent', '${sha(TOKEN)}', 'owner', ${T}, NULL, NULL);
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(SESSION)}', 1, ${T}, ${T + DAY});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('site_languages', '["en","vi","fr"]', ${T}),
        ('write_daily_rows', '${CAP}', ${T});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '"by_lang"', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`,
  });
  // 2,000 published posts in groups of two (en, fr), 3 tags each of 50, every 3rd in a series.
  // fr has posts of its own: by_lang keeps no fallback row (migration 0028), so a language with
  // none would cost nothing to add or drop.
  d1Exec(
    w.state,
    `WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < 50)
       INSERT INTO tags (id, slug, name) SELECT i, 'g' || i, 'G ' || i FROM s;
     INSERT INTO series (id, slug, title) VALUES (1, 'sr', 'S');
     WITH RECURSIVE s(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM s WHERE i < 2000)
     INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at, series_id, series_position)
     SELECT i, 'post', (i + 1) / 2, CASE WHEN i % 2 = 0 THEN 'fr' ELSE 'en' END, 'c' || i, 'published', ${T - DAY} + i, 1,
            'Post ' || i, 'Words.', '<p>Words.</p>', ${T}, ${T}, CASE WHEN i % 3 = 0 THEN 1 END, i FROM s;
     INSERT OR IGNORE INTO post_tags SELECT id, id % 50 + 1 FROM posts;
     INSERT OR IGNORE INTO post_tags SELECT id, (id * 7) % 50 + 1 FROM posts;
     INSERT OR IGNORE INTO post_tags SELECT id, (id * 13) % 50 + 1 FROM posts;`,
  );
});
after(async () => {
  await w?.stop();
});

async function put(as, value, key = "site_languages") {
  const headers = { origin: w.url, "content-type": "application/json" };
  if (as === "token") headers.authorization = `Bearer ${TOKEN}`;
  else headers.cookie = `${COOKIE}=${SESSION}`;
  const res = await fetch(`${w.url}/api/v1/settings/${key}`, { method: "PUT", headers, body: JSON.stringify({ value }) });
  const raw = await res.text();
  return { status: res.status, retryAfter: res.headers.get("retry-after"), json: raw ? JSON.parse(raw) : null, raw };
}

/** Waits until the Worker log stops growing for `quietMs` (wrangler forwards lines late). */
async function settled(quietMs = 500) {
  let len = -1;
  for (let still = 0; still < quietMs; still += 100) {
    await new Promise((r) => setTimeout(r, 100));
    if (w.log().length !== len) [len, still] = [w.log().length, -100];
  }
}

/**
 * Runs `fn`; returns its answer and the Worker log lines it produced. The log is settled first, so
 * a late line of an earlier request cannot land in this slice (it once made the next save's
 * `saveRows` read 2 instead of its own rows), and again at the end so this request's own lines are all in.
 */
async function logged(fn, until) {
  await settled();
  const start = w.log().length;
  const out = await fn();
  for (let i = 0; i < 50 && !until.test(w.log().slice(start)); i++) await new Promise((r) => setTimeout(r, 100));
  await settled();
  return { out, log: w.log().slice(start) };
}

/** The budget line of a request: `lang_budget <allowed|refused> ... estimated_rows=N estimated_reads=E ... rows_read=R`. */
function budgetLine(log) {
  const m = log.match(/lang_budget (allowed|refused)[^\n]* estimated_rows=(\d+) estimated_reads=(\d+)[^\n]* rows_read=(\d+)/);
  assert.ok(m, `a lang_budget line in:\n${log}`);
  console.log(`lang_budget ${m[1]}: estimated_rows=${m[2]} estimated_reads=${m[3]} rows_read=${m[4]}`);
  return { verdict: m[1], estimated: Number(m[2]), reads: Number(m[3]), read: Number(m[4]) };
}

/** Rows read by the settings save itself (the listing rebuild runs inside it). */
function saveReads(log) {
  const m = log.match(/d1\.batch put_setting statements=\d+ [^\n]* rows_read=(\d+)/);
  assert.ok(m, `a put_setting batch in:\n${log}`);
  return Number(m[1]);
}

/** Rows written by the settings save itself (the trigger work happens inside it). */
function saveRows(log) {
  const lines = log.match(/d1\.batch put_setting statements=\d+ rows_written=\d+/g) ?? [];
  assert.equal(lines.length, 1, `exactly one put_setting batch (this request's) in:\n${log}`);
  const m = lines[0].match(/rows_written=(\d+)/);
  return Number(m[1]);
}

/** Everything a language change could touch. */
function state() {
  return {
    setting: w.query("SELECT value_json FROM settings WHERE key = 'site_languages'")[0]?.value_json,
    listing: w.query("SELECT lang, COUNT(*) AS n FROM listing GROUP BY lang ORDER BY lang"),
    tagListing: w.query("SELECT lang, COUNT(*) AS n FROM tag_listing GROUP BY lang ORDER BY lang"),
    counters: w.query("SELECT lang, COUNT(*) AS n, SUM(entries) AS e FROM listing_counts GROUP BY lang ORDER BY lang"),
  };
}

const setDay = (key, rows) =>
  w.exec(`INSERT INTO rate_counts (key, minute, n, day, day_rows) VALUES ('${key}', 0, 1, ${TODAY}, ${rows})
    ON CONFLICT (key) DO UPDATE SET day = ${TODAY}, day_rows = ${rows}`);
const dayRows = (key) => w.query(`SELECT day_rows FROM rate_counts WHERE key = '${key}'`)[0]?.day_rows;
const refusals = (code) => w.query(`SELECT detail FROM system_log WHERE kind = 'api.limit_refused' AND error_code = '${code}'`);

function assertWithin(estimated, billed, what) {
  const off = Math.abs(estimated - billed) / billed;
  console.log(`${what}: estimated ${estimated}, D1 billed ${billed} (${(off * 100).toFixed(1)}% off)`);
  assert.ok(off <= 0.1, `${what}: estimate ${estimated} vs billed ${billed}`);
}

test("a token whose day has too little left is refused before any write: settings and listings unchanged, only small reads, logged with the numbers", async () => {
  // Left: 2,000 rows, past the request's own 40-row reservation; dropping fr writes about 4,000.
  setDay(TOKEN_KEY, CAP - 2_000);
  const before = state();
  const { out, log } = await logged(() => put("token", ["en", "vi"]), /lang_budget/);
  assert.equal(out.status, 429, out.raw);
  assert.equal(out.json.error, "settings.languages_over_budget");
  assert.equal(out.json.limit_rows, CAP);
  assert.ok(out.json.left_rows <= 2_000 - 40 && out.json.left_rows > 1_900, out.raw);
  assert.ok(out.json.estimated_rows > 3_000, out.raw);
  assert.equal(out.json.resets_at, (TODAY + 1) * DAY);
  assert.ok(Number(out.retryAfter) > 0, "Retry-After until 00:00 UTC");
  assert.deepEqual(state(), before, "nothing saved, no listing row touched");
  assert.doesNotMatch(log, /put_setting/, "the settings save never ran");
  const line = budgetLine(log);
  assert.equal(line.verdict, "refused");
  // The counters of two languages (~50 tags each), a few settings and the write counters (144 when
  // measured), against the ~1,000 listing and ~3,000 tag rows the change would touch.
  assert.ok(line.read < 300, `rows read ${line.read}`);
  assert.ok(dayRows(TOKEN_KEY) < CAP - 2_000 + 100, "the estimate was not reserved");
  const [entry] = refusals("settings.languages_over_budget");
  assert.ok(entry, "a system log entry");
  for (const f of ["estimated_rows", "limit_rows", "left_rows", "removed"]) assert.match(entry.detail, new RegExp(f), entry.detail);
});

test("the same token under its budget drops the language; the estimate is within 10% of what D1 billed, and its day counts the real rows", async () => {
  setDay(TOKEN_KEY, 0);
  const { out, log } = await logged(() => put("token", ["en", "vi"]), /put_setting/);
  assert.equal(out.status, 204, out.raw);
  const after = state();
  assert.equal(after.setting, '["en","vi"]');
  assert.ok(!after.listing.some((r) => r.lang === "fr") && !after.counters.some((r) => r.lang === "fr"), "fr dropped");
  const billed = saveRows(log);
  assertWithin(budgetLine(log).estimated, billed, "drop a language, 2,000 posts");
  // Settled after the answer: the request's rows replace its reservations.
  await new Promise((r) => setTimeout(r, 300));
  assert.ok(dayRows(TOKEN_KEY) >= billed, `day_rows ${dayRows(TOKEN_KEY)} >= ${billed}`);
});

test("the owner's session is held to D1's day too: refused when the counters saw it nearly spent, unchanged after", async () => {
  // Another caller spent most of the Free day; adding fr writes about 14,500.
  setDay("write:user:999", 100_000 - 3_000);
  const before = state();
  const { out, log } = await logged(() => put("session", ["en", "vi", "fr"]), /lang_budget/);
  assert.equal(out.status, 429, out.raw);
  assert.equal(out.json.error, "settings.languages_over_d1");
  assert.equal(out.json.limit_rows, 100_000);
  assert.ok(out.json.left_rows <= 3_000, out.raw);
  assert.equal(out.json.resets_at, (TODAY + 1) * DAY, "fits in a whole day: tomorrow helps");
  assert.deepEqual(state(), before);
  assert.doesNotMatch(log, /put_setting/);
  // The counters, plus one `posts_home` index entry per published post of fr (1,000), the
  // language being added: since 0028 those are its rows, so the estimate counts them.
  assert.ok(budgetLine(log).read < 1_300);
  assert.equal(refusals("settings.languages_over_d1").length, 1, "one system log entry");
});

test("a save that keeps the same languages is never held, even with D1's day nearly spent", async () => {
  setDay("write:user:999", 100_000 - 10);
  // vi is listed already, so making it the default changes no listing.
  const { out, log } = await logged(() => put("session", "vi", "site_lang"), /put_setting/);
  assert.equal(out.status, 204, out.raw);
  assert.doesNotMatch(log, /lang_budget/, "no estimate needed");
  // Waited for its log line too: a line arriving late would be read as the next test's save.
  assert.equal((await logged(() => put("session", "en", "site_lang"), /put_setting/)).out.status, 204);
});

test("with D1's day free the owner's session adds the language: its listing is built, the estimate within 10%", async () => {
  setDay("write:user:999", 0);
  const { out, log } = await logged(() => put("session", ["en", "vi", "fr"]), /put_setting/);
  assert.equal(out.status, 204, out.raw);
  const fr = (rows) => rows.find((r) => r.lang === "fr");
  const after = state();
  assert.equal(fr(after.listing)?.n, 1_000, "one row per translation group");
  assert.equal(fr(after.tagListing)?.n, after.tagListing.find((r) => r.lang === "en").n);
  assert.ok(fr(after.counters), "its counters");
  const line = budgetLine(log);
  assertWithin(line.estimated, saveRows(log), "add a language, 2,000 posts");
  const read = saveReads(log);
  const off = Math.abs(line.reads - read) / read;
  console.log(`add a language, 2,000 posts: estimated ${line.reads} reads, D1 read ${read} (${(off * 100).toFixed(1)}% off)`);
  assert.ok(off <= 0.15, `read estimate ${line.reads} vs ${read}`);
});

test("over MCP the token is refused the same way", async () => {
  setDay(TOKEN_KEY, CAP - 2_000);
  const before = state();
  const res = await fetch(`${w.url}/mcp`, {
    method: "POST",
    headers: { authorization: `Bearer ${TOKEN}`, "content-type": "application/json", accept: "application/json, text/event-stream" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "setting_put", arguments: { key: "site_languages", value: ["en"] } } }),
  });
  const out = await res.json();
  assert.equal(out.result.isError, true, JSON.stringify(out));
  assert.equal(out.result.structuredContent.error, "settings.languages_over_budget");
  assert.ok(out.result.structuredContent.estimated_rows > 2_000);
  assert.deepEqual(state(), before);
});
