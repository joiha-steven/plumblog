// POST /api/v1/plugins/jobs/deploy on a blog that remembers a Cloudflare token (UPDATE_TOKEN):
// an owner API token must paste its own and never gets the remembered one (a leaked owner token
// could otherwise upload its code with the owner's Cloudflare token); a session must pass the
// CSRF check before anything; an admin session may use the remembered token; a deploy that stops
// after a write answers `update.partial` with the steps it did.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { startFake } from "./fake-update.mjs";
import { r2SizeIn, startWorker } from "./harness.mjs";

const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const PATH = "/api/v1/plugins/jobs/deploy";
const LEASE = "_plumblog/update/lease.json";
// The remembered Cloudflare token (test value).
const STORED = `cfut_${randomBytes(24).toString("hex")}`;
const OWNER_TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const OWNER_SESSION = randomBytes(32).toString("base64url");

const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 'cli', '${sha(OWNER_TOKEN)}', 'owner', ${T}, NULL, NULL);`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(OWNER_SESSION)}', 1, ${T}, ${T + 86_400_000});`,
  `INSERT INTO settings (key, value_json, updated_at) VALUES ('admin_updates', 'true', ${T});`,
].join("\n");

let fake, w;
before(async () => {
  fake = await startFake();
  w = await startWorker({ seedSql, vars: { PLUMBLOG_TEST_UPDATE_BASE: fake.url, UPDATE_TOKEN: STORED } });
});
after(async () => {
  await w?.stop();
  await fake?.close();
});

/** One deploy call; `origin: null` sends none. */
async function deploy({ bearer, cookie, body = {}, origin = w.url } = {}) {
  const headers = { "content-type": "application/json" };
  if (origin) headers.origin = origin;
  if (bearer) headers.authorization = `Bearer ${bearer}`;
  if (cookie) headers.cookie = `__Host-plumblog_session=${cookie}`;
  const res = await fetch(w.url + PATH, { method: "POST", headers, body: JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, text, json: text ? JSON.parse(text) : null };
}

const setSwitch = (on) => w.exec(`UPDATE settings SET value_json = '${on}' WHERE key = 'admin_updates'`);

/** Nothing reached Cloudflare and no lease was taken. */
function nothingChanged(what) {
  assert.equal(fake.calls.length, 0, `${what}: ${JSON.stringify(fake.calls.map((c) => c.path))}`);
  assert.equal(r2SizeIn(w.state, LEASE), null, `${what}: a lease was written`);
}

test("an owner API token without its own Cloudflare token never gets the remembered one, switch on or off", async () => {
  for (const on of [true, false]) {
    setSwitch(on);
    for (const body of [{}, { token: "" }, { token: "   " }]) {
      const r = await deploy({ bearer: OWNER_TOKEN, body });
      assert.equal(r.status, 400, `switch ${on}, ${JSON.stringify(body)}: ${r.text}`);
      assert.deepEqual(r.json, { error: "update.token_missing" });
      assert.ok(!r.text.includes(STORED));
    }
  }
  setSwitch(true);
  nothingChanged("API token, no pasted token");
});

test("a session write without this site's Origin is refused before any lease or Cloudflare call", async () => {
  for (const origin of [null, "https://evil.example"]) {
    const r = await deploy({ cookie: OWNER_SESSION, origin });
    assert.equal(r.status, 403, `origin ${origin}: ${r.text}`);
    assert.deepEqual(r.json, { error: "auth.forbidden" });
  }
  nothingChanged("CSRF");
});

// From here on the fake is reached.
test("an admin session may use the remembered token: it reaches Cloudflare as the bearer", async () => {
  const r = await deploy({ cookie: OWNER_SESSION });
  // The fake accepts no token yet, so Cloudflare refuses the remembered one.
  assert.equal(r.status, 400, r.text);
  assert.deepEqual(r.json, { error: "update.token_rejected" });
  assert.ok(fake.calls.length > 0, "no Cloudflare call");
  for (const c of fake.calls) assert.equal(c.headers.authorization, `Bearer ${STORED}`, c.path);
});

test("a deploy that stops after a Cloudflare write answers update.partial with the steps it did", async () => {
  fake.state.cf.token = STORED;
  fake.state.cf.jobs = true;
  try {
    // The fake has no route for the `<script>-jobs` upload: the deploy stops right after the D1 create.
    const r = await deploy({ cookie: OWNER_SESSION });
    assert.equal(r.status, 502, r.text);
    assert.deepEqual(r.json, { error: "update.partial", done: ["d1_created"] });
    assert.ok(fake.calls.some((c) => c.method === "POST" && c.path.endsWith("/d1/database")), "no D1 create");
    // The lease went back: a second deploy runs again instead of answering update.run_busy.
    const again = await deploy({ cookie: OWNER_SESSION });
    assert.deepEqual(again.json, { error: "update.partial", done: ["d1_created"] });
  } finally {
    fake.state.cf.token = null;
    fake.state.cf.jobs = false;
  }
});
