// Every write route readers can see moves site.content_version (the cache key of every page),
// through the triggers of migration 0039 rather than a bump each route must remember. Each test
// named `version-moves: <RouteId>` is the proof crates/worker/src/api/v1/version_moves.rs looks
// for; a write route with neither such a test nor an exemption fails that check. Also: writes
// readers cannot see leave the version alone, MCP tools move it like their routes, and a write
// that lands between a page's version read and its data reads never leaves old data under the
// new version.
import assert from "node:assert/strict";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { after, before, describe, test } from "node:test";
import { deflateSync } from "node:zlib";

import { startWorker } from "./harness.mjs";

const DAY = 86_400_000;
const T = Date.now();
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const SESSION = randomBytes(32).toString("base64url");
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
let w;

before(async () => {
  // PLUMBLOG_TEST_PAUSES: a reader request can be held after its version read (pages::due).
  w = await startWorker({ vars: { PLUMBLOG_TEST_PAUSES: "1" } });
  w.exec(`INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
      (101, 'vm-olga', 'vm-olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
    INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(sha256hex(SESSION))}, 101, ${T}, ${T + DAY});
    INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
      (41, 101, 'vm-bot', ${sq(sha256hex(TOKEN))}, 'owner', ${T}, NULL, NULL);
    INSERT INTO media (id, r2_key, mime, bytes, width, height, created_at, uploaded_by) VALUES
      (951, 'o/951.jpg', 'image/jpeg', 10, 4, 3, ${T}, 101), (952, 'o/952.jpg', 'image/jpeg', 10, 4, 3, ${T}, 101);`);
});
after(async () => {
  await w?.stop();
});

const version = () => w.query("SELECT content_version AS v FROM site WHERE id = 1")[0].v;

/** One request as the owner's session; `raw` sends bytes instead of JSON. */
async function api(method, path, body, { raw, type } = {}) {
  const res = await fetch(w.url + path, {
    method,
    headers: { origin: w.url, cookie: `__Host-plumblog_session=${SESSION}`, "content-type": type ?? "application/json" },
    body: raw ?? (body === undefined ? undefined : JSON.stringify(body)),
  });
  const text = await res.text();
  return { status: res.status, text, json: text.startsWith("{") ? JSON.parse(text) : null };
}

/** `write` must succeed and move the version; `moved` false: must leave it. */
async function moves(write, moved = true) {
  const v = version();
  const r = await write();
  assert.ok(r.status < 300, `${r.status} ${r.text}`);
  if (moved) assert.ok(version() > v, `the version stayed at ${v}`);
  else assert.equal(version(), v, "a write readers cannot see moved the version");
  return r;
}

let n = 0;
const slug = (p) => `${p}-${++n}`;
const create = (extra = {}) => api("POST", "/api/v1/posts", { lang: "en", slug: slug("vm"), title: "Live", markdown: "Body", status: "published", client_id: randomUUID(), ...extra });
/** A published post (with `extra` fields); its id and version. */
async function livePost(extra = {}) {
  const r = await create(extra);
  assert.equal(r.status, 201, r.text);
  return r.json;
}
const tag = async () => (await api("POST", "/api/v1/tags", { slug: slug("vt"), name: "T" })).json;
const series = async () => (await api("POST", "/api/v1/series", { slug: slug("vs"), title: "S" })).json;
function comment(postId, status) {
  w.exec(`INSERT INTO comments (post_id, author_name, body, status, created_at) VALUES (${postId}, 'A', 'B', '${status}', ${T})`);
  return w.query("SELECT MAX(id) AS id FROM comments")[0].id;
}

describe("posts", () => {
  test("version-moves: PostCreate (a published post; a draft does not move it)", async () => {
    await moves(() => create());
    await moves(() => api("POST", "/api/v1/posts", { lang: "en", slug: slug("vd"), title: "D", markdown: "x", client_id: randomUUID() }), false);
  });
  test("version-moves: PostUpdate (a live post's text; a no-op save does not move it)", async () => {
    const p = await livePost();
    const r = await moves(() => api("PATCH", `/api/v1/posts/${p.id}`, { expected_version: p.version, markdown: "New body" }));
    await moves(() => api("PATCH", `/api/v1/posts/${p.id}`, { expected_version: r.json.version, markdown: "New body" }), false);
  });
  test("version-moves: PostTrash and version-moves: PostRestore", async () => {
    const p = await livePost();
    await moves(() => api("POST", `/api/v1/posts/${p.id}/trash`, {}));
    await moves(() => api("POST", `/api/v1/posts/${p.id}/restore`, {}));
  });
});

describe("tags and series", () => {
  test("version-moves: TagUpdate, version-moves: TagMerge, version-moves: TagDelete", async () => {
    const [a, b, c] = [await tag(), await tag(), await tag()];
    await livePost({ tags: [a.id, b.id] });
    await moves(() => api("PATCH", `/api/v1/tags/${a.id}`, { name: "Renamed" }));
    await moves(() => api("POST", `/api/v1/tags/${a.id}/merge`, { into: b.id }));
    await moves(() => api("DELETE", `/api/v1/tags/${b.id}`));
    // TagCreate is exempt: a new tag is on no page.
    await moves(() => api("POST", "/api/v1/tags", { slug: slug("vt"), name: "New" }), false);
    assert.ok(c.id);
  });
  test("version-moves: TagSectionsSet (also for a tag no post carries; the same sections again do not move it)", async () => {
    const [a, b] = [await tag(), await tag()];
    await moves(() => api("PUT", "/api/v1/tags/sections", { ids: [a.id, b.id] }));
    await moves(() => api("PUT", "/api/v1/tags/sections", { ids: [a.id, b.id] }), false);
    await moves(() => api("PUT", "/api/v1/tags/sections", { ids: [b.id, a.id] }));
  });
  test("version-moves: SeriesUpdate, version-moves: SeriesMerge, version-moves: SeriesDelete", async () => {
    const [a, b] = [await series(), await series()];
    await livePost({ series_id: a.id });
    await moves(() => api("PATCH", `/api/v1/series/${a.id}`, { title: "Renamed" }));
    await moves(() => api("POST", `/api/v1/series/${a.id}/merge`, { into: b.id }));
    await moves(() => api("DELETE", `/api/v1/series/${b.id}`));
  });
});

describe("media and comments", () => {
  test("version-moves: MediaUpdate (an image in a live post; an unused one does not move it)", async () => {
    await livePost({ markdown: "![a](/media/951/951.jpg)" });
    await moves(() => api("PATCH", "/api/v1/media/951", { alt: "Seen" }));
    await moves(() => api("PATCH", "/api/v1/media/952", { alt: "Unused" }), false);
  });
  test("version-moves: CommentModerate and version-moves: CommentDelete and version-moves: CommentReply and version-moves: CommenterSetStatus", async () => {
    const p = await livePost();
    const pending = comment(p.id, "pending");
    await moves(() => api("PUT", `/api/v1/comments/${pending}/status`, { status: "approved" }));
    await moves(() => api("DELETE", `/api/v1/comments/${pending}`));
    const spam = comment(p.id, "pending");
    await moves(() => api("PUT", `/api/v1/comments/${spam}/status`, { status: "spam" }), false);
    // An author's reply is stored approved, so readers see it at once.
    const approved = comment(p.id, "approved");
    await moves(() => api("POST", `/api/v1/comments/${approved}/reply`, { body: "Thanks for reading." }));
    // Trusting a browser moves it only when its pending comments are approved with it.
    w.exec(`INSERT INTO commenters (id, key_hash, name, status, created_at) VALUES (801, 'vm-801', 'B', 'new', ${T}), (802, 'vm-802', 'B', 'new', ${T})`);
    w.exec(`INSERT INTO comments (post_id, commenter_id, author_name, body, status, created_at) VALUES (${p.id}, 801, 'A', 'B', 'pending', ${T}), (${p.id}, 802, 'A', 'B', 'pending', ${T})`);
    await moves(() => api("PUT", "/api/v1/commenters/801/status", { status: "trusted", bulk: true }));
    await moves(() => api("PUT", "/api/v1/commenters/802/status", { status: "blocked", bulk: true }), false);
  });
});

describe("redirects, settings, icons", () => {
  test("version-moves: RedirectPut and version-moves: RedirectDelete", async () => {
    await moves(() => api("PUT", "/api/v1/redirects", { from: "/vm-old", to: "/vm-new" }));
    await moves(() => api("DELETE", `/api/v1/redirects?from=${encodeURIComponent("/vm-old")}`));
  });
  test("version-moves: SettingPut and version-moves: SettingDelete (the same value again does not move it)", async () => {
    await moves(() => api("PUT", "/api/v1/settings/site_description", { value: "About" }));
    await moves(() => api("PUT", "/api/v1/settings/site_description", { value: "About" }), false);
    await moves(() => api("DELETE", "/api/v1/settings/site_description"));
  });
  test("version-moves: SiteIconPut", async () => {
    await moves(() => api("PUT", "/api/v1/settings/site_icon", { value: "/media/951/951.jpg" }));
    const { hash } = (await api("GET", "/api/v1/site/icons")).json;
    await moves(() => api("PUT", `/api/v1/site/icons/180?hash=${hash}`, undefined, { raw: png(180), type: "image/png" }));
  });
});

describe("themes and plugins", () => {
  test("version-moves: ThemeOptionPut and version-moves: ThemeOptionsDelete", async () => {
    await moves(() => api("PUT", "/api/v1/themes/spring/options/excerpt_words", { value: 60 }));
    await moves(() => api("DELETE", "/api/v1/themes/spring/options"));
  });
  test("version-moves: PluginPut, version-moves: PluginOptionPut, version-moves: PluginOptionsDelete", async () => {
    const enabled = w.query("SELECT enabled FROM plugins WHERE id = 'back-to-top'")[0]?.enabled === 1;
    await moves(() => api("PUT", "/api/v1/plugins/back-to-top", { enabled: !enabled }));
    await moves(() => api("PUT", "/api/v1/plugins/custom-css/options/css", { value: "body{color:red}" }));
    await moves(() => api("DELETE", "/api/v1/plugins/custom-css/options"));
  });
});

test("MCP tools move the version like their routes", async () => {
  const p = await livePost();
  const call = (name, args) =>
    fetch(`${w.url}/mcp`, {
      method: "POST",
      headers: { "content-type": "application/json", authorization: `Bearer ${TOKEN}` },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } }),
    }).then(async (r) => ({ status: r.status, text: await r.text() }));
  const ok = (r) => {
    assert.equal(r.status, 200, r.text);
    assert.ok(!JSON.parse(r.text).result?.isError, r.text);
    return r;
  };
  await moves(async () => ok(await call("post_update", { id: p.id, expected_version: p.version, title: "Via MCP" })));
  await moves(async () => ok(await call("setting_put", { key: "site_description", value: "Via MCP" })));
});

test("a write between a page's version read and its data reads: never old data under the new version", async () => {
  const p = await livePost({ title: "Before" });
  const path = `/${p.slug}`;
  const page = () => fetch(w.url + path).then(async (r) => ({ cache: r.headers.get("x-plumblog-cache"), text: await r.text() }));
  w.exec(`CREATE TABLE IF NOT EXISTS test_pause (point TEXT PRIMARY KEY, holder TEXT, released INTEGER NOT NULL DEFAULT 0);
    DELETE FROM test_pause; INSERT INTO test_pause (point) VALUES ('reader:after_version')`);
  const held = page();
  for (let i = 0; i < 200 && !w.query("SELECT holder FROM test_pause")[0]?.holder; i++) await new Promise((ok) => setTimeout(ok, 25));
  const holder = w.query("SELECT holder FROM test_pause")[0]?.holder;
  assert.ok(holder, "the page request is held after its version read");
  const readVersion = Number(holder.slice(1, holder.indexOf("-")));
  // The edit commits while the page has read the version but none of its data.
  const v = version();
  assert.equal(readVersion, v, "the held request read the current version");
  assert.equal((await api("PATCH", `/api/v1/posts/${p.id}`, { expected_version: p.version, title: "After" })).status, 200);
  assert.ok(version() > v);
  w.exec("UPDATE test_pause SET released = 1");
  const first = await held;
  // Its data reads came after the edit committed: newer data under the older key, never the reverse.
  assert.match(first.text, /After/, "the held page read the data the edit wrote");
  assert.doesNotMatch(first.text, /<title>[^<]*Before/);
  w.exec("DELETE FROM test_pause");
  await new Promise((ok) => setTimeout(ok, 500));
  for (let i = 0; i < 3; i++) {
    const again = await page();
    assert.match(again.text, /After/, `request ${i} after the edit`);
    assert.doesNotMatch(again.text, /<title>[^<]*Before/, `request ${i}: the old title under the new version`);
  }
});

// A real PNG of `size` square (blank rows), as icon-png.test.mjs builds it.
const crcTable = Array.from({ length: 256 }, (_, k) => {
  let c = k;
  for (let j = 0; j < 8; j++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});
const crc32 = (buf) => {
  let c = 0xffffffff;
  for (const b of buf) c = crcTable[(c ^ b) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
};
const be32 = (x) => Buffer.from([x >>> 24, (x >>> 16) & 255, (x >>> 8) & 255, x & 255]);
const chunk = (type, data) => {
  const td = Buffer.concat([Buffer.from(type), data]);
  return Buffer.concat([be32(data.length), td, be32(crc32(td))]);
};
function png(size) {
  return Buffer.concat([
    Buffer.from("\x89PNG\r\n\x1a\n", "latin1"),
    chunk("IHDR", Buffer.concat([be32(size), be32(size), Buffer.from([8, 6, 0, 0, 0])])),
    chunk("IDAT", deflateSync(Buffer.alloc(size * (1 + 4 * size)))),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}
