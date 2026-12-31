// MCP at POST /mcp over HTTP against the real Worker (issue #14): transport refusals, JSON-RPC
// shape, tools generated from the /api/v1 table and run through the same dispatch (permissions,
// conflicts), and the guides as resources.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { cpSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { after, before, describe, test } from "node:test";

import { ASSETS_DIR, startWorker } from "./harness.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const b64u = (buf) => Buffer.from(buf).toString("base64url");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const newSecret = () => `plb_${b64u(randomBytes(32))}`;
// crates/model MCP_MAX_BODY: the larger of MAX_POST_REQUEST (3 x 160 KiB) and
// MAX_CODE_OPTION_BODY (6 x 65,536 + 1 KiB), + 4 KiB.
const MCP_MAX_BODY = Math.max(3 * 160 * 1024, 6 * 65_536 + 1024) + 4 * 1024;

const TOK = {
  owner: newSecret(),
  read: newSecret(),
  writer: newSecret(),
  // The owner's own token, capped to writer scope: scope, not the user's role, decides.
  ownerWriter: newSecret(),
  expired: newSecret(),
  revoked: newSecret(),
  disabled: newSecret(),
};
const SESSION = b64u(randomBytes(32));

let w;
before(async () => {
  const seed = [
    `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
      (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}),
      (2, 'will', 'will', 'Will', 'writer', NULL, NULL, ${T}, ${T}),
      (3, 'dora', 'dora', 'Dora', 'writer', NULL, ${T}, ${T}, ${T});`,
    `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES
      (${sq(sha256hex(SESSION))}, 1, ${T}, ${T + 29 * DAY});`,
    `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
      (1, 'owner', ${sq(sha256hex(TOK.owner))}, 'owner', ${T}, NULL, NULL),
      (1, 'reader', ${sq(sha256hex(TOK.read))}, 'read', ${T}, NULL, NULL),
      (1, 'owner-writer', ${sq(sha256hex(TOK.ownerWriter))}, 'writer', ${T}, NULL, NULL),
      (2, 'writer', ${sq(sha256hex(TOK.writer))}, 'writer', ${T}, NULL, NULL),
      (2, 'expired', ${sq(sha256hex(TOK.expired))}, 'writer', ${T - 2 * DAY}, ${T - DAY}, NULL),
      (2, 'revoked', ${sq(sha256hex(TOK.revoked))}, 'writer', ${T}, NULL, ${T}),
      (3, 'disabled', ${sq(sha256hex(TOK.disabled))}, 'writer', ${T}, NULL, NULL);`,
  ].join("\n");
  w = await startWorker({ seedSql: seed });
});

after(async () => {
  await w?.stop();
});

/** One POST /mcp. `body` is sent as is when a string. `bearer: null` sends no token. */
async function post(body, { bearer = TOK.owner, headers = {}, method = "POST" } = {}) {
  const h = { "content-type": "application/json", accept: "application/json, text/event-stream", ...headers };
  if (bearer) h.authorization = `Bearer ${bearer}`;
  const payload = body === undefined ? undefined : typeof body === "string" ? body : JSON.stringify(body);
  const res = await fetch(`${w.url}/mcp`, { method, headers: h, body: payload });
  const text = await res.text();
  return { status: res.status, headers: res.headers, text, json: text ? JSON.parse(text) : null };
}

let nextId = 1;
const rpc = (method, params, opts) => post({ jsonrpc: "2.0", id: nextId++, method, ...(params ? { params } : {}) }, opts);
const callTool = (name, args, opts) => rpc("tools/call", { name, arguments: args }, opts);

/** A transport refusal: HTTP status and a JSON-RPC error with no id. */
function assertRefused(r, status, code, error) {
  assert.equal(r.status, status, r.text);
  assert.equal(r.json.jsonrpc, "2.0");
  assert.equal(r.json.id, null);
  assert.equal(r.json.error.code, code);
  assert.equal(r.json.error.data.error, error);
}

/** A tool result. */
function result(r) {
  assert.equal(r.status, 200, r.text);
  assert.equal(r.json.error, undefined, r.text);
  const res = r.json.result;
  assert.equal(JSON.stringify(res.structuredContent), JSON.stringify(JSON.parse(res.content[0].text)));
  assert.equal(res.content[0].type, "text");
  return res;
}

const newPost = (slug) => ({ lang: "en", slug, title: `Title ${slug}`, markdown: `Body of ${slug}.` });

// First in the file: the mark sticks for the isolate once the module has loaded.
describe("mcp guides module", () => {
  const loaded = (headers) => headers.get("x-plumblog-guides");

  test("only a resource call loads it: reader pages, initialize and tools do not", async () => {
    for (const path of ["/", "/no-such-post", "/search?q=a", "/feed.xml", "/healthz"]) {
      const res = await fetch(`${w.url}${path}`);
      await res.text();
      assert.equal(loaded(res.headers), null, `${path} loaded the guides`);
    }
    const hello = await rpc("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "t", version: "1" } });
    assert.equal(loaded(hello.headers), null, "initialize loaded the guides");
    assert.equal(loaded((await rpc("tools/list")).headers), null, "tools/list loaded the guides");
    const list = await rpc("resources/list");
    assert.ok(list.json.result.resources.length > 0, list.text);
    assert.equal(loaded(list.headers), "loaded", "the mark works");
  });
});

describe("mcp transport", () => {
  test("initialize negotiates the version", async () => {
    const r = await rpc("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "t", version: "1" } });
    assert.equal(r.status, 200, r.text);
    assert.match(r.headers.get("content-type"), /^application\/json/);
    assert.equal(r.headers.get("mcp-session-id"), null);
    assert.equal(r.json.id, nextId - 1);
    assert.equal(r.json.result.protocolVersion, "2025-06-18");
    assert.equal(r.json.result.serverInfo.name, "plumblog");
    assert.deepEqual(r.json.result.capabilities, { tools: { listChanged: false }, resources: { listChanged: false } });
    // A client that never lists resources still learns where to start and what to ask about.
    assert.match(r.json.result.instructions, /plumblog:\/\/guides\/getting-started/);
    assert.match(r.json.result.instructions, /Ask the owner before you publish or delete/);
    const old = await rpc("initialize", { protocolVersion: "2024-11-05", capabilities: {} });
    assert.equal(old.json.result.protocolVersion, "2025-11-25");
    const bad = await rpc("ping", undefined, { headers: { "mcp-protocol-version": "1999-01-01" } });
    assertRefused(bad, 400, -32600, "input.invalid");
    assert.equal(bad.json.error.data.field, "mcp-protocol-version");
    const ok = await rpc("ping", undefined, { headers: { "mcp-protocol-version": "2025-06-18" } });
    assert.deepEqual(ok.json.result, {});
  });

  test("notifications and responses are 202 with no body", async () => {
    const n = await post({ jsonrpc: "2.0", method: "notifications/initialized" });
    assert.equal(n.status, 202);
    assert.equal(n.text, "");
    const resp = await post({ jsonrpc: "2.0", id: 9, result: {} });
    assert.equal(resp.status, 202);
  });

  test("GET and DELETE are 405 with Allow: POST", async () => {
    for (const method of ["GET", "DELETE"]) {
      const r = await post(undefined, { method });
      assert.equal(r.status, 405, r.text);
      assert.equal(r.headers.get("allow"), "POST");
      assert.equal(r.json.error.data.error, "api.not_found");
    }
  });

  test("no token, a session cookie, a bad token: 401", async () => {
    assertRefused(await rpc("ping", undefined, { bearer: null }), 401, -32600, "auth.unauthenticated");
    // A valid owner session on its own is not enough, even with the site's own Origin.
    const cookie = await rpc("tools/list", undefined, {
      bearer: null,
      headers: { cookie: `${COOKIE}=${SESSION}`, origin: w.url },
    });
    assertRefused(cookie, 401, -32600, "auth.unauthenticated");
    assertRefused(await rpc("ping", undefined, { bearer: newSecret() }), 401, -32600, "auth.unauthenticated");
  });

  test("expired, revoked and disabled-user tokens: 401 with WWW-Authenticate", async () => {
    for (const bearer of [TOK.expired, TOK.revoked, TOK.disabled, newSecret(), null]) {
      const r = await rpc("tools/list", undefined, { bearer });
      assertRefused(r, 401, -32600, "auth.unauthenticated");
      assert.equal(r.headers.get("www-authenticate"), "Bearer");
    }
    // Only a 401 names the scheme.
    const ok = await rpc("ping");
    assert.equal(ok.headers.get("www-authenticate"), null);
  });

  test("a notification is not 202 without a valid token", async () => {
    for (const bearer of [null, newSecret(), TOK.revoked]) {
      const n = await post({ jsonrpc: "2.0", method: "notifications/initialized" }, { bearer });
      assertRefused(n, 401, -32600, "auth.unauthenticated");
    }
  });

  test("Origin with no site origin set: loopback pages only", async () => {
    assertRefused(await rpc("ping", undefined, { headers: { origin: "https://evil.example" } }), 403, -32600, "auth.forbidden");
    // A rebound name: the page's Origin is not loopback even though the socket is.
    const port = new URL(w.url).port;
    const rebound = await rpc("ping", undefined, { headers: { origin: `http://evil.example:${port}` } });
    assertRefused(rebound, 403, -32600, "auth.forbidden");
    for (const origin of [w.url, "http://localhost:3000"]) {
      const r = await rpc("ping", undefined, { headers: { origin } });
      assert.equal(r.status, 200, `${origin}: ${r.text}`);
    }
  });

  test("a 65,536-character code option fits through MCP as over REST; other tools keep their caps", async () => {
    // Vietnamese: three bytes a character, about 196 KB, past the post cap (160 KiB).
    const css = `/*${"\u1eef".repeat(65_532)}*/`;
    assert.equal(css.length, 65_536);
    const put = result(await callTool("plugin_option_put", { name: "custom-css", key: "css", value: css }));
    assert.equal(put.isError, false, JSON.stringify(put.structuredContent));
    const got = result(await callTool("plugin_options", { name: "custom-css" }));
    assert.equal(got.structuredContent.options.css, css);
    // One character more: the field's own limit, not the transport.
    const long = result(await callTool("plugin_option_put", { name: "custom-css", key: "css", value: `${css}a` }));
    assert.deepEqual(long.structuredContent, { error: "input.invalid", field: "value" });
    // A field without a format keeps 8 KB, and a post's text keeps the post cap (#447).
    const plain = result(await callTool("plugin_option_put", { name: "back-to-top", key: "posts_only", value: "x".repeat(9000) }));
    assert.deepEqual(plain.structuredContent, { error: "api.body_too_large" });
    const huge = result(await callTool("post_create", { ...newPost("mcp-huge"), markdown: "x".repeat(170 * 1024) }));
    assert.deepEqual([huge.structuredContent.error, huge.structuredContent.field], ["api.body_too_large", "markdown"]);
  });

  test("size and shape refusals", async () => {
    const big = JSON.stringify({ jsonrpc: "2.0", id: 1, method: "ping", params: { pad: "x".repeat(MCP_MAX_BODY) } });
    assertRefused(await post(big), 413, -32600, "api.body_too_large");
    // 4500 values in containers under 1000 items each: the whole-document value cap.
    const many = { jsonrpc: "2.0", id: 1, method: "ping", params: { a: [], b: [], c: [], d: [], e: [] } };
    for (const k of "abcde") many.params[k] = Array(900).fill(1);
    assertRefused(await post(many), 413, -32700, "input.too_complex");
    // Deeper than 16 levels: the strict parser refuses it as invalid JSON for us.
    let deep = "1";
    for (let i = 0; i < 20; i++) deep = `[${deep}]`;
    assertRefused(await post(`{"jsonrpc":"2.0","id":1,"method":"ping","params":{"a":${deep}}}`), 400, -32700, "input.invalid");
    assertRefused(await post("{nope"), 400, -32700, "input.invalid");
    assertRefused(await post([{ jsonrpc: "2.0", id: 1, method: "ping" }]), 400, -32600, "input.invalid");
    const unknown = await rpc("prompts/list");
    assert.equal(unknown.status, 200);
    assert.equal(unknown.json.error.code, -32601);
    assert.equal(unknown.json.error.data.error, "api.not_found");
  });
});

describe("mcp tools", () => {
  test("an owner sees every /api/v1 route but the reference and the raw-bytes routes", async () => {
    const ref = await fetch(`${w.url}/api/v1/reference`, { headers: { authorization: `Bearer ${TOK.owner}` } }).then((r) => r.json());
    // Session-only routes (user admin) are never tools: MCP is token only. The upload in parts
    // (decision 2026-12-07-chunked-upload) is not either: its parts are raw bytes, which a
    // JSON-RPC message cannot carry, so the routes around them are no use to MCP.
    const want = ref.routes
      .filter((r) => !r.session_only)
      .map((r) => `${r.method} ${r.path}`)
      .filter((k) => !["GET /api/v1/reference", "POST /api/v1/media", "GET /api/v1/media/{id}/original", "POST /api/v1/media/{id}/variants", "PUT /api/v1/site/icons/{size}"].includes(k))
      .filter((k) => !k.includes(" /api/v1/media/uploads"))
      // Installing or switching a theme puts code on the site: the owner's call through the CLI
      // or the admin, never an MCP tool (api.rs, mcp_tool); blob uploads are raw bytes too.
      .filter((k) => !k.includes(" /api/v1/packages"))
      // Redeploying the plugin Worker takes a Cloudflare token, which must never pass through MCP.
      .filter((k) => k !== "POST /api/v1/plugins/jobs/deploy")
      .sort();
    const r = await rpc("tools/list");
    const tools = r.json.result.tools;
    const got = tools.map((t) => t.description.split(";")[0]).sort();
    assert.deepEqual(got, want);
    assert.equal(new Set(tools.map((t) => t.name)).size, tools.length);
    assert.ok(ref.routes.some((r) => r.session_only && r.path === "/api/v1/invites"));
    for (const name of ["user_role", "user_disabled", "user_delete", "invite_list", "invite_create", "invite_revoke"]) {
      assert.ok(!tools.some((t) => t.name === name), name);
    }
    const update = tools.find((t) => t.name === "post_update");
    assert.equal(update.inputSchema.additionalProperties, false);
    assert.deepEqual(update.inputSchema.required, ["id", "expected_version"]);
    assert.deepEqual(update.inputSchema.properties.published_at, { type: ["integer", "null"] });
    assert.equal(tools.find((t) => t.name === "post_get").annotations.readOnlyHint, true);
    assert.equal(tools.find((t) => t.name === "post_delete").annotations.destructiveHint, true);
  });

  test("a read token lists no write tool", async () => {
    const tools = (await rpc("tools/list", undefined, { bearer: TOK.read })).json.result.tools;
    assert.ok(tools.length > 0);
    assert.deepEqual(tools.filter((t) => !t.annotations.readOnlyHint).map((t) => t.name), []);
    // Plugin options are owner only, reads included.
    assert.ok(!tools.some((t) => t.name === "plugin_options"));
  });

  test("create, read, and a stale update is a conflict result", async () => {
    const made = result(await callTool("post_create", newPost("mcp-one")));
    assert.equal(made.isError, false);
    const post = made.structuredContent;
    assert.equal(post.slug, "mcp-one");

    const got = result(await callTool("post_get", { id: post.id }, { bearer: TOK.read }));
    assert.equal(got.isError, false);
    assert.equal(got.structuredContent.title, "Title mcp-one");

    const ok = result(await callTool("post_update", { id: post.id, expected_version: post.version, title: "New" }));
    assert.equal(ok.isError, false);
    assert.equal(ok.structuredContent.title, "New");

    const stale = result(await callTool("post_update", { id: post.id, expected_version: post.version, title: "Lost" }));
    assert.equal(stale.isError, true);
    assert.equal(stale.structuredContent.error, "store.conflict");
    assert.equal(stale.structuredContent.version, ok.structuredContent.version);

    const after = result(await callTool("post_get", { id: post.id }));
    assert.equal(after.structuredContent.title, "New");

    // A 204 route answers an empty object.
    const del = result(await callTool("tag_create", { slug: "t1", name: "T1" }));
    const gone = result(await callTool("tag_delete", { id: del.structuredContent.id }));
    assert.deepEqual(gone, { content: [{ type: "text", text: "{}" }], structuredContent: {}, isError: false });
  });

  test("log_list: the owner reads the system log, a writer or read token (the owner's writer-scope one too) is refused and does not see the tool", async () => {
    const own = result(await callTool("log_list", { limit: 5 })).structuredContent;
    assert.ok(Array.isArray(own.entries));
    assert.ok(own.entries.every((e) => e.at !== undefined && e.level && e.request_id));
    const warn = result(await callTool("log_list", { level: "warning" })).structuredContent;
    assert.ok(warn.entries.every((e) => e.level !== "info"));
    const bad = result(await callTool("log_list", { kind: "nope" }));
    assert.equal(bad.isError, true);
    assert.deepEqual(bad.structuredContent, { error: "input.invalid", field: "kind" });
    for (const bearer of [TOK.writer, TOK.read, TOK.ownerWriter]) {
      const http = await fetch(`${w.url}/api/v1/log`, { headers: { authorization: `Bearer ${bearer}` } });
      assert.equal(http.status, 403);
      assert.equal((await http.json()).error, "auth.forbidden");
      const r = result(await callTool("log_list", {}, { bearer }));
      assert.equal(r.isError, true);
      assert.deepEqual(r.structuredContent, { error: "auth.forbidden" });
      const names = (await rpc("tools/list", undefined, { bearer })).json.result.tools.map((t) => t.name);
      assert.ok(!names.includes("log_list"));
    }
    const ownerTools = (await rpc("tools/list")).json.result.tools.map((t) => t.name);
    assert.ok(ownerTools.includes("log_list"));
  });

  test("refusals are tool results naming the code; nothing changes", async () => {
    const post = result(await callTool("post_create", newPost("mcp-owned"))).structuredContent;

    const readWrite = result(await callTool("post_create", newPost("mcp-read"), { bearer: TOK.read }));
    assert.equal(readWrite.isError, true);
    assert.deepEqual(readWrite.structuredContent, { error: "auth.forbidden" });

    // A writer token cannot do owner work (writers may edit any post by design, so the
    // boundary is site settings), and does not even see the tool.
    const writerSetting = result(await callTool("setting_put", { key: "title", value: "Taken" }, { bearer: TOK.writer }));
    assert.equal(writerSetting.isError, true);
    assert.deepEqual(writerSetting.structuredContent, { error: "auth.forbidden" });
    const writerTools = (await rpc("tools/list", undefined, { bearer: TOK.writer })).json.result.tools.map((t) => t.name);
    assert.ok(writerTools.includes("post_update") && !writerTools.includes("setting_put"));
    const settings = result(await callTool("setting_list", {})).structuredContent;
    assert.ok(!JSON.stringify(settings).includes("Taken"));

    // Session-only settings stay session only through MCP, setup-only ones are refused, and no tool takes a password.
    const anon = result(await callTool("setting_put", { key: "anonymity", value: true }));
    assert.deepEqual(anon.structuredContent, { error: "auth.forbidden" });
    const origin = result(await callTool("setting_put", { key: "origin", value: "https://other.example" }));
    assert.deepEqual(origin.structuredContent, { error: "settings.setup_only", field: "key" });
    const proof = result(await callTool("setting_put", { key: "anonymity", value: true, current_password: "x" }));
    assert.deepEqual(proof.structuredContent, { error: "input.invalid", field: "current_password" });

    const unknownArg = result(await callTool("post_get", { id: post.id, nope: 1 }));
    assert.deepEqual(unknownArg.structuredContent, { error: "input.invalid", field: "nope" });
    const badType = result(await callTool("post_update", { id: post.id, expected_version: "1" }));
    assert.deepEqual(badType.structuredContent, { error: "input.invalid", field: "expected_version" });

    const still = result(await callTool("post_get", { id: post.id }));
    assert.equal(still.structuredContent.title, "Title mcp-owned");
    assert.equal(still.structuredContent.version, post.version);
    const list = result(await callTool("post_list", { limit: 100 })).structuredContent;
    assert.ok(!JSON.stringify(list).includes("mcp-read"));
  });

  test("unknown tool and bad arguments shape are -32602", async () => {
    const tool = await callTool("reference", {});
    assert.equal(tool.json.error.code, -32602);
    assert.deepEqual(tool.json.error.data, { error: "input.invalid", field: "name" });
    const args = await rpc("tools/call", { name: "post_get", arguments: [1] });
    assert.equal(args.json.error.code, -32602);
    assert.equal(args.json.error.data.field, "arguments");
  });
});

describe("mcp resources", () => {
  test("guides are listed and read", async () => {
    const list = (await rpc("resources/list")).json.result.resources;
    const setup = list.find((r) => r.uri === "plumblog://guides/setup");
    assert.ok(setup, JSON.stringify(list));
    assert.equal(setup.mimeType, "text/markdown");
    assert.equal(setup.name, "setup");
    const file = readFileSync(new URL("../../guides/setup.md", import.meta.url), "utf8");
    assert.equal(`# ${setup.title}`, file.split("\n")[0]);
    const read = await rpc("resources/read", { uri: setup.uri }, { bearer: TOK.read });
    assert.deepEqual(read.json.result.contents, [{ uri: setup.uri, mimeType: "text/markdown", text: file }]);
    const missing = await rpc("resources/read", { uri: "plumblog://guides/nope" });
    assert.equal(missing.json.error.code, -32602);
    assert.deepEqual(missing.json.error.data, { error: "store.not_found", field: "uri" });
  });

  test("every guide a guide points to is a resource, the generated ones included", async () => {
    const list = (await rpc("resources/list")).json.result.resources;
    const names = new Set(list.map((r) => r.name));
    const dir = new URL("../../guides/", import.meta.url);
    const pointed = readdirSync(dir).flatMap((f) => [...readFileSync(new URL(f, dir), "utf8").matchAll(/blog guide ([a-z0-9-]+)/g)].map((m) => m[1]));
    assert.deepEqual([...new Set(pointed)].filter((n) => !names.has(n)), []);
    const text = async (name) => (await rpc("resources/read", { uri: `plumblog://guides/${name}` }, { bearer: TOK.read })).json.result.contents[0].text;
    // The API guide is the Worker's own route table: every route /api/v1/reference lists.
    const api = await text("api");
    const { routes } = await (await fetch(`${w.url}/api/v1/reference`, { headers: { authorization: `Bearer ${TOK.read}` } })).json();
    assert.ok(routes.length > 20, JSON.stringify(routes));
    for (const r of routes) assert.ok(api.includes(`\n## ${r.method} ${r.path}\n`), `${r.method} ${r.path}`);
    assert.match(await text("options"), /^# Theme and plugin options\n[\s\S]*\n## Field types\n/);
    assert.match(await text("token"), /^# Cloudflare API token\n[\s\S]*\| Account \| D1 \| Edit \|/);
  });
});

describe("mcp guides module that cannot load", () => {
  let broken, dir;
  before(async () => {
    // The build as it is, with a guide text file that throws when imported.
    dir = mkdtempSync(join(process.env.WORKER_TEST_RUN_DIR ?? tmpdir(), "plumblog-broken-guides-"));
    cpSync(dirname(ASSETS_DIR), dir, { recursive: true, filter: (from) => basename(from) !== "assets" });
    writeFileSync(join(dir, "guides-text.mjs"), 'export const GUIDES = [];\nthrow new Error("guides broken on purpose");\n');
    broken = await startWorker({
      main: join(dir, "entry.mjs"),
      seedSql: `INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', ${T}, ${T});
        INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at) VALUES (1, 'owner', ${sq(sha256hex(TOK.owner))}, 'owner', ${T});`,
    });
  });
  after(async () => {
    await broken?.stop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  });

  async function call(method, params) {
    const res = await fetch(`${broken.url}/mcp`, {
      method: "POST",
      headers: { "content-type": "application/json", authorization: `Bearer ${TOK.owner}` },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, ...(params ? { params } : {}) }),
    });
    assert.equal(res.status, 200);
    return res.json();
  }

  // The Worker's output reaches the test a moment after the answer does.
  async function logged(what) {
    const lines = () => broken.log().split("\n").filter((l) => l.includes(what));
    for (let i = 0; i < 100 && lines().length === 0; i++) await new Promise((r) => setTimeout(r, 50));
    return lines();
  }

  test("is an internal error with one log line, never an empty or missing guide", async () => {
    const list = await call("resources/list");
    assert.equal(list.result, undefined, JSON.stringify(list));
    assert.equal(list.error.code, -32603, JSON.stringify(list));
    assert.equal(list.error.data.error, "internal");
    const lines = await logged("/mcp resources/list");
    assert.equal(lines.length, 1, broken.log());
    assert.match(lines[0], /guides broken on purpose/);
    // Not "no such guide" either: the client must not conclude the guide does not exist.
    const read = await call("resources/read", { uri: "plumblog://guides/setup" });
    assert.equal(read.error.code, -32603, JSON.stringify(read));
  });
});
