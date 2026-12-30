// Demo mode (docs/decisions/2026-12-06-demo-mode.md): with DEMO_MODE on, the writer `demo` reads
// the whole admin as an owner and is refused on every write; no real secret reaches it; one
// visitor's wrong passwords cannot lock the shared account. Without the flag the account does not
// exist (no sign-in, no session), and its API tokens are refused in both modes.
import assert from "node:assert/strict";
import { createHash, pbkdf2, pbkdf2Sync, randomBytes } from "node:crypto";
import { after, before, describe, test } from "node:test";
import { promisify } from "node:util";

import { seedSample, startWorker, startWorkers } from "./harness.mjs";
import { PASSWORD, PASSWORD_HASH } from "./owner-proof.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const SITE = "demo-site-id-0001";
const PHRASE = "open sesame, nothing is saved";
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const b64u = (buf) => Buffer.from(buf).toString("base64url");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const stretch = (login, password) =>
  promisify(pbkdf2)(password, `plumblog:${SITE}:${login.toLowerCase()}`, 600000, 32, "sha256").then(b64u);
const serverHash = (stretched) => {
  const salt = randomBytes(16);
  return `p1$1000$${b64u(salt)}$${b64u(pbkdf2Sync(Buffer.from(stretched, "base64url"), salt, 1000, 32, "sha256"))}`;
};

// Real values the demo must never show: each sits where a site keeps a secret.
const CANARY = {
  turnstile: "0xCANARY-TURNSTILE-KEY",
  setting: "CANARY-SETTING-VALUE",
  hook: "https://hooks.canary-example.net/CANARY-HOOK-PATH",
  hookSecret: "whsec_CANARY_HOOK_SECRET",
  option: "CANARY-PLUGIN-OPTION",
  themeOption: "CANARY-THEME-OPTION",
};
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const SESSIONS = { owner: randomBytes(32).toString("base64url"), demo: randomBytes(32).toString("base64url"), wendy: randomBytes(32).toString("base64url") };
const INVITE = "demo-invite-code-0123456789";

let on; // DEMO_MODE=1
let off; // same data, no flag
let claim; // flag on, no demo account yet, one writer invite

async function seed(w, withFlag) {
  await seedSample(w);
  const stretched = await stretch("demo", PHRASE);
  w.exec(`INSERT INTO settings (key, value_json, updated_at) VALUES
      ('site_id', ${sq(JSON.stringify(SITE))}, ${T}),
      ('turnstile_site_key', ${sq(JSON.stringify(CANARY.turnstile))}, ${T}),
      ('billing_api_key', ${sq(JSON.stringify(CANARY.setting))}, ${T})
      ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;
    INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
      (201, 'dm-owner', 'dm-owner', 'Owner', 'owner', ${PASSWORD_HASH}, NULL, ${T}, ${T}),
      (202, 'demo', 'demo', 'Demo', 'writer', ${sq(serverHash(stretched))}, NULL, ${T}, ${T}),
      (203, 'wendy', 'wendy', 'Wendy', 'writer', ${sq(serverHash(await stretch("wendy", "wendy pass")))}, NULL, ${T}, ${T});
    INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES
      (${sq(sha256hex(SESSIONS.owner))}, 201, ${T}, ${T + DAY}),
      (${sq(sha256hex(SESSIONS.demo))}, 202, ${T}, ${T + DAY}),
      (${sq(sha256hex(SESSIONS.wendy))}, 203, ${T}, ${T + DAY});
    INSERT INTO webhooks (id, url, events, secret, enabled, created_at) VALUES
      (1, ${sq(CANARY.hook)}, 'post.published', ${sq(CANARY.hookSecret)}, 1, ${T});
    INSERT INTO extension_options (owner_kind, owner_id, key, value_json, updated_at) VALUES
      ('plugin', 'custom-html', 'head_html', ${sq(JSON.stringify(CANARY.option))}, ${T}),
      ('theme', 'spring', 'canary_key', ${sq(JSON.stringify(CANARY.themeOption))}, ${T});
    INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
      (51, 202, 'demo-token', ${sq(sha256hex(TOKEN))}, 'writer', ${T}, NULL, NULL);`);
  void withFlag;
}

before(async () => {
  // One at a time (harness.mjs startWorkers): concurrent cold starts on CI miss the ready window, as limit-key.test.mjs found.
  [on, off] = await startWorkers([{ vars: { DEMO_MODE: "1", DEMO_PASSWORD: PHRASE } }, { vars: { DEMO_PASSWORD: PHRASE } }]);
  claim = await startWorker({ vars: { DEMO_MODE: "1" } });
  await Promise.all([seed(on, true), seed(off, false)]);
  await seedSample(claim);
  claim.exec(`INSERT INTO settings (key, value_json, updated_at) VALUES ('site_id', ${sq(JSON.stringify(SITE))}, ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;
    INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
      (301, 'cl-owner', 'cl-owner', 'Owner', 'owner', NULL, NULL, ${T}, ${T});
    INSERT INTO invites (code_hash, role, created_by, created_at, expires_at) VALUES
      (${sq(sha256hex(INVITE))}, 'writer', 301, ${T}, ${T + DAY}),
      (${sq(sha256hex(INVITE + "2"))}, 'writer', 301, ${T}, ${T + DAY}),
      (${sq(sha256hex(INVITE + "owner"))}, 'owner', 301, ${T}, ${T + DAY});`);
});
after(async () => {
  await Promise.all([on?.stop(), off?.stop(), claim?.stop()]);
});

async function call(w, method, path, { as, body, ip = "203.0.113.9", raw } = {}) {
  const row = w.query("SELECT value_json FROM settings WHERE key = 'origin'")[0];
  const headers = { origin: row ? JSON.parse(row.value_json) : w.url, "cf-connecting-ip": ip };
  if (as) headers.cookie = `${COOKIE}=${SESSIONS[as]}`;
  let payload;
  if (raw) {
    headers["content-type"] = "image/png";
    payload = raw;
  } else if (body !== undefined) {
    headers["content-type"] = "application/json";
    payload = JSON.stringify(body);
  }
  const res = await fetch(w.url + path, { method, headers, body: payload });
  const text = await res.text();
  let json = null;
  try {
    json = JSON.parse(text);
  } catch {}
  return { status: res.status, text, json, cookies: res.headers.getSetCookie() };
}

/** Every table's row count: a refused write must leave all of it as it was. */
function counts(w) {
  const tables = w.query("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '%_fts%' AND name NOT LIKE '_cf_%' AND name NOT LIKE 'd1_%'");
  return Object.fromEntries(tables.map(({ name }) => [name, w.query(`SELECT COUNT(*) AS n FROM "${name}"`)[0].n]));
}

/** A path with its `{name}` segments filled in. */
const fill = (path) =>
  path
    .replace("{key}", "origin")
    .replace("{name}", "custom-html")
    .replace("{size}", "180")
    .replace(/\{[a-z_]+\}/g, "1");

async function routes(w) {
  const r = await call(w, "GET", "/api/v1/reference", { as: "owner" });
  assert.equal(r.status, 200);
  return r.json.routes;
}

describe("the demo role", () => {
  test("signs in with the published password as an owner-reading demo account", async () => {
    const r = await call(on, "POST", "/api/auth/login", { body: { login: "demo", password: await stretch("demo", PHRASE) } });
    assert.equal(r.status, 200, r.text);
    assert.equal(r.json.user.role, "owner", "the answer shows the role it acts with");
    const cookie = r.cookies.find((c) => c.startsWith(`${COOKIE}=`)).split(";")[0].slice(COOKIE.length + 1);
    SESSIONS.fresh = cookie;
    const me = await call(on, "GET", "/api/v1/me", { as: "fresh" });
    assert.equal(me.status, 200);
  });

  test("reads everything an owner reads", async () => {
    for (const path of ["/api/v1/settings", "/api/v1/users", "/api/v1/log", "/api/v1/webhooks", "/api/v1/plugins/custom-html/options", "/api/v1/posts", "/api/v1/media", "/api/auth/tokens"]) {
      const r = await call(on, "GET", path, { as: "demo" });
      assert.equal(r.status, 200, `${path}: ${r.status} ${r.text.slice(0, 120)}`);
    }
  });

  test("is refused on every write route, and nothing changes", async () => {
    const list = await routes(on);
    const writes = list.filter((r) => r.method !== "GET");
    assert.ok(writes.length > 30, `only ${writes.length} write routes in the reference`);
    const before = counts(on);
    for (const r of writes) {
      const png = r.path.includes("icons") || r.path.includes("media") ? Buffer.from("89504e470d0a1a0a", "hex") : undefined;
      const res = await call(on, r.method, fill(r.path), { as: "demo", body: png ? undefined : {}, raw: png });
      assert.equal(res.status, 403, `${r.method} ${r.path}: ${res.status} ${res.text.slice(0, 120)}`);
      assert.equal(res.json?.error, "demo.read_only", `${r.method} ${r.path}`);
    }
    for (const [method, path] of [
      ["POST", "/api/auth/tokens"],
      ["POST", "/api/auth/password"],
      ["PATCH", "/api/auth/me"],
      ["POST", "/api/auth/logout/others"],
      ["POST", "/api/auth/passkey/register/options"],
      ["DELETE", "/api/auth/tokens/1"],
      ["DELETE", "/api/auth/passkey/1"],
      ["POST", "/api/auth/two-step/setup"],
      ["POST", "/api/auth/two-step/enable"],
      ["POST", "/api/auth/two-step/recovery"],
      ["POST", "/api/auth/two-step/disable"],
    ]) {
      const res = await call(on, method, path, { as: "demo", body: {} });
      assert.equal(res.json?.error, "demo.read_only", `${method} ${path}: ${res.text.slice(0, 120)}`);
    }
    assert.deepEqual(counts(on), before, "a refused write changed a table");
  });

  test("without the flag the demo account does not exist: its password and its session open nothing", async () => {
    const login = await call(off, "POST", "/api/auth/login", { body: { login: "demo", password: await stretch("demo", PHRASE) } });
    assert.equal(login.status, 401, login.text);
    assert.equal(login.json.error, "auth.invalid_credentials");
    assert.equal(login.cookies.find((c) => c.startsWith(`${COOKIE}=`)), undefined, "no session was made");
    for (const path of ["/api/v1/me", "/api/v1/posts", "/api/v1/log"]) {
      const r = await call(off, "GET", path, { as: "demo" });
      assert.equal(r.status, 401, `${path} with a demo session: ${r.status}`);
    }
    const write = await call(off, "POST", "/api/v1/tags", { as: "demo", body: { name: "t" } });
    assert.equal(write.status, 401);
    // Another writer on the same site is untouched by the rule.
    const wendy = await call(off, "POST", "/api/auth/login", { body: { login: "wendy", password: await stretch("wendy", "wendy pass") } });
    assert.equal(wendy.status, 200, wendy.text);
  });

  test("a token of the demo account is refused on /api/v1 and /mcp, flag on or off", async () => {
    for (const [name, w] of [["on", on], ["off", off]]) {
      const headers = { origin: w.url, authorization: `Bearer ${TOKEN}`, "content-type": "application/json" };
      for (const [method, path] of [["GET", "/api/v1/posts"], ["POST", "/api/v1/tags"], ["GET", "/api/v1/me"]]) {
        const res = await fetch(w.url + path, { method, headers, body: method === "POST" ? JSON.stringify({ name: "x" }) : undefined });
        const text = await res.text();
        assert.equal(res.status, 403, `${name} ${method} ${path}: ${text}`);
        assert.equal(JSON.parse(text).error, "demo.read_only");
      }
      const { origin: _o, ...bare } = headers; // /mcp refuses a foreign Origin before it reads the token
      const mcp = await fetch(w.url + "/mcp", { method: "POST", headers: bare, body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/list" }) });
      const text = await mcp.text();
      assert.ok(mcp.status >= 400, `${name} /mcp: ${mcp.status}`);
      assert.ok(text.includes("demo.read_only"), `${name} /mcp: ${text}`);
    }
  });

  test("a demo session can still finish another account's two-step sign-in", async () => {
    // Signing in from a browser that holds a demo session (the owner on the demo site): the code
    // step is reached, not refused as a demo write. An unknown challenge is the route's own answer.
    const r = await call(on, "POST", "/api/auth/login/two-step", { as: "demo", body: { challenge: "x".repeat(43), code: "123456" }, ip: "203.0.113.77" });
    assert.equal(r.status, 401, r.text);
    assert.equal(r.json?.error, "auth.two_step_expired");
  });

  test("a demo session can still sign out", async () => {
    const out = await call(on, "POST", "/api/auth/logout", { as: "fresh" });
    assert.equal(out.status, 204, out.text);
  });
});

describe("the editor preview", () => {
  test("a demo session previews a draft, channel and all: it stores nothing, so it is not a write", async () => {
    const row = on.query("SELECT value_json FROM settings WHERE key = 'origin'")[0];
    const before = counts(on);
    const res = await fetch(on.url + "/api/preview", {
      method: "POST",
      headers: { origin: row ? JSON.parse(row.value_json) : on.url, cookie: `${COOKIE}=${SESSIONS.demo}`, "content-type": "application/x-www-form-urlencoded", "cf-connecting-ip": "203.0.113.9" },
      body: new URLSearchParams({ title: "Try", body: "Typed by a visitor.", nonce: "0123456789abcdef0123456789abcdef" }).toString(),
    });
    assert.equal(res.status, 200);
    assert.match(res.headers.get("content-security-policy"), /^sandbox allow-scripts;/);
    const html = await res.text();
    assert.match(html, /Typed by a visitor\./);
    assert.match(html, /var N="0123456789abcdef0123456789abcdef"/);
    assert.deepEqual(counts(on), before);
  });
});

describe("the published sign-in", () => {
  test("params carry the demo login and password while the flag and the password are both set", async () => {
    const r = await call(on, "GET", "/api/auth/params");
    assert.equal(r.json.demo_login, "demo");
    assert.equal(r.json.demo_password, PHRASE);
  });

  test("a password without the flag is never published", async () => {
    const r = await call(off, "GET", "/api/auth/params");
    assert.equal("demo_login" in r.json, false);
    assert.ok(!r.text.includes(PHRASE));
  });
});

describe("the name demo is reserved", () => {
  const account = async (code, login) => ({
    code,
    login,
    slug: `${login}-x`,
    display_name: "X",
    password: await stretch(login, "some pass 123"),
  });

  test("nobody renames themself to demo, flag on or off", async () => {
    for (const [name, w] of [["on", on], ["off", off]]) {
      const r = await call(w, "PATCH", "/api/auth/me", { as: "wendy", body: { login: "Demo" } });
      assert.equal(r.status, 400, `${name}: ${r.text}`);
      assert.equal(r.json.field, "login");
      assert.equal(w.query("SELECT login FROM users WHERE id = 203")[0].login, "wendy");
    }
  });

  test("setup and an owner reset refuse it", async () => {
    const setup = await call(off, "POST", "/api/auth/setup", { body: await account("whatever-code", "demo") });
    assert.equal(setup.status, 400, setup.text);
    assert.equal(setup.json.field, "login");
    const reset = await call(off, "POST", "/api/auth/reset", { body: await account("whatever-code", "demo") });
    assert.equal(reset.status, 400, reset.text);
  });

  test("an invite cannot take it while the flag is off", async () => {
    off.exec(`INSERT INTO invites (code_hash, role, created_by, created_at, expires_at) VALUES (${sq(sha256hex(INVITE))}, 'writer', 201, ${T}, ${T + DAY});`);
    const r = await call(off, "POST", "/api/auth/invite/accept", { body: await account(INVITE, "demo") });
    assert.equal(r.status, 400, r.text);
    assert.equal(r.json.field, "login");
    assert.equal(off.query("SELECT COUNT(*) AS n FROM invites WHERE used_at IS NOT NULL")[0].n, 0, "the invite is still unused");
  });

  test("an owner invite cannot take it either, flag on", async () => {
    const r = await call(claim, "POST", "/api/auth/invite/accept", { body: await account(INVITE + "owner", "demo") });
    assert.equal(r.status, 400, r.text);
    assert.equal(r.json.field, "login");
    assert.equal(claim.query("SELECT COUNT(*) AS n FROM users WHERE lower(login) = 'demo'")[0].n, 0);
  });

  test("the demo account cannot be promoted to owner", async () => {
    const r = await call(on, "PUT", "/api/v1/users/202/role", { as: "owner", body: { role: "owner" } });
    assert.equal(r.status, 400, r.text);
    assert.equal(r.json.field, "role");
    assert.equal(on.query("SELECT role FROM users WHERE id = 202")[0].role, "writer");
    // Anyone else can still be promoted by an owner.
    const other = await call(on, "PUT", "/api/v1/users/203/role", { as: "owner", body: { role: "owner", current_password: PASSWORD } });
    assert.equal(other.status, 200, other.text);
  });

  test("with the flag on an owner's writer invite makes the demo account, and nothing else does", async () => {
    const r = await call(claim, "POST", "/api/auth/invite/accept", { body: await account(INVITE, "demo") });
    assert.equal(r.status, 201, r.text);
    assert.equal(claim.query("SELECT role FROM users WHERE login = 'demo'")[0].role, "writer");
    const cookie = r.cookies.find((c) => c.startsWith(`${COOKIE}=`)).split(";")[0].slice(COOKIE.length + 1);
    SESSIONS.claimed = cookie;
    assert.equal((await call(claim, "GET", "/api/v1/log", { as: "claimed" })).status, 200, "it is the demo role");
    const w = await call(claim, "POST", "/api/v1/tags", { as: "claimed", body: { name: "t" } });
    assert.equal(w.json.error, "demo.read_only");
    const again = await call(claim, "POST", "/api/auth/invite/accept", { body: await account(INVITE + "2", "DEMO") });
    assert.notEqual(again.status, 201);
  });
});

describe("the demo bar", () => {
  test("shows only while DEMO_MODE is set, even with the plugin switched on", async () => {
    for (const w of [on, off]) w.exec(`INSERT INTO plugins (id, enabled, disabled_reason, updated_at) VALUES ('demo-bar', 1, NULL, ${T}) ON CONFLICT (id) DO UPDATE SET enabled = 1;`);
    const shownRes = await fetch(on.url + "/");
    const shown = await shownRes.text();
    assert.ok(shown.includes('class="demo-bar"'), "flag on: the bar is there");
    // The plugin declares github.com as a host: the page's script policy allows it, and the
    // hosts comment the renderer ends the page with is never served.
    assert.match(shownRes.headers.get("content-security-policy"), /script-src [^;]*https:\/\/github\.com/);
    assert.ok(!shown.includes("pb-script-hosts"), "the hosts comment is removed");
    const hidden = await (await fetch(off.url + "/")).text();
    assert.ok(!hidden.includes("demo-bar"), "flag off: no bar and no stylesheet");
    const zero = await startWorker({ vars: { DEMO_MODE: "0" } });
    try {
      await seedSample(zero);
      zero.exec(`INSERT INTO plugins (id, enabled, disabled_reason, updated_at) VALUES ('demo-bar', 1, NULL, ${T}) ON CONFLICT (id) DO UPDATE SET enabled = 1;`);
      assert.ok(!(await (await fetch(zero.url + "/")).text()).includes("demo-bar"), "DEMO_MODE=0: off, no bar");
    } finally {
      await zero.stop();
    }
  });
});

describe("secrets", () => {
  /** Every readable route as `who`, text of all answers. */
  async function everything(w, who) {
    const bodies = [];
    for (const r of (await routes(w)).filter((x) => x.method === "GET")) {
      const res = await call(w, "GET", fill(r.path) + (r.path.includes("{") ? "" : "?limit=100"), { as: who });
      bodies.push([r.path, res.text]);
    }
    for (const p of ["/api/v1/webhooks", "/api/v1/plugins/custom-html/options", "/api/v1/themes/spring/options", "/api/v1/settings", "/api/auth/tokens", "/api/auth/me"]) {
      bodies.push([p, (await call(w, "GET", p, { as: who })).text]);
    }
    return bodies;
  }

  test("the owner sees the real values, so the canaries are really in the answers", async () => {
    const text = (await everything(on, "owner")).map(([, b]) => b).join("\n");
    for (const [k, v] of Object.entries(CANARY)) {
      if (k === "hookSecret") continue; // never in an answer, for anyone
      assert.ok(text.includes(v), `${k} is not served to the owner, the test proves nothing`);
    }
  });

  test("no real secret appears in any demo answer; samples stand in", async () => {
    const all = await everything(on, "demo");
    for (const [path, body] of all) {
      for (const [k, v] of Object.entries(CANARY)) assert.ok(!body.includes(v), `${k} leaked in ${path}`);
    }
    const by = Object.fromEntries(all);
    assert.match(by["/api/v1/webhooks"], /https:\/\/example\.com\/hooks\/sample/);
    assert.match(by["/api/v1/settings"], /1x00000000000000000000AA/);
    assert.match(by["/api/v1/plugins/custom-html/options"], /sample-value/);
    assert.match(by["/api/v1/themes/spring/options"], /sample-value/);
  });
});

describe("sign-in limiter", () => {
  const wrong = () => b64u(randomBytes(32));
  const attempt = (w, ip, login, password) => call(w, "POST", "/api/auth/login", { ip, body: { login, password } });

  test("one visitor's wrong passwords lock only that visitor's address", async () => {
    const good = await stretch("demo", PHRASE);
    let last;
    for (let i = 0; i < 7; i++) last = await attempt(on, "198.51.100.50", "demo", wrong());
    assert.equal(last.json.error, "auth.locked", "the guesser's own address is locked");
    const other = await attempt(on, "198.51.100.51", "demo", good);
    assert.equal(other.status, 200, `another visitor is locked out: ${other.text}`);
    const sameLogin = await attempt(on, "198.51.100.52", "DEMO", good);
    assert.equal(sameLogin.status, 200, "case does not matter");
  });

  test("control: any other login is still locked for everyone by its own failures", async () => {
    const good = await stretch("wendy", "wendy pass");
    for (let i = 0; i < 7; i++) await attempt(on, "198.51.100.60", "wendy", wrong());
    const other = await attempt(on, "198.51.100.61", "wendy", good);
    assert.equal(other.json.error, "auth.locked");
  });

  test("without the flag the demo login is locked like any other", async () => {
    for (let i = 0; i < 7; i++) await attempt(off, "198.51.100.70", "demo", wrong());
    const other = await attempt(off, "198.51.100.71", "demo", await stretch("demo", PHRASE));
    assert.equal(other.json.error, "auth.locked");
  });
});
