// Session-only auth writes under the /api/v1 write counter (issue #235; docs/ARCHITECTURE.md,
// Users and auth): creating a token, both steps of adding a passkey and a profile edit
// (PATCH /api/auth/me) count like any write,
// on D1 alone (no rate limit binding, as on the Free plan). A full minute is set up by stamping
// the caller's row one minute ahead, so no test sends 300 requests or depends on the clock.
import assert from "node:assert/strict";
import { createHash, pbkdf2Sync, randomBytes } from "node:crypto";
import { after, before, describe, test } from "node:test";

import { seedSample, startWorker } from "./harness.mjs";

const DAY = 86_400_000;
const T = Date.now();
const COOKIE = "__Host-plumblog_session";
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const newSession = () => Buffer.from(randomBytes(32)).toString("base64url");

const TOKENS = "/api/auth/tokens";
const REG_OPT = "/api/auth/passkey/register/options";
const REG_VERIFY = "/api/auth/passkey/register/verify";
const S = { owner: newSession(), writer: newSession(), other: newSession(), cost: newSession() };
// Each user's current password (stretched, as the browser sends it): creating a token needs it.
const PW = Object.fromEntries(Object.values(S).map((s) => [s, newSession()]));
function serverHash(pw) {
  const salt = randomBytes(16);
  const h = pbkdf2Sync(Buffer.from(pw, "base64url"), salt, 1000, 32, "sha256");
  return `p1$1000$${salt.toString("base64url")}$${h.toString("base64url")}`;
}
let w;
let origin;

before(async () => {
  w = await startWorker({ unbind: ["WRITE_LIMIT"] });
  // The sample posts first: seeding them empties the database.
  await seedSample(w);
  w.exec(`INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
      (301, 'aw-olga', 'aw-olga', 'Olga', 'owner', ${sq(serverHash(PW[S.owner]))}, NULL, ${T}, ${T}),
      (302, 'aw-will', 'aw-will', 'Will', 'writer', ${sq(serverHash(PW[S.writer]))}, NULL, ${T}, ${T}),
      (303, 'aw-ann', 'aw-ann', 'Ann', 'writer', ${sq(serverHash(PW[S.other]))}, NULL, ${T}, ${T}),
      (304, 'aw-cy', 'aw-cy', 'Cy', 'writer', ${sq(serverHash(PW[S.cost]))}, NULL, ${T}, ${T});
    INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES
      (${sq(sha256hex(S.owner))}, 301, ${T}, ${T + DAY}),
      (${sq(sha256hex(S.writer))}, 302, ${T}, ${T + DAY}),
      (${sq(sha256hex(S.other))}, 303, ${T}, ${T + DAY}),
      (${sq(sha256hex(S.cost))}, 304, ${T}, ${T + DAY});`);
  origin = JSON.parse(w.query("SELECT value_json FROM settings WHERE key = 'origin'")[0].value_json);
});
after(async () => {
  await w?.stop();
});

async function api(method, path, cookie, body) {
  const h = { origin, cookie: `${COOKIE}=${cookie}` };
  let payload;
  if (body !== undefined) {
    h["content-type"] = "application/json";
    payload = JSON.stringify(body);
  }
  const res = await fetch(w.url + path, { method, headers: h, body: payload });
  const text = await res.text();
  return { status: res.status, headers: res.headers, text, json: text.startsWith("{") ? JSON.parse(text) : null };
}

const minute = () => Math.floor(Date.now() / 60_000);
const today = () => Math.floor(Date.now() / DAY);
/** The caller's minute full (300, api::WRITE_LIMIT), stamped a minute ahead so it stays full. */
const fullMinute = (key) =>
  w.exec(`INSERT INTO rate_counts (key, minute, n, day, day_rows) VALUES (${sq(key)}, ${minute() + 1}, 300, ${today()}, 0)
    ON CONFLICT (key) DO UPDATE SET minute = excluded.minute, n = 300`);
/** The caller at today's row cap (the default 25,000), its minute long past. */
const atCap = (key) =>
  w.exec(`INSERT INTO rate_counts (key, minute, n, day, day_rows) VALUES (${sq(key)}, 0, 1, ${today()}, 25000)
    ON CONFLICT (key) DO UPDATE SET minute = 0, n = 1, day = excluded.day, day_rows = 25000`);
const clear = (key) => w.exec(`DELETE FROM rate_counts WHERE key = ${sq(key)}`);
const rowOf = (key) => w.query(`SELECT minute, n, day, day_rows FROM rate_counts WHERE key = ${sq(key)}`)[0];
const tokensOf = (user) => w.query(`SELECT COUNT(*) AS n FROM api_tokens WHERE user_id = ${user}`)[0].n;
const challengesOf = (user) => w.query(`SELECT COUNT(*) AS n FROM auth_challenges WHERE user_id = ${user}`)[0].n;
/** Waits (up to 5 s) for `pattern` in the Worker log after `mark`; fails if it never comes. */
async function logged(pattern, mark = 0) {
  for (let i = 0; i < 100 && !pattern.test(w.log().slice(mark)); i++) await new Promise((res) => setTimeout(res, 50));
  assert.match(w.log().slice(mark), pattern, "the Worker log line never came");
}
const newToken = (cookie, name) => api("POST", TOKENS, cookie, { name, scope: "read", current_password: PW[cookie] });

describe("auth writes count like /api/v1 writes", () => {
  test("a writer's session past the minute limit: token create, passkey options and verify, and a profile edit are 429 api.rate_limited, nothing written; another user still writes", async () => {
    const key = "write:user:302";
    fullMinute(key);
    try {
      const tokensBefore = tokensOf(302);
      const tok = await newToken(S.writer, "over-minute");
      assert.equal(tok.status, 429, tok.text);
      assert.deepEqual(tok.json, { error: "api.rate_limited" });
      assert.equal(tok.headers.get("retry-after"), "60");
      assert.equal(tokensOf(302), tokensBefore, "no token row");
      const challengesBefore = challengesOf(302);
      const opt = await api("POST", REG_OPT, S.writer);
      assert.equal(opt.status, 429, opt.text);
      assert.deepEqual(opt.json, { error: "api.rate_limited" });
      assert.equal(opt.headers.get("retry-after"), "60");
      assert.equal(challengesOf(302), challengesBefore, "no challenge row");
      // Counted before the body is parsed: a stolen session can't replay verify without bound.
      const ver = await api("POST", REG_VERIFY, S.writer, {});
      assert.equal(ver.status, 429, ver.text);
      assert.deepEqual(ver.json, { error: "api.rate_limited" });
      assert.equal(ver.headers.get("retry-after"), "60");
      // A profile edit is a write like any other (it skipped the counter before).
      const me = await api("PATCH", "/api/auth/me", S.writer, { display_name: "Over the minute" });
      assert.equal(me.status, 429, me.text);
      assert.deepEqual(me.json, { error: "api.rate_limited" });
      assert.equal(w.query("SELECT display_name FROM users WHERE id = 302")[0].display_name, "Will");
      assert.equal(rowOf(key).n, 300, "refusals left the count at the limit");
      // Another user's count is its own.
      assert.equal((await newToken(S.other, "other-user")).status, 201);
      assert.equal((await api("POST", REG_OPT, S.other)).status, 200);
      const edit = await api("PATCH", "/api/auth/me", S.other, { display_name: "Ann B" });
      assert.equal(edit.status, 200, edit.text);
    } finally {
      clear(key);
    }
  });

  test("the owner's session counts on its own row: full there is 429; the owner's tokens filling the user's minute don't block it", async () => {
    const user = "write:user:301";
    const session = "write:user:301:session";
    fullMinute(user);
    try {
      assert.equal((await newToken(S.owner, "owner-own-row")).status, 201, "the user's row does not block the owner's session");
      fullMinute(session);
      const tok = await newToken(S.owner, "owner-over");
      assert.equal(tok.status, 429, tok.text);
      assert.deepEqual(tok.json, { error: "api.rate_limited" });
      const opt = await api("POST", REG_OPT, S.owner);
      assert.equal(opt.status, 429, opt.text);
      const ver = await api("POST", REG_VERIFY, S.owner, {});
      assert.equal(ver.status, 429, ver.text);
    } finally {
      clear(user);
      clear(session);
    }
  });

  test("a writer at today's row cap gets 429 api.daily_write_limit on token create, yet can still revoke a token", async () => {
    const key = "write:user:303";
    const made = await newToken(S.other, "to-revoke");
    assert.equal(made.status, 201, made.text);
    atCap(key);
    try {
      const tok = await newToken(S.other, "over-day");
      assert.equal(tok.status, 429, tok.text);
      assert.equal(tok.json.error, "api.daily_write_limit");
      assert.equal(tok.json.resets_at, (today() + 1) * DAY, "the screen shows this in local time");
      // Revoking is how a user stops a runaway token that used up the day: never refused.
      const del = await api("DELETE", `${TOKENS}/${made.json.id}`, S.other);
      assert.equal(del.status, 204, del.text);
      fullMinute(key);
      // Not counted, so a repeat must write nothing (it answers like the first). The Worker log
      // can trail the reply: the first revoke's lines must be in before the mark, and the
      // second's request line after it.
      await logged(/d1\.rows revoke_token written=1/);
      const mark = w.log().length;
      const again = await api("DELETE", `${TOKENS}/${made.json.id}`, S.other);
      assert.equal(again.status, 204, again.text);
      await logged(new RegExp(`DELETE /api/auth/tokens/${made.json.id} 204`), mark);
      assert.doesNotMatch(w.log().slice(mark), /d1\.rows revoke_token/, "a revoked token is not written again");
    } finally {
      clear(key);
    }
  });

  test("an allowed token create adds D1's own rows_written to its user's day; measured", async () => {
    const key = "write:user:304";
    clear(key);
    const mark = w.log().length;
    const r = await newToken(S.cost, "cost");
    assert.equal(r.status, 201, r.text);
    // The Worker log can reach us a moment after the reply, and the day-rows statement's own
    // d1.rows line can land after the write_rows line: wait for both, or the sum misses it.
    const settled = (l) => /write_rows write:user:304 /.test(l) && /d1\.rows add_day_rows /.test(l);
    for (let i = 0; i < 40 && !settled(w.log().slice(mark)); i++) await new Promise((res) => setTimeout(res, 50));
    const log = w.log().slice(mark);
    const stmts = [...log.matchAll(/d1\.rows (\S+) written=(\d+)/g)].map((m) => [m[1], Number(m[2])]);
    const total = stmts.reduce((t, [, n]) => t + n, 0);
    const added = [...log.matchAll(/write_rows write:user:304 day=\d+ rows=(\d+)/g)].map((m) => Number(m[1]));
    assert.deepEqual(added, [total], "the rows added are D1's total for the request");
    assert.equal(rowOf(key).day_rows, total, "and the day holds exactly that");
    assert.equal(rowOf(key).n, 1, "one write counted");
    console.log(`measured rows_written: token create ${total} = ${JSON.stringify(stmts)}`);
  });
});
