// The custom-css and custom-html plugins through the real Worker: only the owner reads or
// writes them, a value reaches every cached reader page as soon as it is saved, the admin's
// API answers it only as JSON, the size caps hold with plain errors, and switching the
// plugin off is the way back (docs/ARCHITECTURE.md, Plugins and options).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { seedSample, startWorker } from "./harness.mjs";

const T = Date.now();
const DAY = 86_400_000;
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const b64u = (buf) => Buffer.from(buf).toString("base64url");
const OWNER = b64u(randomBytes(32));
const WRITER = b64u(randomBytes(32));
const OWNER_TOKEN = `plb_${b64u(randomBytes(32))}`;

let w;
before(async () => {
  w = await startWorker();
  // The sample first: it empties the database, users included.
  await seedSample(w);
  w.exec(
    [
      `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (111, 'cc-olga', 'cc-olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}),
        (112, 'cc-will', 'cc-will', 'Will', 'writer', NULL, NULL, ${T}, ${T});`,
      `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES
        ('${sha256hex(OWNER)}', 111, ${T}, ${T + DAY}),
        ('${sha256hex(WRITER)}', 112, ${T}, ${T + DAY});`,
      `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (111, 'cli', '${sha256hex(OWNER_TOKEN)}', 'owner', ${T}, NULL, NULL);`,
    ].join("\n"),
  );
});
after(async () => {
  await w?.stop();
});

/** A session write must come from the site's own origin, which the sample sets. */
const siteOrigin = () => {
  const row = w.query("SELECT value_json FROM settings WHERE key = 'origin'")[0];
  return row ? JSON.parse(row.value_json) : w.url;
};

/** An API call as `session` (a session cookie) or with `token` (Authorization). */
async function call(method, path, { body, session = OWNER, token = null, raw = null } = {}) {
  const headers = { origin: siteOrigin() };
  if (token) headers.authorization = `Bearer ${token}`;
  else if (session) headers.cookie = `__Host-plumblog_session=${session}`;
  if (body !== undefined || raw !== null) headers["content-type"] = "application/json";
  const res = await fetch(w.url + path, { method, headers, body: raw ?? (body === undefined ? undefined : JSON.stringify(body)) });
  const text = await res.text();
  return { status: res.status, type: res.headers.get("content-type"), text, json: text ? JSON.parse(text) : null };
}
const enable = (name, on, opts) => call("PUT", `/api/v1/plugins/${name}`, { body: { enabled: on }, ...opts });
const setOption = (name, key, value, opts) => call("PUT", `/api/v1/plugins/${name}/options/${key}`, { body: { value }, ...opts });
const page = async (path = "/") => {
  const res = await fetch(w.url + path);
  return { cache: res.headers.get("x-plumblog-cache"), csp: res.headers.get("content-security-policy"), html: await res.text() };
};

test("a writer cannot read, change or switch the code plugins; the owner can", async () => {
  for (const name of ["custom-css", "custom-html"]) {
    for (const [method, path, body] of [
      ["GET", `/api/v1/plugins/${name}/options`],
      ["GET", `/api/v1/plugins/${name}/declarations?lang=en`],
      ["PUT", `/api/v1/plugins/${name}/options/${name === "custom-css" ? "css" : "head"}`, { value: "<script>x()</script>" }],
      ["DELETE", `/api/v1/plugins/${name}/options`],
      ["PUT", `/api/v1/plugins/${name}`, { enabled: true }],
    ]) {
      const r = await call(method, path, { body, session: WRITER });
      assert.equal(r.status, 403, `${method} ${path}: ${r.text}`);
      assert.equal(r.json.error, "auth.forbidden");
    }
    assert.equal((await call("GET", `/api/v1/plugins/${name}/options`)).status, 200);
  }
  // Nothing the writer tried was stored.
  assert.deepEqual((await call("GET", "/api/v1/plugins/custom-html/options")).json.options, {});
  const list = (await call("GET", "/api/v1/plugins", { session: WRITER })).json.plugins;
  assert.deepEqual(
    list.filter((p) => p.name.startsWith("custom-")).map((p) => [p.name, p.enabled]),
    [["custom-css", false], ["custom-html", false]],
  );
});

test("off or empty, the reader page is unchanged; set, the code reaches the cached page at once", async () => {
  const bare = await page("/");
  assert.equal((await page("/")).cache, "hit", "cached before any change");
  // Switched on but empty: same bytes.
  const on = await enable("custom-css", true);
  assert.equal(on.status, 204, on.text);
  assert.equal((await enable("custom-html", true)).status, 204);
  assert.equal((await page("/")).html, bare.html, "on and empty adds nothing");

  const css = "body{outline:3px solid rgb(1,2,3)} a::after{content:'</style><script>bad()</script>'}";
  const script = "<script>document.documentElement.dataset.custom='ran'</script>";
  assert.equal((await setOption("custom-css", "css", css)).status, 204);
  assert.equal((await setOption("custom-html", "tail", script)).status, 204);
  const now = await page("/");
  assert.equal(now.cache, "miss", "the option write replaced the cached copy");
  assert.ok(now.html.includes("<style>body{outline:3px solid rgb(1,2,3)} a::after{content:'<\\/style><script>bad()</script>'}</style>"), now.html);
  assert.ok(now.html.includes(`${script}\n</body>`), "custom HTML just before </body>");
  // The reader's script policy is made from the page's own markup, so the owner's inline code
  // is allowed by its hash (and a script inside the style text is not a script).
  const hash = (code) => `'sha256-${createHash("sha256").update(code).digest("base64")}'`;
  const code = "document.documentElement.dataset.custom='ran'";
  assert.ok(now.csp.includes(hash(code)), `the owner's script is allowed: ${now.csp}`);
  assert.ok(!bare.csp.includes(hash(code)), "and only once it is on the page");
  assert.ok(!now.csp.includes(hash("bad()")), "script text inside a style block is no script");
  assert.match(now.csp, /^frame-ancestors 'none'; object-src 'none'; base-uri 'self'; script-src 'self' /);
  assert.doesNotMatch(now.csp, /unsafe/);
  // Code the policy cannot cover (an inline event handler) gets the page no script policy,
  // never a page that silently stops working; the code is still on the page.
  const handler = '<button onclick="document.title=1">x</button>';
  assert.equal((await setOption("custom-html", "tail", handler)).status, 204);
  const skipped = await page("/");
  assert.ok(skipped.html.includes(handler), "the owner's markup is untouched");
  assert.doesNotMatch(skipped.csp, /script-src/, skipped.csp);
  assert.equal((await setOption("custom-html", "tail", script)).status, 204);

  // The admin's API gives the code back only as JSON text, never as a page.
  const opts = await call("GET", "/api/v1/plugins/custom-html/options");
  assert.match(opts.type, /^application\/json/);
  assert.equal(opts.json.options.tail, script);
  const shell = await fetch(`${w.url}/admin/settings/plugins`, { headers: { cookie: `__Host-plumblog_session=${OWNER}` } });
  const admin = await shell.text();
  assert.ok(!admin.includes("dataset.custom") && !admin.includes("rgb(1,2,3)"), "the admin page never carries it");
  assert.match(shell.headers.get("content-security-policy"), /script-src 'self';/, "the admin runs no inline script");

  // Recovery without the admin: an owner token switches it off, and the page is bare again.
  assert.equal((await enable("custom-html", false, { session: null, token: OWNER_TOKEN })).status, 204);
  assert.equal((await enable("custom-css", false, { session: null, token: OWNER_TOKEN })).status, 204);
  assert.equal((await page("/")).html, bare.html, "off: byte for byte the page without them");
});

test("size caps: 64K characters fit a code field, one more is refused; other options keep 8 KB", async () => {
  const fits = "a".repeat(65_536);
  assert.equal((await setOption("custom-css", "css", `/*${fits.slice(4)}*/`)).status, 204);
  const long = await setOption("custom-html", "head", `${fits}b`);
  assert.equal(long.status, 400, long.text);
  assert.deepEqual(long.json, { error: "input.invalid", field: "value" });
  // Another plugin's text option: a body over 8 KB is still too large before any check.
  const other = await setOption("back-to-top", "posts_only", "x".repeat(9000));
  assert.equal(other.status, 413, other.text);
  assert.equal(other.json.error, "api.body_too_large");
  // Counted in characters, not bytes: 65,536 four-byte emoji, written as JSON escapes (six
  // bytes each), still fit.
  const emoji = "\u{1F600}".repeat(32_768); // two UTF-16 units, one character each
  const wide = await call("PUT", "/api/v1/plugins/custom-html/options/start", { raw: JSON.stringify({ value: emoji + "\u1eef".repeat(32_768) }) });
  assert.equal(wide.status, 204, wide.text);
  const escaped = await call("PUT", "/api/v1/plugins/custom-html/options/start", { raw: `{"value":"${"\\u001f".repeat(65_536)}"}` });
  assert.equal(escaped.status, 204, escaped.text);
  // Past the route cap even for a code field.
  const huge = await setOption("custom-html", "head", "a".repeat(400 * 1024));
  assert.equal(huge.status, 413, huge.text);
  assert.ok(!("head" in (await call("GET", "/api/v1/plugins/custom-html/options")).json.options), "nothing stored");
});
