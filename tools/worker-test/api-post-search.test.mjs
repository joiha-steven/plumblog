// `q` on GET /api/v1/posts (and the MCP `post_list` tool): title and body search over the
// reader's FTS index, every status, with the other filters, order and keyset paging.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";

const DAY = 86_400_000;
const T = Date.now();
const session = randomBytes(32).toString("base64url");
const writerSession = randomBytes(32).toString("base64url");
const readToken = `plb_${randomBytes(32).toString("base64url")}`;
const sha = (s) => createHash("sha256").update(s).digest("hex");
let w;
const ids = {};

before(async () => {
  w = await startWorker({
    seedSql: [
      `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}), (2, 'will', 'will', 'Will', 'writer', NULL, NULL, ${T}, ${T});`,
      `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(session)}', 1, ${T}, ${T + DAY}), ('${sha(writerSession)}', 2, ${T}, ${T + DAY});`,
      `INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (11, 1, 'reader', '${sha(readToken)}', 'read', ${T}, NULL, NULL);`,
    ].join("\n"),
  });
  // slug, kind, status, title, markdown
  const rows = [
    ["jam", "post", "draft", "Plum jam", "Boil the plums with sugar."],
    ["tart", "post", "published", "A tart", "Plums on pastry, baked."],
    ["dalat", "post", "published", "\u0110\u00e0 L\u1ea1t trip", "Mist and pine."],
    ["soon", "post", "scheduled", "Soon", "Plumbing notes."],
    ["gone", "post", "draft", "Gone", "Old plum recipe."],
    ["about", "page", "published", "About", "Who grows the plums."],
  ];
  for (const [slug, kind, status, title, markdown] of rows) {
    const body = { slug, kind, status, title, markdown };
    if (status !== "draft") body.published_at = status === "scheduled" ? T + DAY : T - DAY;
    const r = await api("POST", "/api/v1/posts", body);
    assert.equal(r.status, 201, r.text);
    ids[slug] = r.json.id;
  }
  const tr = await api("POST", `/api/v1/posts/${ids.gone}/trash`);
  assert.equal(tr.status, 200, tr.text);
});
after(async () => {
  await w?.stop();
});

async function api(method, path, body, headers = { cookie: `__Host-plumblog_session=${session}` }) {
  const h = { origin: w.url, ...headers };
  if (body !== undefined) h["content-type"] = "application/json";
  const res = await fetch(w.url + path, { method, headers: h, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}
const search = async (params, headers) => {
  const r = await api("GET", `/api/v1/posts?${new URLSearchParams(params)}`, undefined, headers);
  assert.equal(r.status, 200, r.text);
  return r.json;
};
const slugs = (page) => page.posts.map((p) => p.slug).sort();

test("q matches title and body in every status, trash included, and nothing else", async () => {
  assert.deepEqual(slugs(await search({ q: "plum" })), ["about", "gone", "jam", "soon", "tart"], "prefix: plums, plumbing");
  assert.deepEqual(slugs(await search({ q: "jam" })), ["jam"], "a word of the title");
  assert.deepEqual(slugs(await search({ q: "sugar" })), ["jam"], "a word of the body");
  assert.deepEqual(slugs(await search({ q: "PLUM BOIL" })), ["jam"], "every word, any case");
  assert.deepEqual(slugs(await search({ q: "da lat" })), ["dalat"], "accents and d-stroke folded");
  assert.deepEqual(slugs(await search({ q: "\u0111\u00e0 l\u1ea1t" })), ["dalat"], "typed with accents");
  assert.deepEqual(slugs(await search({ q: "walrus" })), [], "no match is an empty page");
  assert.deepEqual(slugs(await search({ q: "lum" })), [], "a prefix, not a substring");
});

test("q combines with status, kind and paging, and keeps the list's order", async () => {
  assert.deepEqual(slugs(await search({ q: "plum", status: "draft" })), ["jam"]);
  assert.deepEqual(slugs(await search({ q: "plum", status: "trashed" })), ["gone"]);
  assert.deepEqual(slugs(await search({ q: "plum", kind: "page" })), ["about"]);
  const all = await search({ q: "plum", kind: "post" });
  const seen = [];
  let cursor = null;
  do {
    const p = await search({ q: "plum", kind: "post", limit: "1", ...(cursor ? { cursor } : {}) });
    assert.ok(p.posts.length <= 1);
    if (cursor) assert.equal(p.counts, null, "counts on the first page only");
    seen.push(...p.posts.map((x) => x.slug));
    cursor = p.next_cursor;
  } while (cursor);
  assert.deepEqual(seen, all.posts.map((x) => x.slug), "pages walk the same rows in the same order");
  assert.deepEqual(seen.sort(), ["gone", "jam", "soon", "tart"]);
  assert.deepEqual(all.counts, { draft: 1, scheduled: 1, published: 2, trashed: 1, cap: 1000 }, "counts ignore q");
});

test("search syntax and SQL in q are plain words: never an error, never a wider match", async () => {
  const cases = [
    ['"plum"', ["about", "gone", "jam", "soon", "tart"]],
    ["plum OR walrus", []],
    ["plum NOT jam", []],
    ["jam*", ["jam"]],
    ["-jam", ["jam"]],
    ["title:jam", []],
    ["NEAR(plum jam)", []],
    ["^plum + jam", ["jam"]],
    ["'); DROP TABLE posts; --", []],
    ["*", []],
    ['"', []],
    ["()", []],
  ];
  for (const [q, want] of cases) assert.deepEqual(slugs(await search({ q })), want, q);
  assert.equal((await search({ q: "plum" })).posts.length, 5, "the table is still there");
});

test("q is 1-100 characters after trimming", async () => {
  for (const q of ["", "   ", "x".repeat(101)]) {
    const r = await api("GET", `/api/v1/posts?q=${encodeURIComponent(q)}`);
    assert.equal(r.status, 400, `${JSON.stringify(q)}: ${r.text}`);
    assert.deepEqual(r.json, { error: "input.invalid", field: "q" });
  }
  assert.deepEqual(slugs(await search({ q: `jam ${"x".repeat(96)}` })), [], "100 is allowed");
  assert.deepEqual(slugs(await search({ q: "  jam  " })), ["jam"], "surrounding spaces are trimmed");
});

test("who may search: every signed-in role and read token sees drafts; signed out sees nothing", async () => {
  const writer = await search({ q: "jam" }, { cookie: `__Host-plumblog_session=${writerSession}` });
  assert.deepEqual(slugs(writer), ["jam"], "a writer sees another author's draft, as in the list");
  const token = await search({ q: "jam" }, { authorization: `Bearer ${readToken}` });
  assert.deepEqual(slugs(token), ["jam"], "a read token too");
  const anon = await api("GET", "/api/v1/posts?q=jam", undefined, {});
  assert.equal(anon.status, 401, anon.text);
  assert.ok(!anon.text.includes("Plum"), "nothing of the post leaks");
});

test("the MCP post_list tool takes q", async () => {
  const res = await fetch(`${w.url}/mcp`, {
    method: "POST",
    headers: { "content-type": "application/json", accept: "application/json", authorization: `Bearer ${readToken}` },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "post_list", arguments: { q: "sugar" } } }),
  });
  const r = (await res.json()).result;
  assert.equal(r.isError, false, JSON.stringify(r));
  assert.deepEqual(r.structuredContent.posts.map((p) => p.slug), ["jam"]);
});
