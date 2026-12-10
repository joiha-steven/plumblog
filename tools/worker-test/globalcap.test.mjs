// The site-wide sign-in cap (plumblog_model::plan Limits::global_cap), lowered for tests through
// PLUMBLOG_TEST_GLOBAL_CAP. Two Workers: Turnstile off (refuse with no write) and Turnstile on
// (a valid token lets the attempt through). Every attempt comes from its own address, like a
// flood from a /48, so only the site-wide key can stop it.
import assert from "node:assert/strict";
import { createHash, createHmac, generateKeyPairSync, pbkdf2, pbkdf2Sync, randomBytes, sign } from "node:crypto";
import { createServer } from "node:http";
import { after, before, describe, test } from "node:test";
import { promisify } from "node:util";

import { startWorkers } from "./harness.mjs";

const CAP = 3;
const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const SITE = "site-global-cap";
const TS_SITE_KEY = "1x00000000000000000000AA";
const b64u = (buf) => Buffer.from(buf).toString("base64url");
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const wrong = () => b64u(randomBytes(32));
const SESSION = b64u(randomBytes(32));
const LOGIN_OPT = "/api/auth/passkey/login/options";
// The off site's known-device key, seeded so the test can mint cookies like the Worker does
// (crates/auth device.rs); the on site makes its own at its first sign-in.
const DEVICE_KEY = randomBytes(32);
const DEVICE = "__Host-plumblog_device";
const deviceValue = (key, at) =>
  `${at}.${createHmac("sha256", key).update(`plumblog-device:${at}`).digest("base64url")}`;
const LOGIN_VERIFY = "/api/auth/passkey/login/verify";

// Bob's passkey (Ed25519), seeded as passkeys row 1; row 2 is a spare to remove.
const KEY = generateKeyPairSync("ed25519");
const KEY_ID = b64u(randomBytes(16));
const KEY_STORED = `ed25519:${KEY.publicKey.export({ format: "jwk" }).x}`;
let signCount = 0;

function serverHash(stretched) {
  const salt = randomBytes(16);
  const h = pbkdf2Sync(Buffer.from(stretched, "base64url"), salt, 1000, 32, "sha256");
  return `p1$1000$${b64u(salt)}$${b64u(h)}`;
}

let ipSeq = 0;
const nextIp = () => `2001:db8:${(++ipSeq).toString(16)}::1`;

async function api(w, method, path, { body, cookie, ip, device } = {}) {
  const h = { "cf-connecting-ip": ip ?? nextIp(), origin: w.url };
  const jar = [];
  if (cookie) jar.push(`${COOKIE}=${cookie}`);
  if (device) jar.push(`${DEVICE}=${device}`);
  if (jar.length) h.cookie = jar.join("; ");
  if (body !== undefined) h["content-type"] = "application/json";
  let res;
  try {
    res = await fetch(w.url + path, { method, headers: h, body: body === undefined ? undefined : JSON.stringify(body) });
  } catch (e) {
    // A bare "fetch failed" hid the cause twice on CI (#57): name the socket error.
    throw new Error(`${method} ${path}: ${e.message}: ${e.cause?.code ?? ""} ${e.cause?.message ?? e.cause ?? ""}`, { cause: e });
  }
  const text = await res.text();
  const device_ = res.headers
    .getSetCookie()
    .find((c) => c.startsWith(`${DEVICE}=`))
    ?.match(/^[^=]+=([^;]*);/)?.[1];
  return { status: res.status, text, json: text ? JSON.parse(text) : null, device: device_ ?? null };
}

function assertError(r, status, code) {
  assert.equal(r.status, status, r.text);
  assert.deepEqual(r.json, { error: code });
}

/** Everything a limited attempt could write. */
const snapshot = (w) => ({
  failures: w.query("SELECT key_hash, count, window_start FROM login_failures ORDER BY key_hash"),
  challenges: w.query("SELECT COUNT(*) AS n FROM auth_challenges")[0].n,
  log: w.query("SELECT COUNT(*) AS n FROM system_log")[0].n,
});
const globalCount = (w) => w.query("SELECT count FROM login_failures WHERE key_hash = 'global'")[0].count;
const capLogs = (w) => w.query("SELECT COUNT(*) AS n FROM system_log WHERE kind = 'auth.global_cap'")[0].n;

let off, on, stub, bobPw;

before(async () => {
  stub = createServer((req, res) => {
    let data = "";
    req.on("data", (d) => (data += d));
    req.on("end", () => {
      const response = new URLSearchParams(data).get("response");
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({ success: response === "pass", hostname: "127.0.0.1", "error-codes": [] }));
    });
  });
  await new Promise((ok) => stub.listen(0, "127.0.0.1", ok));
  bobPw = await promisify(pbkdf2)("bob pass", `plumblog:${SITE}:bob`, 600000, 32, "sha256").then(b64u);
  const seed = (url, turnstile) => `
    INSERT INTO settings (key, value_json, updated_at) VALUES
      ('site_id', ${sq(JSON.stringify(SITE))}, ${T}), ('origin', ${sq(JSON.stringify(url))}, ${T})
      ${turnstile ? `, ('turnstile_site_key', ${sq(JSON.stringify(TS_SITE_KEY))}, ${T})` : `, ('device_key', ${sq(JSON.stringify(b64u(DEVICE_KEY)))}, ${T})`};
    INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
      (1, 'Bob', 'bob', 'Bob', 'owner', ${sq(serverHash(bobPw))}, NULL, ${T}, ${T});
    INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES
      (${sq(sha256hex(SESSION))}, 1, ${T}, ${T + 29 * DAY});
    INSERT INTO passkeys (id, user_id, credential_id, public_key, sign_count, name, created_at) VALUES
      (1, 1, ${sq(KEY_ID)}, ${sq(KEY_STORED)}, 0, 'phone', ${T}),
      (2, 1, ${sq(b64u(randomBytes(16)))}, ${sq(KEY_STORED)}, 0, 'spare', ${T});`;
  // One at a time (harness.mjs startWorkers): concurrent cold starts on CI miss the ready window, as limit-key.test.mjs found.
  [off, on] = await startWorkers([
    { seedSql: (url) => seed(url, false), vars: { PLUMBLOG_TEST_GLOBAL_CAP: String(CAP) } },
    {
      seedSql: (url) => seed(url, true),
      vars: {
        PLUMBLOG_TEST_GLOBAL_CAP: String(CAP),
        TURNSTILE_SECRET: "stub-secret",
        TURNSTILE_VERIFY_URL: `http://127.0.0.1:${stub.address().port}/verify`,
      },
    },
  ]);
});

after(async () => {
  await Promise.all([off?.stop(), on?.stop()]);
  stub?.close();
});

const login = (w, password, extra = {}, opts = {}) =>
  api(w, "POST", "/api/auth/login", { body: { login: "bob", password, ...extra }, ...opts });

/** Re-authentication by a signed-in user: current password, or a passkey assertion. */
const changePassword = (w, current, ip) =>
  api(w, "POST", "/api/auth/password", { cookie: SESSION, ip, body: { current_password: current, new_password: wrong() } });
// Reaches the challenge only once re-authentication passed; this one is never valid.
const addPasskey = (w, reauth, ip) =>
  api(w, "POST", "/api/auth/passkey/register/verify", {
    cookie: SESSION,
    ip,
    body: { name: "k", client_data_json: b64u("{}"), attestation_object: b64u("x"), ...reauth },
  });
const unknownKey = {
  reauth_credential_id: "AAAA",
  reauth_client_data_json: b64u("{}"),
  reauth_authenticator_data: b64u("x"),
  reauth_signature: b64u("x"),
};

/** Passkey sign-in options; returns the challenge. */
async function loginOptions(w, extra = {}) {
  const r = await api(w, "POST", LOGIN_OPT, { body: extra });
  assert.equal(r.status, 200, r.text);
  return r.json.publicKey.challenge;
}
const clientData = (type, challenge, w) =>
  Buffer.from(JSON.stringify({ type, challenge, origin: w.url, crossOrigin: false }));
/** A valid assertion by Bob's passkey over `challenge`; field names start with `prefix`. */
function assertion(w, challenge, prefix = "") {
  const cd = clientData("webauthn.get", challenge, w);
  const ad = Buffer.alloc(37);
  createHash("sha256").update(new URL(w.url).hostname).digest().copy(ad, 0);
  ad[32] = 0x05; // user present, user verified
  ad.writeUInt32BE(++signCount, 33);
  const sig = sign(null, Buffer.concat([ad, createHash("sha256").update(cd).digest()]), KEY.privateKey);
  return {
    [`${prefix}credential_id`]: KEY_ID,
    [`${prefix}client_data_json`]: b64u(cd),
    [`${prefix}authenticator_data`]: b64u(ad),
    [`${prefix}signature`]: b64u(sig),
  };
}
const passkeyLogin = (w, body) => api(w, "POST", LOGIN_VERIFY, { body });

/** One of every limited attempt, each from a new address. */
const flood = (w, extra = {}) =>
  Promise.all([
    login(w, wrong(), extra),
    login(w, bobPw, extra),
    api(w, "POST", "/api/auth/passkey/login/options", { body: extra }),
    api(w, "POST", "/api/auth/passkey/login/verify", { body: { credential_id: "AAAA", ...extra } }),
    api(w, "POST", "/api/auth/setup", { body: { code: "guess", login: "x", slug: "x", display_name: "x", password: wrong(), ...extra } }),
    api(w, "POST", "/api/auth/invite/accept", { body: { code: "guess", login: "x", slug: "x", display_name: "x", password: wrong(), ...extra } }),
  ]);

let offChallenge, onChallenge;

describe("Turnstile off", () => {
  test("up to the cap: counted as usual, one log entry when it trips", async () => {
    // A passkey challenge issued below the cap counts too.
    offChallenge = await loginOptions(off);
    for (let i = 1; i < CAP; i++) assertError(await login(off, wrong()), 401, "auth.invalid_credentials");
    assert.deepEqual(off.query("SELECT count FROM login_failures WHERE key_hash = 'global'"), [{ count: CAP }]);
    assert.equal(capLogs(off), 1);
  });

  test("at the cap: every limited attempt is 429 and writes nothing", async () => {
    const before = snapshot(off);
    const replies = [...(await flood(off)), ...(await flood(off)), ...(await flood(off))];
    assert.deepEqual(snapshot(off), before, "refused attempts wrote rows");
    for (const r of replies) assertError(r, 429, "auth.locked");
    assert.equal(capLogs(off), 1, "one log entry per window");
  });

  test("passkey sign-in with a challenge from below the cap is 429 and writes nothing", async () => {
    const before = snapshot(off);
    assertError(await passkeyLogin(off, assertion(off, offChallenge)), 429, "auth.locked");
    assert.deepEqual(snapshot(off), before, "the challenge was consumed or a row written");
  });

  test("a signed-in session still works", async () => {
    const r = await api(off, "GET", "/api/auth/me", { cookie: SESSION });
    assert.equal(r.status, 200, r.text);
  });

  test("a browser that signed in before (known-device cookie) is not counted by the cap", async () => {
    const before = globalCount(off);
    const device = deviceValue(DEVICE_KEY, Date.now() - 60_000);
    const ok = await login(off, bobPw, {}, { device });
    assert.equal(ok.status, 200, ok.text);
    assert.match(ok.device, /^\d{13}\.\d+\.[A-Za-z0-9_-]{43}$/, "a fresh cookie for the next time");
    assertError(await login(off, wrong(), {}, { device }), 401, "auth.invalid_credentials");
    assert.equal((await api(off, "POST", LOGIN_OPT, { body: {}, device })).status, 200, "passkey options too");
    assert.equal(globalCount(off), before, "known-device attempts moved the site-wide count");
    // Not a valid cookie: counted like any browser, so refused at the cap.
    for (const bad of [
      deviceValue(randomBytes(32), Date.now() - 60_000), // another site's key
      deviceValue(DEVICE_KEY, Date.now() - 401 * DAY), // expired
      deviceValue(DEVICE_KEY, Date.now() + DAY), // from the future
      `${Date.now()}.${b64u(randomBytes(32))}`, // forged
      "garbage",
    ]) {
      assertError(await login(off, bobPw, {}, { device: bad }), 429, "auth.locked");
    }
    assert.equal(globalCount(off), before);
  });

  test("a known device keeps the per-address and per-login limits", async () => {
    const device = deviceValue(DEVICE_KEY, Date.now());
    const ip = "2001:db8:eeee::1";
    const nobody = (i) => api(off, "POST", "/api/auth/login", { body: { login: `nobody${i}`, password: wrong() }, ip, device });
    for (let i = 0; i < 5; i++) assertError(await nobody(i), 401, "auth.invalid_credentials");
    assertError(await nobody(5), 429, "auth.locked");
    // Per login, from other addresses: 5 failures lock it.
    for (let i = 0; i < 5; i++) {
      assertError(await api(off, "POST", "/api/auth/login", { body: { login: "carol", password: wrong() }, device }), 401, "auth.invalid_credentials");
    }
    assertError(await api(off, "POST", "/api/auth/login", { body: { login: "carol", password: wrong() }, device }), 429, "auth.locked");
  });

  test("signed-in re-auth skips the cap and keeps its own per-address and per-login limits", async () => {
    const ip = "2001:db8:ffff::1";
    // The right password passes re-auth and fails later, at the (absent) challenge.
    assertError(await addPasskey(off, { current_password: bobPw }, ip), 400, "auth.passkey_invalid");
    assertError(await changePassword(off, wrong(), ip), 401, "auth.invalid_credentials");
    assertError(await addPasskey(off, unknownKey, ip), 400, "auth.passkey_invalid");
    for (let i = 0; i < 3; i++) assertError(await changePassword(off, wrong(), ip), 401, "auth.invalid_credentials");
    // 5 failures from this address: locked, as without the cap.
    assertError(await changePassword(off, wrong(), ip), 429, "auth.locked");
    assertError(await addPasskey(off, unknownKey, ip), 429, "auth.locked");
    // Those 5 (passwords and passkeys alike) also locked his own re-auth key, so another
    // address is refused too, even with the right password.
    assertError(await changePassword(off, bobPw), 429, "auth.locked");
    assert.equal(globalCount(off), CAP, "signed-in attempts moved the site-wide count");
    assert.equal(capLogs(off), 1);
  });

  test("the owner's sign-out of other sessions forgets every known device; this browser gets a new one", async () => {
    const old = deviceValue(DEVICE_KEY, Date.now() - 60_000);
    assert.equal((await api(off, "POST", LOGIN_OPT, { body: {}, device: old })).status, 200, "known before");
    const r = await api(off, "POST", "/api/auth/logout/others", { cookie: SESSION });
    assert.equal(r.status, 200, r.text);
    assert.match(r.device ?? "", /^\d{13}\.\d+\.[A-Za-z0-9_-]{43}$/, "a new cookie for this browser");
    const [{ v }] = off.query("SELECT value_json AS v FROM settings WHERE key = 'device_key'");
    assert.notEqual(JSON.parse(v), b64u(DEVICE_KEY), "a new key");
    assertError(await api(off, "POST", LOGIN_OPT, { body: {}, device: old }), 429, "auth.locked");
    assert.equal((await api(off, "POST", LOGIN_OPT, { body: {}, device: r.device })).status, 200, "the new cookie skips the cap");
    const [log] = off.query("SELECT detail FROM system_log WHERE kind = 'auth.sign_out' ORDER BY id DESC LIMIT 1");
    assert.match(log.detail, /^other sessions\nended\t\d+\nknown devices\tforgotten$/);
  });
});

describe("Turnstile on", () => {
  test("fill the cap", async () => {
    onChallenge = await loginOptions(on);
    for (let i = 1; i < CAP; i++) assertError(await login(on, wrong()), 401, "auth.invalid_credentials");
    assert.equal(capLogs(on), 1);
  });

  test("at the cap: no token or a rejected one is turnstile_required, with no write", async () => {
    const before = snapshot(on);
    const replies = [...(await flood(on)), ...(await flood(on, { turnstile_token: "fail" }))];
    assert.deepEqual(snapshot(on), before, "refused attempts wrote rows");
    for (const r of replies) assertError(r, 403, "auth.turnstile_required");
  });

  let onDevice;
  test("a valid token goes through the usual limits", async () => {
    const ok = await login(on, bobPw, { turnstile_token: "pass" });
    assert.equal(ok.status, 200, ok.text);
    onDevice = ok.device;
    const before = snapshot(on);
    assertError(await login(on, wrong(), { turnstile_token: "pass" }), 401, "auth.invalid_credentials");
    assert.ok(snapshot(on).failures.length > before.failures.length, "the per-address key is counted");
    const opts = await api(on, "POST", "/api/auth/passkey/login/options", { body: { turnstile_token: "pass" } });
    assert.equal(opts.status, 200, opts.text);
    assert.equal(snapshot(on).challenges, before.challenges + 1);
    assert.equal(capLogs(on), 1);
  });

  // Issue #63: tokens are single use, so the challenge from options that passed the gate
  // carries the proof to the sign-in.
  test("passkey sign-in at the cap: one token, for options, is enough", async () => {
    const body = assertion(on, await loginOptions(on, { turnstile_token: "pass" }));
    const ok = await passkeyLogin(on, body);
    assert.equal(ok.status, 200, ok.text);
    // Replayed: the challenge is gone, with or without a token.
    assertError(await passkeyLogin(on, body), 403, "auth.turnstile_required");
    assertError(await passkeyLogin(on, { ...body, turnstile_token: "pass" }), 400, "auth.passkey_invalid");
    // The spent token sent again beside a gated challenge changes nothing.
    const again = await passkeyLogin(on, { ...assertion(on, await loginOptions(on, { turnstile_token: "pass" })), turnstile_token: "fail" });
    assert.equal(again.status, 200, again.text);
    assert.equal(capLogs(on), 1);
  });

  test("passkey sign-in at the cap with a challenge from below it still needs a token", async () => {
    const body = assertion(on, onChallenge);
    const before = snapshot(on);
    assertError(await passkeyLogin(on, body), 403, "auth.turnstile_required");
    assert.deepEqual(snapshot(on), before, "refused attempt wrote rows or took the challenge");
    const ok = await passkeyLogin(on, { ...body, turnstile_token: "pass" });
    assert.equal(ok.status, 200, ok.text);
  });

  test("a gated challenge cannot register a passkey, and stays usable for sign-in", async () => {
    const challenge = await loginOptions(on, { turnstile_token: "pass" });
    const cd = b64u(clientData("webauthn.create", challenge, on));
    assertError(await addPasskey(on, { current_password: bobPw, client_data_json: cd }), 400, "auth.passkey_invalid");
    const ok = await passkeyLogin(on, assertion(on, challenge));
    assert.equal(ok.status, 200, ok.text);
  });

  test("a gated challenge works for signed-in re-auth", async () => {
    const challenge = await loginOptions(on, { turnstile_token: "pass" });
    const r = await api(on, "DELETE", "/api/auth/passkey/2", { cookie: SESSION, body: assertion(on, challenge, "reauth_") });
    assert.equal(r.status, 204, r.text);
  });

  test("a signed-in session still works", async () => {
    const r = await api(on, "GET", "/api/auth/me", { cookie: SESSION });
    assert.equal(r.status, 200, r.text);
  });

  test("the cookie a sign-in set lets that browser sign in at the cap without a token", async () => {
    assert.ok(onDevice, "the sign-in set a known-device cookie");
    const before = snapshot(on).failures.find((r) => r.key_hash === "global");
    const ok = await login(on, bobPw, {}, { device: onDevice });
    assert.equal(ok.status, 200, ok.text);
    assert.deepEqual(snapshot(on).failures.find((r) => r.key_hash === "global"), before);
    assertError(await login(on, bobPw), 403, "auth.turnstile_required");
  });

  test("signed-in re-auth needs no token at the cap", async () => {
    const before = globalCount(on);
    assertError(await addPasskey(on, { current_password: bobPw }), 400, "auth.passkey_invalid");
    assertError(await changePassword(on, wrong()), 401, "auth.invalid_credentials");
    assertError(await addPasskey(on, unknownKey), 400, "auth.passkey_invalid");
    assert.equal(globalCount(on), before);
  });
});
