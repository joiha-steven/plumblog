// Writing posts while multilang is off (docs/decisions/2026-12-01-multilang-switch.md, "Off:
// writing posts", and 2026-12-05-off-translations; crates/worker/src/api/v1/posts.rs
// `refuse_slug_clash`), over HTTP and MCP against the real Worker. Off: any `lang` is allowed (a
// new post, a translation, a move), without `lang` a new post takes the main one (`site_lang`,
// en here); a translation lives at `/<lang>/<slug>`, yet it may not go live at another group's
// `/<slug>` (trashing its group's main would put it there), nor may any post at a router-owned
// slug (400); a post going live where another listed post or page is is 409
// `store.conflict` at `slug` with that post's `post_id`; a second version of a group in one
// language is 409 at `lang` with the version's `post_id`.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, describe, test } from "node:test";
import { startWorker } from "./harness.mjs";

const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const OWNER = `plb_${randomBytes(32).toString("base64url")}`;
const READ = `plb_${randomBytes(32).toString("base64url")}`;

let w;
before(async () => {
  w = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (1, 1, 'boss', '${sha(OWNER)}', 'owner', ${T}, NULL, NULL),
        (2, 1, 'reader', '${sha(READ)}', 'read', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('site_lang', '"en"', ${T}), ('site_languages', '["en","vi","fr"]', ${T}),
        ('multilang', '"off"', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`,
  });
  // Off lists one post per group at `/<slug>`: its en post, else its original (smallest id).
  // 1: en `hello`. 2: vi `cafe`, alone, listed. 3, 4: vi `pho` (listed), fr `banh` (not).
  // 5: en `banh`. 6, 7: vi `g6` (listed), fr `shared` (not). 8: vi `shared`, alone, listed.
  // Drafts saved while by_lang: 20 vi `sch`, 21 vi `sch2`, 22 vi `tag` (a router-owned word,
  // allowed outside the main language then).
  const row = (id, grp, lang, slug, t) =>
    `(${id}, 'post', ${grp}, '${lang}', '${slug}', 'published', ${T - t}, 1, 'Title ${id}', 'Words.', '<p>Words.</p>', ${T}, ${T})`;
  w.exec(`INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) VALUES
      ${[row(1, 1, "en", "hello", 8), row(2, 2, "vi", "cafe", 7), row(3, 3, "vi", "pho", 6), row(4, 3, "fr", "banh", 5), row(5, 5, "en", "banh", 4), row(6, 6, "vi", "g6", 3), row(7, 6, "fr", "shared", 2), row(8, 8, "vi", "shared", 1)].join(",\n")};`);
  const draft = (id, slug) => `(${id}, 'post', ${id}, 'vi', '${slug}', 'draft', NULL, 1, 'Draft ${id}', 'Words.', '<p>Words.</p>', ${T}, ${T})`;
  w.exec(`INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) VALUES
      ${[draft(20, "sch"), draft(21, "sch2"), draft(22, "tag")].join(",\n")};`);
});
after(async () => {
  await w?.stop();
});

async function api(method, path, body, bearer = OWNER) {
  const res = await fetch(`${w.url}/api/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${bearer}`, origin: w.url, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const raw = await res.text();
  return { status: res.status, json: raw ? JSON.parse(raw) : null, raw };
}
const create = (body, bearer) => api("POST", "/posts", { title: "T", markdown: "Words.", ...body }, bearer);
const version = (id) => w.query(`SELECT version FROM posts WHERE id = ${id}`)[0].version;
const update = (id, body) => api("PATCH", `/posts/${id}`, { expected_version: version(id), ...body });
const posts = () => JSON.stringify(w.query("SELECT id, lang, slug, status, kind, translation_group, version FROM posts ORDER BY id"));
const setMode = (m) => w.exec(`UPDATE settings SET value_json = '"${m}"' WHERE key = 'multilang'`);

function refusedLang(r) {
  assert.equal(r.status, 409, r.raw);
  assert.deepEqual(r.json, { error: "post.multilang_off", field: "lang" });
}
function refusedSlug(r, other) {
  assert.equal(r.status, 409, r.raw);
  assert.deepEqual(r.json, { error: "store.conflict", field: "slug", post_id: other });
}

describe("multilang off", () => {
  test("a create without lang is in the main language", async () => {
    const r = await create({ slug: "no-lang" });
    assert.equal(r.status, 201, r.raw);
    assert.equal(r.json.lang, "en");
  });

  test("any language is allowed: an own post in vi, a translation in fr", async () => {
    let r = await create({ slug: "xin-chao", lang: "vi", status: "published" });
    assert.equal(r.status, 201, r.raw);
    assert.equal(r.json.lang, "vi");
    r = await create({ slug: "bonjour", lang: "fr", translation_of: 1, status: "published" });
    assert.equal(r.status, 201, r.raw);
    assert.equal(r.json.translation_group, 1);
  });

  test("a translation never clashes with its own group, but not at another group's /<slug> either", async () => {
    // vi `cafe` (2) is off's post at `/cafe`. A de translation of group 1 under that slug would
    // live at `/de/cafe`, but trashing group 1's en post makes it group 1's post at `/cafe`:
    // refused up front, at create, publish, schedule and rename.
    refusedSlug(await create({ slug: "cafe", lang: "de", translation_of: 1, status: "published" }), 2);
    let r = await create({ slug: "cafe", lang: "de", translation_of: 1 });
    assert.equal(r.status, 201, r.raw);
    const id = r.json.id;
    refusedSlug(await update(id, { status: "published" }), 2);
    refusedSlug(await update(id, { status: "scheduled", published_at: Date.now() + 86_400_000 }), 2);
    r = await update(id, { slug: "cafe-de", status: "published" });
    assert.equal(r.status, 200, r.raw);
    refusedSlug(await update(id, { slug: "cafe" }), 2);
    // Its own group's slug is no clash: group 1's en `hello` under a de translation.
    r = await create({ slug: "hello", lang: "ja", translation_of: 1, status: "published" });
    assert.equal(r.status, 201, r.raw);
    // An own post of another group at that slug is the clash.
    refusedSlug(await create({ slug: "cafe", lang: "fr", status: "published" }), 2);
  });

  test("a slug is one address while off, whichever of two groups is saved first", async () => {
    // A live de translation of group 1 at `rev` is not served at `/rev`, but would be if its
    // group's main went: a main of another group may not take the slug after it.
    const de = await create({ slug: "rev", lang: "sv", translation_of: 1, status: "published" });
    assert.equal(de.status, 201, de.raw);
    refusedSlug(await create({ slug: "rev", status: "published" }), de.json.id);
    // Two translations of different groups.
    refusedSlug(await create({ slug: "rev", lang: "fr", translation_of: 5, status: "published" }), de.json.id);
    // The same group's other versions are no clash, and neither is a draft.
    let r = await create({ slug: "rev", lang: "ko", translation_of: 1, status: "published" });
    assert.equal(r.status, 201, r.raw);
    r = await create({ slug: "rev", lang: "fr", translation_of: 5 });
    assert.equal(r.status, 201, r.raw);
    refusedSlug(await update(r.json.id, { status: "published" }), de.json.id);
  });

  test("restoring a post to a live status is a save: refused at a taken or router-owned slug, the post staying in the trash", async () => {
    const a = await create({ slug: "rs", status: "published" });
    assert.equal(a.status, 201, a.raw);
    assert.equal((await api("POST", `/posts/${a.json.id}/trash`)).status, 200);
    const b = await create({ slug: "rs", lang: "vi", status: "published" });
    assert.equal(b.status, 201, b.raw);
    refusedSlug(await api("POST", `/posts/${a.json.id}/restore`), b.json.id);
    assert.equal(w.query(`SELECT status FROM posts WHERE id = ${a.json.id}`)[0].status, "trashed");
    // A router-owned slug (a post saved while by_lang, trashed since).
    w.exec(`INSERT INTO posts (id, kind, translation_group, lang, slug, status, trashed_from, author_id, title, markdown, html, created_at, updated_at)
      VALUES (9500, 'post', 9500, 'nl', 'tag', 'trashed', 'published', 1, 'Tag', 'x', '<p>x</p>', ${T}, ${T})`);
    let r = await api("POST", "/posts/9500/restore");
    assert.equal(r.status, 400, r.raw);
    assert.deepEqual(r.json, { error: "input.invalid", field: "slug" });
    assert.equal(w.query("SELECT status FROM posts WHERE id = 9500")[0].status, "trashed", "refused: still in the trash");
    // A draft restores onto a taken slug: it is no live holder.
    const d = await create({ slug: "rs", lang: "fr" });
    assert.equal(d.status, 201, d.raw);
    assert.equal((await api("POST", `/posts/${d.json.id}/trash`)).status, 200);
    r = await api("POST", `/posts/${d.json.id}/restore`);
    assert.equal(r.status, 200, r.raw);
    assert.equal(r.json.status, "draft");
    // Once the other is out of the way, the restore works; a draft restores anywhere.
    assert.equal((await api("POST", `/posts/${b.json.id}/trash`)).status, 200);
    r = await api("POST", `/posts/${a.json.id}/restore`);
    assert.equal(r.status, 200, r.raw);
    assert.equal(r.json.status, "published");
  });

  test("a new post going live at a router-owned slug is 400, whatever its language", async () => {
    const bad = { error: "input.invalid", field: "slug" };
    for (const body of [
      { slug: "tag", status: "published" },
      { slug: "tag", lang: "vi", status: "published" },
      { slug: "tag", lang: "fr", translation_of: 1, status: "published" },
      { slug: "series", lang: "de", translation_of: 3, status: "scheduled", published_at: Date.now() + 86_400_000 },
    ]) {
      const r = await create(body);
      assert.equal(r.status, 400, r.raw);
      assert.deepEqual(r.json, bad, JSON.stringify(body));
    }
    // A draft may carry the word: going live is what is refused.
    const d = await create({ slug: "tag", lang: "de" });
    assert.equal(d.status, 201, d.raw);
    const r = await update(d.json.id, { status: "published" });
    assert.equal(r.status, 400, r.raw);
  });

  test("a second version of a group in one language is 409 at lang, naming the version", async () => {
    const before = posts();
    let r = await create({ slug: "bonjour-2", lang: "fr", translation_of: 1 });
    assert.equal(r.status, 409, r.raw);
    const fr = w.query("SELECT id FROM posts WHERE translation_group = 1 AND lang = 'fr'")[0].id;
    assert.deepEqual(r.json, { error: "store.conflict", field: "lang", post_id: fr });
    assert.equal(posts(), before);
    // The same through an update that moves a version onto a taken language.
    const d = await create({ slug: "bonjour-3", lang: "it", translation_of: 1 });
    assert.equal(d.status, 201, d.raw);
    r = await update(d.json.id, { lang: "fr" });
    assert.equal(r.status, 409, r.raw);
    assert.deepEqual(r.json, { error: "store.conflict", field: "lang", post_id: fr });
  });

  test("a read token is refused before any language rule", async () => {
    const r = await create({ slug: "nope" }, READ);
    assert.equal(r.status, 403, r.raw);
    assert.equal(r.json.error, "auth.forbidden");
  });

  test("a stored post keeps its language and may move to any other", async () => {
    let r = await update(2, { title: "Ca phe sua" });
    assert.equal(r.status, 200, r.raw);
    assert.equal(r.json.lang, "vi");
    r = await update(2, { lang: "vi", title: "Ca phe da" });
    assert.equal(r.status, 200, r.raw);
    // Alone in its group and still the one at `/cafe`: no clash, so it may move.
    r = await update(2, { lang: "fr" });
    assert.equal(r.status, 200, r.raw);
    assert.equal(r.json.lang, "fr");
    r = await update(2, { lang: "vi" });
    assert.equal(r.status, 200, r.raw);
  });

  test("publishing at a slug a listed post of another language holds is refused, naming it", async () => {
    // Post 2 (vi `cafe`) is off's post at `/cafe`.
    refusedSlug(await create({ slug: "cafe", status: "published" }), 2);
    refusedSlug(await create({ slug: "cafe", kind: "page", status: "published" }), 2);
    // A draft is not listed: saved; going live is refused, under a new slug it is not.
    const d = await create({ slug: "cafe" });
    assert.equal(d.status, 201, d.raw);
    refusedSlug(await update(d.json.id, { status: "published" }), 2);
    refusedSlug(await update(d.json.id, { status: "scheduled", published_at: Date.now() + 86_400_000 }), 2);
    let r = await update(d.json.id, { status: "published", slug: "cafe-en" });
    assert.equal(r.status, 200, r.raw);
    // A live post moved onto the slug.
    refusedSlug(await update(d.json.id, { slug: "cafe" }), 2);
    // A body edit of a live post passes.
    r = await update(d.json.id, { markdown: "More words." });
    assert.equal(r.status, 200, r.raw);
  });

  test("a translation in the main language becomes its group's listed post: its slug is checked", async () => {
    // Group 3 is listed by vi `pho`; an en version would replace it at `/<slug>`.
    refusedSlug(await create({ slug: "cafe", lang: "en", translation_of: 3, status: "published" }), 2);
    const r = await create({ slug: "pho-en", lang: "en", translation_of: 3, status: "published" });
    assert.equal(r.status, 201, r.raw);
    assert.equal(r.json.translation_group, 3);
  });

  test("a move to the main language that makes the post listed is checked", async () => {
    // fr `shared` (7) in en would list group 6 at `/shared`, where vi `shared` (8) is.
    const before = posts();
    refusedSlug(await update(7, { lang: "en" }), 8);
    assert.equal(posts(), before);
    const r = await update(6, { lang: "en" });
    assert.equal(r.status, 200, r.raw);
    assert.equal(r.json.lang, "en");
  });

  test("a scheduled post holds its slug: publishing or scheduling another there is refused", async () => {
    const tomorrow = Date.now() + 86_400_000;
    const a = await create({ slug: "sch", status: "scheduled", published_at: tomorrow });
    assert.equal(a.status, 201, a.raw);
    // vi draft 20 at `sch` would be served there too once the cron publishes post a.
    refusedSlug(await update(20, { status: "published" }), a.json.id);
    const b = await create({ slug: "sch2", status: "scheduled", published_at: tomorrow });
    assert.equal(b.status, 201, b.raw);
    refusedSlug(await update(21, { status: "scheduled", published_at: tomorrow + 1000 }), b.json.id);
  });

  test("a stored post of another language going live at a router-owned slug is refused", async () => {
    // Off serves vi `tag` at `/tag`, the tag index's address.
    const r = await update(22, { status: "published" });
    assert.equal(r.status, 400, r.raw);
    assert.deepEqual(r.json, { error: "input.invalid", field: "slug" });
    // Still editable as a draft, and live under another slug.
    let ok = await update(22, { title: "Still a draft" });
    assert.equal(ok.status, 200, ok.raw);
    ok = await update(22, { status: "published", slug: "the-tag" });
    assert.equal(ok.status, 200, ok.raw);
  });

  test("a listed post's slug change onto another listed post's slug is refused", async () => {
    refusedSlug(await update(5, { slug: "cafe" }), 2);
    const r = await update(5, { slug: "banh-mi" });
    assert.equal(r.status, 200, r.raw);
  });
});

describe("mcp while off", () => {
  async function rpc(method, params) {
    const res = await fetch(`${w.url}/mcp`, {
      method: "POST",
      headers: { authorization: `Bearer ${OWNER}`, "content-type": "application/json", accept: "application/json, text/event-stream" },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, ...(params ? { params } : {}) }),
    });
    const body = await res.json();
    assert.equal(res.status, 200, JSON.stringify(body));
    return body.result;
  }
  const tool = (name, args) => rpc("tools/call", { name, arguments: args });

  test("post_create without lang makes an en post; with vi it makes a vi one", async () => {
    const ok = await tool("post_create", { slug: "by-mcp", title: "By MCP", markdown: "Words." });
    assert.equal(ok.isError, false, JSON.stringify(ok));
    assert.equal(ok.structuredContent.lang, "en");
    const vi = await tool("post_create", { lang: "vi", slug: "boi-mcp", title: "MCP", markdown: "Words." });
    assert.equal(vi.isError, false, JSON.stringify(vi));
    assert.equal(vi.structuredContent.lang, "vi");
  });

  test("the tool list says lang is optional and the main language while off", async () => {
    const { tools } = await rpc("tools/list");
    const create = tools.find((t) => t.name === "post_create");
    assert.ok(!create.inputSchema.required.includes("lang"));
    assert.match(create.description, /`multilang` is off/);
    assert.match(tools.find((t) => t.name === "post_update").description, /`multilang` is off/);
  });
});

describe("by_lang keeps today's rules", () => {
  before(() => setMode("by_lang"));

  test("any language, translations and a slug another language holds are allowed", async () => {
    let r = await create({ slug: "xin-chao-2", lang: "vi", status: "published" });
    assert.equal(r.status, 201, r.raw);
    r = await create({ slug: "bonjour-4", lang: "es", translation_of: 1, status: "published" });
    assert.equal(r.status, 201, r.raw);
    // vi `cafe` lives at /vi/cafe: an en `cafe` is at /cafe.
    r = await create({ slug: "cafe", lang: "en", status: "published" });
    assert.equal(r.status, 201, r.raw);
    r = await update(8, { lang: "pt" });
    assert.equal(r.status, 200, r.raw);
    assert.equal(r.json.lang, "pt");
  });
});

describe("the post list and read name the other languages", () => {
  before(() => setMode("off"));
  const get = (path) => api("GET", path);

  test("GET a post lists every version of its group, itself included", async () => {
    const r = await get("/posts/3");
    assert.equal(r.status, 200, r.raw);
    assert.deepEqual(
      r.json.translations.map((t) => [t.id, t.lang, t.status, t.slug, t.title]),
      w.query("SELECT id, lang, status, slug, title FROM posts WHERE translation_group = 3 ORDER BY lang, id").map((t) => [t.id, t.lang, t.status, t.slug, t.title]),
    );
    assert.ok(r.json.translations.length >= 2, r.raw);
  });

  test("the list has one row per group outside the trash, with langs, and counts groups", async () => {
    const r = await get("/posts?limit=100&order=published");
    assert.equal(r.status, 200, r.raw);
    const groups = r.json.posts.map((p) => p.translation_group);
    assert.equal(new Set(groups).size, groups.length, "one row per group");
    const row = r.json.posts.find((p) => p.translation_group === 3);
    assert.deepEqual(
      row.langs.map((l) => [l.id, l.lang, l.status]),
      w.query("SELECT id, lang, status FROM posts WHERE translation_group = 3 ORDER BY lang").map((l) => [l.id, l.lang, l.status]),
    );
    const live = w.query("SELECT COUNT(DISTINCT translation_group) AS n FROM posts WHERE status = 'published'")[0].n;
    assert.equal(r.json.counts.published, live);
  });

  test("the trash lists and counts every version", async () => {
    const v = w.query("SELECT id FROM posts WHERE translation_group = 3 ORDER BY id");
    for (const { id } of v) {
      const t = await api("POST", `/posts/${id}/trash`);
      assert.equal(t.status, 200, t.raw);
    }
    const r = await get("/posts?status=trashed&limit=100");
    assert.deepEqual(
      r.json.posts.filter((p) => p.translation_group === 3).map((p) => p.id).sort((a, b) => a - b),
      v.map((x) => x.id),
    );
    assert.equal(r.json.counts.trashed, w.query("SELECT COUNT(*) AS n FROM posts WHERE status = 'trashed'")[0].n);
  });
});
