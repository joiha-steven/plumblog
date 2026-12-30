// Changing who has an account asks for proof (docs/architecture/auth.md, decision
// 2026-12-31-account-changes-ask): creating an invite, changing a role, disabling, enabling
// and deleting a user need the current password or one of the caller's own passkeys. Each
// refusal leaves the database as it was. The route rules themselves are in api-users.test.mjs.
import assert from "node:assert/strict";
import { createHash, generateKeyPairSync, randomBytes, sign } from "node:crypto";
import { after, before, describe, test } from "node:test";

import { limitKey, startWorker } from "./harness.mjs";
import { PASSWORD, PASSWORD_HASH } from "./owner-proof.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const sha256 = (b) => createHash("sha256").update(b).digest();
const hex = (b) => sha256(b).toString("hex");
const b64u = (b) => Buffer.from(b).toString("base64url");
const rnd = () => b64u(randomBytes(32));

/** A passkey played by node:crypto (ES256). */
class Key {
  id = b64u(randomBytes(16));
  count = 0;
  keys = generateKeyPairSync("ec", { namedCurve: "P-256" });
  stored() {
    const { x, y } = this.keys.publicKey.export({ format: "jwk" });
    return `es256:${b64u(Buffer.concat([Buffer.from(x, "base64url"), Buffer.from(y, "base64url")]))}`;
  }
}
const KEY = { olga: new Key(), wendy: new Key() };
const S = { olga: rnd(), otto: rnd(), pia: rnd(), wendy: rnd() };
const TOKEN = `plb_${rnd()}`;

let w;
before(async () => {
  const user = (id, login, role, hash = "NULL", disabled = "NULL") => `(${id}, '${login}', '${login}', '${login}', '${role}', ${hash}, ${disabled}, ${T}, ${T})`;
  w = await startWorker({
    seedSql: (url) => `INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '${JSON.stringify(url)}', ${T});
      INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        ${[user(1, "olga", "owner", PASSWORD_HASH), user(2, "otto", "owner", PASSWORD_HASH), user(3, "wendy", "writer", PASSWORD_HASH), user(4, "vic", "writer"), user(5, "off", "writer", "NULL", T), user(6, "pia", "owner")].join(",\n")};
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES
        ${[[S.olga, 1], [S.otto, 2], [S.wendy, 3], [S.pia, 6]].map(([s, id]) => `('${hex(s)}', ${id}, ${T}, ${T + 29 * DAY})`).join(", ")};
      INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at) VALUES (1, 'all', '${hex(TOKEN)}', 'owner', ${T});
      INSERT INTO passkeys (user_id, credential_id, public_key, sign_count, name, created_at) VALUES
        (1, '${KEY.olga.id}', '${KEY.olga.stored()}', 0, 'laptop', ${T}), (3, '${KEY.wendy.id}', '${KEY.wendy.stored()}', 0, 'phone', ${T});`,
  });
});
after(async () => {
  await w?.stop();
});

let ip = 0;
async function api(method, path, { as = "olga", headers = {}, body } = {}) {
  const h = { origin: w.url, "cf-connecting-ip": `198.18.1.${++ip}`, ...(as ? { cookie: `${COOKIE}=${S[as]}` } : {}), ...headers };
  if (body !== undefined) h["content-type"] = "application/json";
  const res = await fetch(w.url + path, { method, headers: h, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, text, json: text ? JSON.parse(text) : null };
}
async function assertion(key) {
  const opt = await api("POST", "/api/auth/passkey/login/options", { as: null, body: {} });
  assert.equal(opt.status, 200, opt.text);
  const { challenge, rpId } = opt.json.publicKey;
  const client = Buffer.from(JSON.stringify({ type: "webauthn.get", challenge, origin: w.url, crossOrigin: false }));
  const data = Buffer.alloc(37);
  sha256(rpId).copy(data, 0);
  data[32] = 0x05; // user present and verified
  data.writeUInt32BE(++key.count, 33);
  return {
    reauth_credential_id: key.id,
    reauth_client_data_json: b64u(client),
    reauth_authenticator_data: b64u(data),
    reauth_signature: b64u(sign("sha256", Buffer.concat([data, sha256(client)]), { key: key.keys.privateKey, dsaEncoding: "der" })),
  };
}
const refused = (r, status, code, what) => {
  assert.equal(r.status, status, `${what}: ${r.text}`);
  assert.equal(r.json.error, code, `${what}: ${r.text}`);
};

const WRITES = [
  ["create an invite", "POST", "/api/v1/invites", { role: "owner" }, 201],
  ["change a role", "PUT", "/api/v1/users/4/role", { role: "owner" }, 200],
  ["disable", "PUT", "/api/v1/users/4/disabled", { disabled: true }, 200],
  ["enable", "PUT", "/api/v1/users/5/disabled", { disabled: false }, 200],
  ["delete", "DELETE", "/api/v1/users/4", undefined, 204],
];
const people = () => ({
  users: w.query("SELECT id, role, disabled_at, updated_at FROM users ORDER BY id"),
  invites: w.query("SELECT id, role, created_by FROM invites ORDER BY id"),
  log: w.query("SELECT COUNT(*) AS n FROM system_log WHERE kind = 'user.changed'")[0].n,
});
/** The write with `proof` added to its body, and that it changed nothing. */
async function kept([what, method, path, body], proof, status, code, opts = {}) {
  const before = people();
  refused(await api(method, path, { ...opts, body: body === undefined && proof === undefined ? undefined : { ...body, ...proof } }), status, code, what);
  assert.deepEqual(people(), before, `${what}: something was written`);
}

describe("a signed-in session alone changes nobody's access", () => {
  for (const write of WRITES) {
    test(`${write[0]}: refused without proof, with a wrong password, with both proofs, and with someone else's or a used passkey`, async () => {
      w.exec("DELETE FROM login_failures");
      await kept(write, undefined, 403, "auth.reauth_required");
      await kept(write, {}, 403, "auth.reauth_required");
      await kept(write, { current_password: rnd() }, 401, "auth.invalid_credentials");
      await kept(write, { current_password: PASSWORD, ...(await assertion(KEY.olga)) }, 400, "input.invalid");
      await kept(write, await assertion(KEY.wendy), 400, "auth.passkey_invalid");
      const used = await assertion(KEY.olga);
      const token = await api("POST", "/api/auth/tokens", { body: { name: "spend", scope: "read", ...used } });
      assert.equal(token.status, 201, token.text);
      await kept(write, used, 400, "auth.passkey_invalid");
      w.exec("DELETE FROM login_failures");
    });
  }

  test("who may not manage users is refused as before, proof or not", async () => {
    for (const write of WRITES) {
      for (const proof of [undefined, { current_password: PASSWORD }]) {
        await kept(write, proof, 403, "auth.forbidden", { as: "wendy" });
        await kept(write, proof, 403, "auth.forbidden", { as: null, headers: { authorization: `Bearer ${TOKEN}` } });
        await kept(write, proof, 401, "auth.unauthenticated", { as: null });
      }
    }
  });

  test("wrong passwords count on the caller and lock every one of these writes, the right one included", async () => {
    w.exec("DELETE FROM login_failures");
    const codes = [];
    for (let i = 0; i < 6; i++) codes.push((await api("PUT", "/api/v1/users/4/role", { as: "otto", body: { role: "owner", current_password: rnd() } })).json.error);
    assert.equal(codes[0], "auth.invalid_credentials");
    assert.ok(["auth.locked", "auth.turnstile_required"].includes(codes.at(-1)), codes.join());
    const n = w.query(`SELECT count FROM login_failures WHERE key_hash = '${limitKey("reauth:2")}'`)[0].count;
    assert.ok(n >= 5, `counted ${n}`);
    for (const write of WRITES) await kept(write, { current_password: PASSWORD }, 429, codes.at(-1), { as: "otto" });
    // Another owner is not held back by it.
    assert.equal((await api("PUT", "/api/v1/users/4/role", { body: { role: "owner", current_password: PASSWORD } })).status, 200);
    assert.equal((await api("PUT", "/api/v1/users/4/role", { body: { role: "writer", current_password: PASSWORD } })).status, 200);
  });
});

describe("what is checked before the proof", () => {
  test("a bad field is 400, a missing user 404, and a change to nothing 204: none asks for proof", async () => {
    refused(await api("PUT", "/api/v1/users/4/role", { body: { role: "admin" } }), 400, "input.invalid", "role");
    refused(await api("POST", "/api/v1/invites", { body: { role: "writer", expires_at: 1 } }), 400, "input.invalid", "expiry");
    for (const [method, path, body] of [["PUT", "/api/v1/users/99/role", { role: "owner" }], ["PUT", "/api/v1/users/99/disabled", { disabled: true }], ["DELETE", "/api/v1/users/99"]]) {
      refused(await api(method, path, { body }), 404, "user.not_found", path);
    }
    const before = people();
    assert.equal((await api("PUT", "/api/v1/users/4/role", { body: { role: "writer" } })).status, 204);
    assert.equal((await api("PUT", "/api/v1/users/4/disabled", { body: { disabled: false } })).status, 204);
    assert.deepEqual(people(), before);
  });

  test("an unknown field in a delete's body is 400", async () => {
    refused(await api("DELETE", "/api/v1/users/4", { body: { password: "x" } }), 400, "input.invalid", "delete");
  });

  test("revoking an invite only takes access away: it asks nothing", async () => {
    w.exec(`INSERT INTO invites (id, code_hash, role, created_by, created_at, expires_at) VALUES (900, '${hex("x")}', 'writer', 1, ${T}, ${T + DAY});`);
    assert.equal((await api("DELETE", "/api/v1/invites/900")).status, 204);
  });
});

describe("with proof the change lands", () => {
  test("an owner with neither password nor passkey is refused with a wrong password, not let through", async () => {
    await kept(WRITES[1], { current_password: PASSWORD }, 401, "auth.invalid_credentials", { as: "pia" });
  });

  test("each write by a passkey, then by the password", async () => {
    w.exec("DELETE FROM login_failures");
    for (const proof of [() => assertion(KEY.olga), () => ({ current_password: PASSWORD })]) {
      for (const [what, method, path, body, status] of WRITES) {
        const r = await api(method, path, { body: { ...body, ...(await proof()) } });
        assert.equal(r.status, status, `${what}: ${r.text}`);
      }
      assert.equal(w.query("SELECT COUNT(*) AS n FROM users WHERE id = 4")[0].n, 0);
      assert.equal(w.query("SELECT disabled_at FROM users WHERE id = 5")[0].disabled_at, null);
      w.exec(`INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) VALUES (4, 'vic', 'vic', 'vic', 'writer', ${T}, ${T}); UPDATE users SET disabled_at = ${T} WHERE id = 5;`);
    }
    assert.equal(w.query("SELECT COUNT(*) AS n FROM invites WHERE role = 'owner' AND created_by = 1")[0].n, 2);
    const log = w.query("SELECT detail FROM system_log").map((r) => r.detail).join("\n");
    assert.ok(!log.includes(PASSWORD), "the proof is never logged");
  });
});
