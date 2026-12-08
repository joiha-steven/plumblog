// First-run setup of a site installed with the Deploy to Cloudflare button
// (docs/decisions/2026-12-08-first-run-setup.md): no `blog setup`, so no setup code and no
// WEBHOOK_KEY / LIMIT_KEY secret. Three Workers, started one after another:
//   button: SETUP_SECRET strong, neither key secret, no Turnstile (what the button leaves).
//   weak:   SETUP_SECRET weak, plus a CLI setup code.
//   cli:    no SETUP_SECRET, both key secrets, a CLI setup code (a `blog setup` site).
import assert from "node:assert/strict";
import { createDecipheriv, createHash, createHmac, pbkdf2, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { promisify } from "node:util";

import { startWorker } from "./harness.mjs";

const pbkdf2Async = promisify(pbkdf2);
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const T = Date.now();
const SECRET = "kV9tq2Lw7xRb4Zp0MfQe8HjN";
const WEAK = "12345678901234567890";
const CODE = "cli-setup-code-0123456789";
const OWNER = { login: "Owner", slug: "owner", display_name: "The Owner" };
const PASSWORD = "owner pass 1";
const COOKIE = "__Host-plumblog_session";
const codeSeed = `INSERT INTO settings (key, value_json, updated_at) VALUES
  ('setup_code_hash', ${sq(JSON.stringify(sha256hex(CODE)))}, ${T}),
  ('setup_code_expires_at', '${T + 86_400_000}', ${T});`;
const workers = [];
let button, weak, cli, fresh;

before(async () => {
  const configs = [
    { vars: { SETUP_SECRET: SECRET, LIMIT_KEY: null, WEBHOOK_KEY: "" } },
    { vars: { SETUP_SECRET: WEAK, LIMIT_KEY: null, WEBHOOK_KEY: "" }, seedSql: codeSeed },
    { seedSql: codeSeed },
    // A button site nobody has called yet: no key row, nothing cached in its isolate.
    { vars: { SETUP_SECRET: SECRET, LIMIT_KEY: null, WEBHOOK_KEY: "" } },
  ];
  for (const c of configs) workers.push(await startWorker(c));
  [button, weak, cli, fresh] = workers;
});
after(async () => {
  await Promise.all(workers.map((w) => w.stop()));
});

/** One API call from `ip`, with the Worker's own origin on writes. */
async function api(w, method, path, { body, ip = "203.0.113.1", cookie } = {}) {
  const headers = { "cf-connecting-ip": ip, origin: w.url };
  if (cookie) headers.cookie = `${COOKIE}=${cookie}`;
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(w.url + path, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  const session = res.headers.getSetCookie().find((c) => c.startsWith(`${COOKIE}=`));
  return { status: res.status, text, json: text ? JSON.parse(text) : null, cookie: session?.match(/=([A-Za-z0-9_-]+);/)?.[1] };
}
const refused = (r, status, code) => {
  assert.equal(r.status, status, r.text);
  assert.deepEqual(r.json, { error: code });
};
/** The setup body for `code`, the password stretched with the site's id as the browser does. */
async function account(w, code, password = PASSWORD) {
  const { site_id } = (await api(w, "GET", "/api/auth/params")).json;
  const salt = `plumblog:${site_id}:${OWNER.login.toLowerCase()}`;
  const stretched = (await pbkdf2Async(password, salt, 600000, 32, "sha256")).toString("base64url");
  return { ...OWNER, code, password: stretched };
}
const users = (w) => w.query("SELECT COUNT(*) AS n FROM users")[0].n;
const setting = (w, key) => w.query(`SELECT value_json FROM settings WHERE key = ${sq(key)}`)[0]?.value_json;
const keyRows = (w) => w.query("SELECT name, value FROM generated_keys ORDER BY name");

test("a weak SETUP_SECRET is refused with its own message, whatever is sent, and creates nobody", async () => {
  for (const code of [WEAK, "anything-else-at-all"]) {
    refused(await api(weak, "POST", "/api/auth/setup", { body: await account(weak, code), ip: "198.51.100.1" }), 403, "setup.secret_weak");
  }
  assert.equal(users(weak), 0);
  assert.doesNotMatch(weak.log(), new RegExp(WEAK), "the secret is never logged");
  assert.match(weak.log(), /setup\.secret_weak: SETUP_SECRET refused/);
});

test("weak-secret refusals never lock: after 8 of them, the fixed secret claims at once", async () => {
  let w = await startWorker({ vars: { SETUP_SECRET: WEAK, LIMIT_KEY: null, WEBHOOK_KEY: "" } });
  try {
    for (let i = 0; i < 8; i++) {
      refused(await api(w, "POST", "/api/auth/setup", { body: await account(w, WEAK), ip: "198.51.100.9" }), 403, "setup.secret_weak");
    }
    // The owner sets a strong secret in the dashboard: a new version, the same database.
    await w.stop({ keepState: true });
    w = await startWorker({ state: w.state, vars: { SETUP_SECRET: SECRET, LIMIT_KEY: null, WEBHOOK_KEY: "" } });
    const r = await api(w, "POST", "/api/auth/setup", { body: await account(w, SECRET), ip: "198.51.100.9" });
    assert.equal(r.status, 201, r.text);
    assert.equal(users(w), 1);
  } finally {
    await w.stop();
  }
});

test("the CLI setup code keeps working beside a weak SETUP_SECRET", async () => {
  const r = await api(weak, "POST", "/api/auth/setup", { body: await account(weak, CODE), ip: "198.51.100.2" });
  assert.equal(r.status, 201, r.text);
  assert.equal(users(weak), 1);
  // A user exists: the secret path is closed, so even the weak message is gone.
  refused(await api(weak, "POST", "/api/auth/setup", { body: await account(weak, WEAK), ip: "198.51.100.3" }), 403, "setup.invalid");
});

test("without SETUP_SECRET only the CLI code works, and no key row is ever made", async () => {
  refused(await api(cli, "POST", "/api/auth/setup", { body: await account(cli, SECRET) }), 403, "setup.invalid");
  const r = await api(cli, "POST", "/api/auth/setup", { body: await account(cli, CODE) });
  assert.equal(r.status, 201, r.text);
  // The secrets exist: a sign-in attempt and a new webhook read them, never D1.
  refused(await api(cli, "POST", "/api/auth/login", { body: { login: "nobody", password: randomBytes(32).toString("base64url") } }), 401, "auth.invalid_credentials");
  const hook = await api(cli, "POST", "/api/v1/webhooks", { body: { url: "https://example.com/hook", events: ["post.published"] }, cookie: r.cookie });
  assert.equal(hook.status, 201, hook.text);
  assert.deepEqual(keyRows(cli), []);
  assert.equal(setting(cli, "origin"), undefined, "only a SETUP_SECRET claim writes the origin");
});

test("wrong secrets count like wrong codes: 5 lock the address, even for the right secret", async () => {
  const ip = "198.51.100.40";
  for (let i = 0; i < 5; i++) {
    refused(await api(button, "POST", "/api/auth/setup", { body: await account(button, `guess-${i}-${SECRET}`), ip }), 403, "setup.invalid");
  }
  refused(await api(button, "POST", "/api/auth/setup", { body: await account(button, SECRET), ip }), 429, "auth.locked");
  assert.equal(users(button), 0);
  assert.ok(button.query("SELECT COUNT(*) AS n FROM system_log WHERE kind = 'auth.sign_in_failed'")[0].n >= 5);
});

test("eight first requests at once end with one limiter key, and the limiter uses it", async () => {
  assert.deepEqual(keyRows(fresh), [], "no key before the first request");
  // A fresh name per request: each needs the key; whichever insert won, all agree.
  const all = await Promise.all(
    Array.from({ length: 8 }, (_, i) => api(fresh, "POST", "/api/auth/login", { body: { login: `n${i}`, password: randomBytes(32).toString("base64url") }, ip: `198.51.100.${60 + i}` })),
  );
  for (const r of all) refused(r, 401, "auth.invalid_credentials");
  const limit = keyRows(fresh);
  assert.deepEqual(limit.map((r) => r.name), ["LIMIT_KEY"], "exactly one key row");
  assert.match(limit[0].value, /^[0-9a-f]{64}$/);
  const epoch0 = createHmac("sha256", Buffer.from(limit[0].value, "hex")).update(Buffer.concat([Buffer.from("plumblog limit epoch "), Buffer.alloc(8)])).digest();
  for (let i = 0; i < 8; i++) {
    const want = createHmac("sha256", epoch0).update(`ip:198.51.100.${60 + i}`).digest("hex");
    assert.equal(fresh.query(`SELECT 1 FROM login_failures WHERE key_hash = ${sq(want)}`).length, 1, `request ${i} keyed by the one stored master`);
  }
});

/** The webhook signing secret sealed as `v1:<nonce>:<ciphertext+tag>` (AES-256-GCM), opened with `key` (base64). */
function openSealed(sealed, key) {
  const [v, nonce, ct] = sealed.split(":");
  assert.equal(v, "v1");
  const raw = Buffer.from(ct, "base64");
  const d = createDecipheriv("aes-256-gcm", Buffer.from(key, "base64"), Buffer.from(nonce, "base64"));
  d.setAuthTag(raw.subarray(raw.length - 16));
  return Buffer.concat([d.update(raw.subarray(0, raw.length - 16)), d.final()]);
}

let ownerCookie;
test("the right SETUP_SECRET creates the owner, with origin from that request; site_id kept", async () => {
  const siteId = setting(button, "site_id");
  assert.ok(siteId, "the page's params made the site id");
  assert.equal(setting(button, "origin"), undefined);
  const r = await api(button, "POST", "/api/auth/setup", { body: await account(button, SECRET), ip: "198.51.100.80" });
  assert.equal(r.status, 201, r.text);
  assert.equal(r.json.user.role, "owner");
  ownerCookie = r.cookie;
  assert.ok(ownerCookie);
  // https and the request's host; this test Worker answers on a local host, which keeps http
  // (crates/worker/src/api/auth/first_run.rs origin_for has the https cases).
  assert.equal(setting(button, "origin"), JSON.stringify(button.url));
  assert.equal(setting(button, "site_id"), siteId, "the id the password was stretched with");
  assert.doesNotMatch(r.text, new RegExp(SECRET));
  assert.doesNotMatch(button.log(), new RegExp(SECRET), "the secret is never logged");
});

test("a second claim is refused even with the right secret, and changes nothing", async () => {
  refused(await api(button, "POST", "/api/auth/setup", { body: { ...(await account(button, SECRET)), login: "Second", slug: "second" }, ip: "198.51.100.81" }), 403, "setup.invalid");
  assert.equal(users(button), 1);
  assert.equal(setting(button, "origin"), JSON.stringify(button.url), "no later request moves the origin");
});

test("sign-in works without Turnstile (no secret, no widget)", async () => {
  const params = (await api(button, "GET", "/api/auth/params")).json;
  assert.equal(params.turnstile_site_key, null);
  assert.equal(params.setup_required, false);
  const body = await account(button, "x");
  const r = await api(button, "POST", "/api/auth/login", { body: { login: OWNER.login, password: body.password }, ip: "198.51.100.82" });
  assert.equal(r.status, 200, r.text);
  for (const page of ["/admin/setup", "/admin/login"]) assert.equal((await fetch(button.url + page)).status, 200, page);
});

test("generated keys never leave the Worker: no API route, MCP tool or export returns them", async () => {
  // Two webhooks at once: both seal under one WEBHOOK_KEY made for the first.
  const made = await Promise.all([1, 2].map((n) => api(button, "POST", "/api/v1/webhooks", { body: { url: `https://example.com/h${n}`, events: ["post.published"] }, cookie: ownerCookie })));
  for (const r of made) assert.equal(r.status, 201, r.text);
  const rows = keyRows(button);
  assert.deepEqual(rows.map((r) => r.name), ["LIMIT_KEY", "WEBHOOK_KEY"]);
  assert.equal(Buffer.from(rows[1].value, "base64").length, 32);
  // Both secrets open with the one stored key: neither was sealed under a key that lost the race.
  for (const r of made) {
    const sealed = button.query(`SELECT secret FROM webhooks WHERE id = ${Number(r.json.id)}`)[0].secret;
    const shown = Buffer.from(r.json.secret.replace(/^whsec_/, ""), "base64");
    assert.deepEqual(openSealed(sealed, rows[1].value), shown, `webhook ${r.json.id}`);
  }
  const values = rows.map((r) => r.value);
  const leaks = (text) => values.filter((v) => text.includes(v) || text.includes(v.toUpperCase()));
  // Every GET route without a path parameter, as the owner (the export reads among them).
  const ref = (await api(button, "GET", "/api/v1/reference", { cookie: ownerCookie })).json;
  const reads = ref.routes.filter((r) => r.method === "GET" && !r.path.includes("{")).map((r) => r.path);
  assert.ok(reads.includes("/api/v1/settings") && reads.length > 10, reads.join(" "));
  for (const path of [...reads, "/api/auth/params", "/api/auth/me", "/api/v1/settings?all=1"]) {
    const r = await api(button, "GET", path, { cookie: ownerCookie });
    assert.deepEqual(leaks(r.text), [], path);
  }
  // Every MCP tool that takes no required argument, with an owner token.
  const token = `plb_${randomBytes(32).toString("base64url")}`;
  button.exec(`INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 'leak', ${sq(sha256hex(token))}, 'owner', ${T}, NULL, NULL);`);
  const mcp = async (method, params) => {
    const res = await fetch(`${button.url}/mcp`, {
      method: "POST",
      headers: { authorization: `Bearer ${token}`, "content-type": "application/json", accept: "application/json, text/event-stream" },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, ...(params ? { params } : {}) }),
    });
    return res.text();
  };
  const listed = await mcp("tools/list");
  const tools = JSON.parse(listed).result?.tools;
  assert.ok(tools, listed);
  const bare = tools.filter((t) => !(t.inputSchema?.required ?? []).length && !/delete|trash|revoke|publish|create|update|put|set|add|remove|rotate|clean|upload/i.test(t.name));
  assert.ok(bare.length > 3, tools.map((t) => t.name).join(" "));
  for (const t of bare) assert.deepEqual(leaks(await mcp("tools/call", { name: t.name, arguments: {} })), [], t.name);
});

// `blog setup owner` (crates/cli/src/owner.rs): a code it stored itself, then this one request
// with the configured site origin as `Origin` (not the address dialled), and no browser.
test("blog setup owner's request creates the owner once, and its password signs in", async () => {
  const ORIGIN = "https://blog.example";
  const CLI_PASSWORD = "correct horse battery";
  const w = await startWorker({ seedSql: `${codeSeed}
    INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', ${sq(JSON.stringify(ORIGIN))}, ${T}), ('site_id', '"site-1"', ${T});` });
  try {
    const post = async (path, body, ip, origin = ORIGIN) => {
      const res = await fetch(w.url + path, {
        method: "POST",
        headers: { "cf-connecting-ip": ip, origin, "content-type": "application/json" },
        body: JSON.stringify(body),
      });
      const text = await res.text();
      return { status: res.status, text, json: text ? JSON.parse(text) : null };
    };
    // The value the Rust CLI's own unit test pins for this site id, login and password.
    const login = "\u00dcnal Owner";
    const stretched = (await pbkdf2Async(CLI_PASSWORD, "plumblog:site-1:\u00fcnal owner", 600000, 32, "sha256")).toString("base64url");
    assert.equal(stretched, "ckHgsSDWB0R4OIaW8GXRYuZ8Y_CywCPYpKxIj6MdeaA");
    const body = { code: CODE, login, slug: "\u00fcnal-owner", display_name: login, password: stretched };

    refused(await post("/api/auth/setup", body, "198.51.100.20", w.url), 403, "auth.forbidden");
    refused(await post("/api/auth/setup", { ...body, code: "WRONG-CODE0-00000-00000" }, "198.51.100.21"), 403, "setup.invalid");
    assert.equal(users(w), 0);

    const made = await post("/api/auth/setup", body, "198.51.100.22");
    assert.equal(made.status, 201, made.text);
    assert.equal(users(w), 1);
    assert.equal(w.query("SELECT role FROM users")[0].role, "owner");

    // A second run, even with the same code, creates nobody.
    refused(await post("/api/auth/setup", { ...body, login: "other", slug: "other" }, "198.51.100.23"), 403, "setup.invalid");
    assert.equal(users(w), 1);
    // What the sign-in page sends for the same password.
    const signed = await post("/api/auth/login", { login, password: stretched }, "198.51.100.24");
    assert.equal(signed.status, 200, signed.text);
    for (const secret of [CODE, CLI_PASSWORD, stretched]) assert.ok(!w.log().includes(secret), "a secret reached the log");
  } finally {
    await w.stop();
  }
});
