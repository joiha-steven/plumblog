// Two-step sign-in over HTTP (docs/decisions/2026-12-14-two-step-sign-in.md): setup, turning
// on, the code step of a password sign-in, replay, wrong codes, expiry, recovery codes, turning
// off, lockout, API tokens and passkeys. Node plays the authenticator app: RFC 6238 codes from
// the base32 secret the setup returns. A user's codes are taken from the steps `s` and `s + 1`
// (`s` when turned on), so one step boundary during a test is tolerated.
import assert from "node:assert/strict";
import { createHash, createHmac, generateKeyPairSync, pbkdf2, pbkdf2Sync, randomBytes, sign } from "node:crypto";
import { after, before, test } from "node:test";
import { promisify } from "node:util";

import { startWorker } from "./harness.mjs";

const T = Date.now();
const DAY = 86_400_000;
const ITER = 600000; // crates/auth STRETCH_ITERATIONS
const SITE = "site-2fa";
const COOKIE = "__Host-plumblog_session";
const sha256 = (b) => createHash("sha256").update(b).digest();
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const b64u = (buf) => Buffer.from(buf).toString("base64url");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const tok = () => b64u(randomBytes(32));
const stretch = (login, password) =>
  promisify(pbkdf2)(password, `plumblog:${SITE}:${login.toLowerCase()}`, ITER, 32, "sha256").then(b64u);
function serverHash(stretched) {
  const salt = randomBytes(16);
  const h = pbkdf2Sync(Buffer.from(stretched, "base64url"), salt, 1000, 32, "sha256");
  return `p1$1000$${b64u(salt)}$${b64u(h)}`;
}

// --- RFC 6238 in the test ------------------------------------------------------------------
function unbase32(s) {
  const A = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
  let bits = 0, buf = 0;
  const out = [];
  for (const c of s) {
    buf = (buf << 5) | A.indexOf(c);
    bits += 5;
    if (bits >= 8) {
      bits -= 8;
      out.push((buf >> bits) & 255);
    }
  }
  return Buffer.from(out);
}
const stepNow = () => Math.floor(Date.now() / 30000);
function totp(secret, step) {
  const counter = Buffer.alloc(8);
  counter.writeBigUInt64BE(BigInt(step));
  const mac = createHmac("sha1", unbase32(secret)).update(counter).digest();
  const o = mac[19] & 15;
  return String((mac.readUInt32BE(o) & 0x7fffffff) % 1_000_000).padStart(6, "0");
}
/** A 6-digit code no step around now gives. */
function wrongCode(secret) {
  const s = stepNow();
  const near = new Set([-2, -1, 0, 1, 2].map((d) => totp(secret, s + d)));
  for (let n = 0; ; n++) {
    const c = String(n).padStart(6, "0");
    if (!near.has(c)) return c;
  }
}

// --- the Worker ----------------------------------------------------------------------------
const S = { olga: tok(), olga2: tok(), lena: tok(), pia: tok(), kim: tok(), rosa: tok() };
const TOKEN = `plb_${tok()}`;
const PW = {};
const passkey = generateKeyPairSync("ed25519");
const credId = randomBytes(16);
let w;
let ipSeq = 0;
const nextIp = () => `198.51.${Math.floor(++ipSeq / 250)}.${(ipSeq % 250) + 1}`;
const seen = { secrets: [], codes: [] };

before(async () => {
  for (const login of ["olga", "lena", "pia", "rosa"]) PW[login] = await stretch(login, `${login} pass`);
  const jwk = passkey.publicKey.export({ format: "jwk" });
  w = await startWorker({
    seedSql: (url) => `
      INSERT INTO settings (key, value_json, updated_at) VALUES ('site_id', ${sq(JSON.stringify(SITE))}, ${T}),
        ('site_title', '"Plum Notes"', ${T}), ('origin', ${sq(JSON.stringify(url))}, ${T});
      INSERT INTO users (id, login, slug, display_name, bio, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', '', 'owner', ${sq(serverHash(PW.olga))}, NULL, ${T}, ${T}),
        (2, 'lena', 'lena', 'Lena', '', 'writer', ${sq(serverHash(PW.lena))}, NULL, ${T}, ${T}),
        (3, 'pia', 'pia', 'Pia', '', 'writer', ${sq(serverHash(PW.pia))}, NULL, ${T}, ${T}),
        (4, 'kim', 'kim', 'Kim', '', 'writer', NULL, NULL, ${T}, ${T}),
        (5, 'rosa', 'rosa', 'Rosa', '', 'writer', ${sq(serverHash(PW.rosa))}, NULL, ${T}, ${T});
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES
        ('${sha256hex(S.olga)}', 1, ${T}, ${T + DAY}), ('${sha256hex(S.olga2)}', 1, ${T}, ${T + DAY}),
        ('${sha256hex(S.lena)}', 2, ${T}, ${T + DAY}), ('${sha256hex(S.pia)}', 3, ${T}, ${T + DAY}),
        ('${sha256hex(S.kim)}', 4, ${T}, ${T + DAY}), ('${sha256hex(S.rosa)}', 5, ${T}, ${T + DAY});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at)
        VALUES (1, 1, 'cli', '${sha256hex(TOKEN)}', 'owner', ${T}, NULL, NULL);
      INSERT INTO passkeys (user_id, credential_id, public_key, sign_count, name, created_at)
        VALUES (3, ${sq(b64u(credId))}, ${sq(`ed25519:${jwk.x}`)}, 0, 'pia key', ${T});`,
  });
});
after(async () => {
  await w?.stop();
});

async function api(method, path, { body, cookie, ip = nextIp(), headers = {} } = {}) {
  const h = { origin: w.url, "cf-connecting-ip": ip, ...headers };
  if (cookie) h.cookie = `${COOKIE}=${cookie}`;
  if (body !== undefined) h["content-type"] = "application/json";
  const res = await fetch(w.url + path, { method, headers: h, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  const session = res.headers.getSetCookie().map((c) => c.match(/^__Host-plumblog_session=([A-Za-z0-9_-]+);/)?.[1]).find(Boolean);
  return { status: res.status, text, json: text.startsWith("{") ? JSON.parse(text) : null, session };
}
function isError(r, status, code) {
  assert.equal(r.status, status, r.text);
  assert.equal(r.json?.error, code, r.text);
}
const login = (who, ip) => api("POST", "/api/auth/login", { body: { login: who, password: PW[who] }, ip });
const code = (challenge, c, ip) => {
  seen.codes.push(c);
  return api("POST", "/api/auth/login/two-step", { body: { challenge, code: c }, ip });
};
async function challengeFor(who, ip) {
  const r = await login(who, ip);
  assert.equal(r.status, 200, r.text);
  assert.equal(r.json.two_step, true, r.text);
  assert.match(r.json.challenge, /^[A-Za-z0-9_-]{43}$/);
  assert.equal(r.session, undefined, "no session before the code");
  return r.json.challenge;
}

/** Setup and enable for `who` with session `cookie`: the secret, the step used, the rotated session and codes. */
async function turnOn(who, cookie) {
  const setup = await api("POST", "/api/auth/two-step/setup", { cookie, body: { current_password: PW[who] } });
  assert.equal(setup.status, 200, setup.text);
  const { secret, uri } = setup.json;
  seen.secrets.push(secret);
  assert.match(secret, /^[A-Z2-7]{32}$/);
  assert.match(uri, new RegExp(`^otpauth://totp/Plum%20Notes:${who}\\?secret=${secret}&issuer=Plum%20Notes&`), "named after the blog");
  // The admin draws the QR code from `uri`; the Worker sends none (decision 2026-12-14-two-step-sign-in).
  assert.deepEqual(Object.keys(setup.json).sort(), ["secret", "uri"], setup.text);
  const s = stepNow();
  const c = totp(secret, s);
  seen.codes.push(c);
  const on = await api("POST", "/api/auth/two-step/enable", { cookie, body: { code: c } });
  assert.equal(on.status, 200, on.text);
  assert.equal(on.json.recovery_codes.length, 10);
  for (const rc of on.json.recovery_codes) assert.match(rc, /^[a-z2-7]{4}(-[a-z2-7]{4}){3}$/);
  seen.codes.push(...on.json.recovery_codes);
  assert.ok(on.session, "enable rotates the session");
  return { secret, s, cookie: on.session, codes: on.json.recovery_codes, ended: on.json.ended };
}

test("setup refuses: missing or wrong password, passkey-only account, no setup to enable", async () => {
  isError(await api("POST", "/api/auth/two-step/setup", { cookie: S.lena, body: {} }), 403, "auth.reauth_required");
  isError(await api("POST", "/api/auth/two-step/setup", { cookie: S.lena, body: { current_password: PW.olga } }), 401, "auth.invalid_credentials");
  isError(await api("POST", "/api/auth/two-step/setup", { cookie: S.kim, body: { current_password: PW.olga } }), 409, "two_step.no_password");
  isError(await api("POST", "/api/auth/two-step/enable", { cookie: S.lena, body: { code: "123456" } }), 409, "store.conflict");
  isError(await api("POST", "/api/auth/two-step/setup", { body: { current_password: PW.lena } }), 401, "auth.unauthenticated");
  const me = await api("GET", "/api/auth/me", { cookie: S.kim });
  assert.deepEqual(me.json.two_step, { on: false, recovery_left: 0, has_password: false, wrong_since_sign_in: 0 });
});

test("the whole life: on, code step, replay, wrong code, recovery codes, off", async () => {
  const pending = await api("POST", "/api/auth/two-step/setup", { cookie: S.olga, body: { current_password: PW.olga } });
  seen.secrets.push(pending.json.secret);
  isError(await api("POST", "/api/auth/two-step/enable", { cookie: S.olga, body: { code: wrongCode(pending.json.secret) } }), 401, "auth.two_step_wrong");
  // A pending setup does not change sign-in.
  const plain = await login("olga");
  assert.equal(plain.status, 200, plain.text);
  assert.ok(plain.json.user && plain.session);
  const on = await turnOn("olga", S.olga);
  assert.equal(on.ended, 2, "the other seeded session and the plain sign-in's ended");
  for (const old of [S.olga, S.olga2, plain.session]) {
    assert.equal((await api("GET", "/api/auth/me", { cookie: old })).status, 401);
  }
  let me = await api("GET", "/api/auth/me", { cookie: on.cookie });
  assert.deepEqual(me.json.two_step, { on: true, recovery_left: 10, has_password: true, wrong_since_sign_in: 0 });
  isError(await api("POST", "/api/auth/two-step/setup", { cookie: on.cookie, body: { current_password: PW.olga } }), 409, "store.conflict");

  const ip = nextIp();
  const ch = await challengeFor("olga", ip);
  isError(await code(ch, wrongCode(on.secret), ip), 401, "auth.two_step_wrong");
  isError(await code(ch, "12345", ip), 400, "input.invalid");
  const next = totp(on.secret, on.s + 1);
  const ok = await code(ch, `${next.slice(0, 3)} ${next.slice(3)}`, ip);
  assert.equal(ok.status, 200, ok.text);
  assert.equal(ok.json.user.login, "olga");
  assert.equal((await api("GET", "/api/auth/me", { cookie: ok.session })).status, 200);
  isError(await code(ch, next, ip), 401, "auth.two_step_expired");

  // The same code (same step) on a new challenge: refused, the challenge stays.
  const ch2 = await challengeFor("olga", ip);
  isError(await code(ch2, next, ip), 401, "auth.two_step_wrong");
  const byRecovery = await code(ch2, on.codes[0].toUpperCase().replaceAll("-", ""), ip);
  assert.equal(byRecovery.status, 200, byRecovery.text);
  me = await api("GET", "/api/auth/me", { cookie: byRecovery.session });
  assert.equal(me.json.two_step.recovery_left, 9);
  isError(await code(await challengeFor("olga", ip), on.codes[0], ip), 401, "auth.two_step_wrong");

  // New recovery codes: password and a code; the old ones stop working.
  const cookie = byRecovery.session;
  isError(await api("POST", "/api/auth/two-step/recovery", { cookie, body: { current_password: PW.lena, code: on.codes[1] } }), 401, "auth.invalid_credentials");
  const fresh = await api("POST", "/api/auth/two-step/recovery", { cookie, body: { current_password: PW.olga, code: on.codes[1] } });
  assert.equal(fresh.status, 200, fresh.text);
  seen.codes.push(...fresh.json.recovery_codes);
  assert.equal(fresh.json.recovery_codes.length, 10);
  isError(await api("POST", "/api/auth/two-step/disable", { cookie, body: { current_password: PW.olga, code: on.codes[2] } }), 401, "auth.two_step_wrong");
  isError(await api("POST", "/api/auth/two-step/disable", { cookie, body: { current_password: PW.olga } }), 400, "input.invalid");

  const off = await api("POST", "/api/auth/two-step/disable", { cookie, body: { current_password: PW.olga, code: fresh.json.recovery_codes[0] } });
  assert.equal(off.status, 204, off.text);
  assert.equal((await api("GET", "/api/auth/me", { cookie })).status, 200, "turning off ends no session");
  isError(await api("POST", "/api/auth/two-step/disable", { cookie, body: { current_password: PW.olga, code: "123456" } }), 409, "store.conflict");
  const back = await login("olga");
  assert.equal(back.status, 200, back.text);
  assert.ok(back.json.user && back.session, "password-only again");
  const kinds = w.query("SELECT detail FROM system_log WHERE kind = 'auth.two_step_changed' ORDER BY id").map((r) => r.detail);
  assert.equal(kinds.length, 3);
  for (const [i, action] of ["on", "recovery_codes", "off"].entries()) assert.match(kinds[i], new RegExp(action));
});

test("a challenge dies after five wrong codes, then wrong codes lock the account like passwords", async () => {
  const on = await turnOn("lena", S.lena);
  const ip = nextIp();
  const ch = await challengeFor("lena", ip);
  for (let i = 0; i < 4; i++) isError(await code(ch, wrongCode(on.secret), ip), 401, "auth.two_step_wrong");
  isError(await code(ch, wrongCode(on.secret), ip), 401, "auth.two_step_expired");
  // The address took the five wrong codes too: it is locked before the challenge is even looked at.
  isError(await code(ch, totp(on.secret, on.s + 1), ip), 429, "auth.locked");
  // Another address, a new challenge: the per-account key is at its lock.
  const ip2 = nextIp();
  const ch2 = await challengeFor("lena", ip2);
  isError(await code(ch2, totp(on.secret, on.s + 1), ip2), 429, "auth.locked");
  assert.equal(w.query("SELECT COUNT(*) AS n FROM system_log WHERE kind = 'auth.sign_in_locked' AND actor_id = 2")[0].n, 1);
  // Each wrong code has its own entry for the owner; the fifth says the account locked.
  const failed = w.query("SELECT detail FROM system_log WHERE kind = 'auth.two_step_failed' AND actor_id = 2 ORDER BY id");
  assert.equal(failed.length, 5, JSON.stringify(failed));
  assert.match(failed[4].detail, /locked_minutes/, JSON.stringify(failed));
});

test("wrong codes lock the account on their own, from any address, longer each time; a correct code resets", async () => {
  const MIN = 60_000;
  const on = await turnOn("rosa", S.rosa);
  const right = totp(on.secret, on.s + 1);
  // Ends every open limiter window and lock by moving stored times back (fresh addresses too).
  const ago = (ms) => w.exec(`UPDATE login_failures SET window_start = window_start - ${ms}`);
  ago(16 * MIN);
  const wrongFive = async () => {
    const ch = await challengeFor("rosa");
    for (let i = 0; i < 4; i++) isError(await code(ch, wrongCode(on.secret)), 401, "auth.two_step_wrong");
    isError(await code(ch, wrongCode(on.secret)), 401, "auth.two_step_expired");
  };
  const refused = async () => isError(await code(await challengeFor("rosa"), right), 429, "auth.locked");
  const wrongSince = async (cookie) => (await api("GET", "/api/auth/me", { cookie })).json.two_step.wrong_since_sign_in;

  await wrongFive(); // each from its own address: no address is near its own limit
  await refused(); // the sixth, right and from a new address
  assert.equal(await wrongSince(on.cookie), 5);
  ago(15 * MIN + 1000); // the first lock (15 min) is over
  await wrongFive();
  await refused();
  ago(15 * MIN + 1000);
  await refused(); // the second lock is longer: 30 min
  assert.equal(await wrongSince(on.cookie), 10);
  ago(15 * MIN);
  const ok = await code(await challengeFor("rosa"), on.codes[0]);
  assert.equal(ok.status, 200, ok.text);
  assert.equal(await wrongSince(ok.session), 0, "a sign-in starts the count again");

  // The correct code reset the lock: five wrong codes lock for 15 minutes again, not 60.
  await wrongFive();
  await refused();
  ago(15 * MIN + 1000);
  const again = await code(await challengeFor("rosa"), on.codes[1]);
  assert.equal(again.status, 200, again.text);

  const log = w.query("SELECT detail FROM system_log WHERE kind = 'auth.two_step_failed' AND actor_id = 5 ORDER BY id");
  assert.equal(log.length, 15, JSON.stringify(log));
  assert.deepEqual(log.map((r) => /locked_minutes/.test(r.detail)), Array.from({ length: 15 }, (_, i) => i % 5 === 4));
  assert.match(log[9].detail, /locked_minutes.{0,4}30/, log[9].detail);
});

test("an expired challenge is refused; two requests with one challenge sign in once", async () => {
  const on = await turnOn("pia", S.pia);
  const ip = nextIp();
  const ch = await challengeFor("pia", ip);
  w.exec(`UPDATE two_step_challenges SET expires_at = ${Date.now() - 1} WHERE challenge_hash = '${sha256hex(ch)}'`);
  isError(await code(ch, totp(on.secret, on.s + 1), ip), 401, "auth.two_step_expired");
  const ch2 = await challengeFor("pia", ip);
  const c = totp(on.secret, on.s + 1);
  const both = await Promise.all([code(ch2, c, ip), code(ch2, c, ip)]);
  assert.deepEqual(both.map((r) => r.status).sort(), [200, 401], both.map((r) => r.text).join(" | "));
});

test("a passkey sign-in never asks for the code", async () => {
  const opt = await api("POST", "/api/auth/passkey/login/options", { body: {} });
  assert.equal(opt.status, 200, opt.text);
  const { challenge, rpId } = opt.json.publicKey;
  const cd = Buffer.from(JSON.stringify({ type: "webauthn.get", challenge, origin: w.url, crossOrigin: false }));
  const ad = Buffer.alloc(37);
  sha256(rpId).copy(ad, 0);
  ad[32] = 0x01 | 0x04;
  ad.writeUInt32BE(1, 33);
  const sig = sign(null, Buffer.concat([ad, sha256(cd)]), passkey.privateKey);
  const r = await api("POST", "/api/auth/passkey/login/verify", {
    body: { credential_id: b64u(credId), client_data_json: b64u(cd), authenticator_data: b64u(ad), signature: b64u(sig) },
  });
  assert.equal(r.status, 200, r.text);
  assert.equal(r.json.user.login, "pia");
  assert.ok(r.session);
  assert.equal(r.json.two_step, undefined);
});

test("an API token still works with two-step on and is refused on the two-step routes", async () => {
  const bearer = { authorization: `Bearer ${TOKEN}` };
  assert.equal(w.query("SELECT COUNT(*) AS n FROM two_step WHERE user_id = 1")[0].n, 0, "olga turned it off");
  w.exec("INSERT INTO two_step (user_id, secret_sealed, enabled_at, last_step, created_at) SELECT 1, secret_sealed, 1, 0, 1 FROM two_step WHERE user_id = 2");
  assert.equal((await api("GET", "/api/v1/posts", { headers: bearer })).status, 200);
  for (const path of ["/api/auth/two-step/setup", "/api/auth/two-step/enable", "/api/auth/two-step/recovery", "/api/auth/two-step/disable"]) {
    isError(await api("POST", path, { headers: bearer, body: { current_password: PW.olga, code: "123456" } }), 403, "auth.forbidden");
  }
});

test("a secret copied onto another account does not verify there", async () => {
  // Lena's sealed row was copied onto Olga above: Lena's code does not sign Olga in.
  const lena = w.query("SELECT last_step FROM two_step WHERE user_id = 2")[0];
  assert.ok(lena);
  const ip = nextIp();
  const ch = await challengeFor("olga", ip);
  const secret = seen.secrets.at(-2); // lena's, from turnOn
  isError(await code(ch, totp(secret, stepNow()), ip), 401, "auth.two_step_wrong");
  const errors = w.query("SELECT error_code FROM system_log WHERE kind = 'error' AND actor_id = 1");
  assert.deepEqual(errors, [{ error_code: "webhook.secret_unreadable" }]);
});

test("no system log row holds a secret or a code", () => {
  const rows = JSON.stringify(w.query("SELECT * FROM system_log"));
  assert.ok(seen.secrets.length >= 4 && seen.codes.length > 20);
  for (const s of [...seen.secrets, ...seen.codes]) assert.ok(!rows.includes(s), `log holds ${s}`);
  const stored = JSON.stringify(w.query("SELECT * FROM two_step")) + JSON.stringify(w.query("SELECT * FROM two_step_recovery"));
  for (const s of seen.secrets) assert.ok(!stored.includes(s), "secret stored in the clear");
});
