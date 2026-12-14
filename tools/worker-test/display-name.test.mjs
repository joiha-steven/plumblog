// Renaming yourself (issue #898): PATCH /api/auth/me with `display_name` trims it, refuses an
// empty, too long or control-character name, needs a session (no token, no anonymous caller),
// logs `user.changed` (action display_name, never the name) and bumps the page cache, so the
// byline on a cached author page shows the new name at once.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";

const T = Date.now();
const DAY = 86_400_000;
const COOKIE = "__Host-plumblog_session";
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const SESSION = randomBytes(32).toString("base64url");
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const ORIGIN = "https://blog.test";

let w;
before(async () => {
  w = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, bio, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', '', 'owner', NULL, NULL, ${T}, ${T}),
        (2, 'mai-login', 'mai', 'Mai', '', 'writer', NULL, NULL, ${T}, ${T});
      INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
        VALUES (11, 'post', 11, 'en', 'm-one', 'published', ${T - DAY}, 2, 'Title one', 'x', '<p>x</p>', ${T}, ${T});
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha256hex(SESSION)}', 2, ${T}, ${T + DAY});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at)
        VALUES (1, 2, 'cli', '${sha256hex(TOKEN)}', 'writer', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"${ORIGIN}"', ${T});`,
  });
});
after(async () => {
  await w?.stop();
});

async function rename(body, headers = { cookie: `${COOKIE}=${SESSION}` }) {
  const res = await fetch(`${w.url}/api/auth/me`, {
    method: "PATCH",
    headers: { origin: ORIGIN, "content-type": "application/json", ...headers },
    body: JSON.stringify(body),
  });
  const text = await res.text();
  return { status: res.status, json: text.startsWith("{") ? JSON.parse(text) : null, text };
}
const stored = () => w.query("SELECT display_name FROM users WHERE id = 2")[0].display_name;
const logRows = () => w.query("SELECT actor_id, detail FROM system_log WHERE kind = 'user.changed' ORDER BY id");
const version = () => w.query("SELECT content_version AS v FROM site")[0].v;
const page = async () => (await fetch(`${w.url}/author/mai`)).text();

test("a rename is trimmed, logged without the name, and shows on a cached author page", async () => {
  assert.match(await page(), /Mai/);
  // A second read is served from the page cache: the rename must still show below.
  assert.match(await page(), /Mai/);
  const before = version();
  const r = await rename({ display_name: "  \u0110\u1ed7 Th\u1ecb Mai  " });
  assert.equal(r.status, 200, r.text);
  assert.equal(r.json.user.display_name, "\u0110\u1ed7 Th\u1ecb Mai");
  assert.equal(stored(), "\u0110\u1ed7 Th\u1ecb Mai");
  assert.ok(version() > before, "the content version moves, so cached bylines go stale");
  assert.match(await page(), /\u0110\u1ed7 Th\u1ecb Mai/);
  const rows = logRows();
  assert.equal(rows.length, 1);
  assert.equal(rows[0].actor_id, 2);
  assert.match(rows[0].detail, /display_name/);
  assert.doesNotMatch(rows[0].detail, /Mai/);
});

test("the same name again writes no log row", async () => {
  const n = logRows().length;
  const r = await rename({ display_name: stored() });
  assert.equal(r.status, 200, r.text);
  assert.equal(logRows().length, n);
});

test("empty, blank, too long and control-character names are refused and change nothing", async () => {
  const was = stored();
  for (const name of ["", "   ", "x".repeat(101), "Mai\u0007", "Mai\nMai"]) {
    const r = await rename({ display_name: name });
    assert.equal(r.status, 400, `${JSON.stringify(name)}: ${r.text}`);
    assert.equal(r.json.error, "input.invalid");
  }
  // Names that show nothing (zero-width and other format characters) or flip the text
  // direction around them (bidi overrides and isolates) would make a byline lie.
  const invisible = ["\u200b", " \u200b\u200d\ufeff ", "\u2060\u00ad", "Mai\u202e", "\u202aMai", "Mai\u2066x\u2069"];
  for (const name of invisible) {
    const r = await rename({ display_name: name });
    assert.equal(r.status, 400, `${JSON.stringify(name)}: ${r.text}`);
    assert.equal(r.json.error, "input.invalid");
  }
  assert.equal(stored(), was);
  // A joiner inside a visible name is fine (emoji sequences, some scripts need it).
  assert.equal((await rename({ display_name: "Mai \ud83d\udc69\u200d\ud83d\udcbb" })).status, 200);
  assert.equal((await rename({ display_name: was })).status, 200);
  // 100 characters (not bytes) is the limit: a 100-letter Vietnamese name is fine.
  const long = "\u1ec7".repeat(100);
  assert.equal((await rename({ display_name: long })).status, 200);
  assert.equal(stored(), long);
  assert.equal((await rename({ display_name: was })).status, 200);
});

test("only a session renames: no cookie is 401, an API token is 403", async () => {
  const was = stored();
  const anon = await rename({ display_name: "Anon" }, {});
  assert.equal(anon.status, 401, anon.text);
  assert.equal(anon.json.error, "auth.unauthenticated");
  const token = await rename({ display_name: "Token" }, { authorization: `Bearer ${TOKEN}` });
  assert.equal(token.status, 403, token.text);
  assert.equal(stored(), was);
});
