// A post's kind (post or page) belongs to its whole translation group (#911): changing it on one
// translation changes every one, in the same write. Real Worker over HTTP.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { startWorker } from "./harness.mjs";

const T = Date.now();
const DAY = 86_400_000;
const token = () => `plb_${randomBytes(32).toString("base64url")}`;
const OWNER = token();
const SESSION = randomBytes(32).toString("base64url");
const sha = (s) => createHash("sha256").update(s).digest("hex");

let worker;
before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (1, 1, 'boss', '${sha(OWNER)}', 'owner', ${T}, NULL, NULL);
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(SESSION)}', 1, ${T}, ${T + 29 * DAY});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T}), ('site_languages', '["en","vi","fr","de","ja"]', ${T});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '"by_lang"', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`,
  });
});
after(async () => {
  await worker?.stop();
});

async function api(method, path, body, as = OWNER) {
  const res = await fetch(`${worker.url}/api/v1${path}`, {
    method,
    headers: { ...(as === SESSION ? { cookie: `__Host-plumblog_session=${SESSION}` } : { authorization: `Bearer ${as}` }), origin: as === SESSION ? "https://blog.test" : worker.url, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const raw = await res.text();
  return { status: res.status, raw, json: raw ? JSON.parse(raw) : null };
}
const create = async (post, as) => {
  const r = await api("POST", "/posts", { markdown: "Some words here.", status: "published", ...(post.status === "draft" ? {} : { published_at: T - DAY }), ...post }, as);
  assert.equal(r.status, 201, r.raw);
  return r.json;
};
const get = async (id) => (await api("GET", `/posts/${id}`)).json;
const kinds = async (ids) => Promise.all(ids.map(async (id) => (await get(id)).kind));
const patch = async (id, body, as) => api("PATCH", `/posts/${id}`, { expected_version: (await get(id)).version, ...body }, as);
const page = async (path) => (await fetch(`${worker.url}${path}`)).text();

/** What a kind change may touch on each post, to compare before and after. */
const states = async (ids) => Promise.all(ids.map(async (id) => {
  const { kind, status, slug, title, version } = await get(id);
  return { kind, status, slug, title, version };
}));
const YEAR = `/archive/${new Date(T - DAY).getUTCFullYear()}`;
const LISTS = ["/", "/vi/", "/feed.xml", "/vi/feed.xml", "/feed.json", YEAR, "/sitemap.xml"];
/** Reads every list twice, so the next read is a cache hit unless something changed. */
const warm = async () => {
  for (const path of [...LISTS, ...LISTS]) await page(path);
  for (const path of LISTS) assert.equal(await cached(path), "hit", `${path} is cached`);
};
const cached = async (path) => {
  const res = await fetch(`${worker.url}${path}`);
  await res.text();
  return res.headers.get("x-plumblog-cache");
};

test("post to page and back changes every translation: draft, scheduled and trashed ones too", async () => {
  const en = await create({ slug: "trip", title: "Trip" });
  const of = (lang, slug, more) => create({ lang, slug, title: slug, translation_of: en.id, ...more });
  await create({ slug: "stays", title: "Stays" }); // keeps the lists from being empty
  await create({ slug: "o-lai", title: "O lai", lang: "vi" });
  const vi = await of("vi", "chuyen");
  const fr = await of("fr", "voyage", { status: "draft" });
  const de = await of("de", "reise", { status: "scheduled", published_at: T + 30 * DAY });
  const ja = await of("ja", "tabi");
  assert.equal((await api("POST", `/posts/${ja.id}/trash`)).status, 200);
  const ids = [en.id, vi.id, fr.id, de.id, ja.id];
  const was = await states(ids);
  assert.deepEqual(was.map((s) => s.status), ["published", "published", "draft", "scheduled", "trashed"]);
  const moved = (kind, n) => was.map((s) => ({ ...s, kind, version: s.version + n }));
  assert.ok((await page("/feed.xml")).includes("/trip"));

  await warm();
  const made = await patch(vi.id, { kind: "page" });
  assert.equal(made.status, 200, made.raw);
  assert.equal(made.json.translations_changed, 4, made.raw);
  assert.deepEqual(await states(ids), moved("page", 1));
  for (const path of LISTS) {
    assert.equal(await cached(path), "miss", `${path} is built again`);
    if (path === "/sitemap.xml") continue; // pages are in the sitemap too
    const body = await page(path);
    assert.ok(!body.includes("/trip") && !body.includes("/chuyen"), `${path} lists no page`);
  }

  await warm();
  const back = await patch(en.id, { kind: "post" });
  assert.equal(back.status, 200, back.raw);
  assert.equal(back.json.translations_changed, 4, back.raw);
  assert.deepEqual(await states(ids), moved("post", 2));
  for (const path of LISTS) assert.equal(await cached(path), "miss", `${path} is built again`);
  for (const path of ["/", "/feed.xml", "/feed.json", YEAR, "/sitemap.xml"]) assert.ok((await page(path)).includes("/trip"), path);
  for (const path of ["/vi/", "/vi/feed.xml", "/sitemap.xml"]) assert.ok((await page(path)).includes("/vi/chuyen"), path);
  // A save that leaves the kind alone says nothing about translations.
  assert.equal("translations_changed" in (await patch(en.id, { title: "Trip 2" })).json, false);
});

test("a translation's editor from before the change gets a 409, whatever it saves", async () => {
  const en = await create({ slug: "stale", title: "Stale" });
  const vi = await create({ slug: "cu", title: "Cu", lang: "vi", translation_of: en.id, status: "draft" });
  assert.equal((await patch(en.id, { kind: "page" })).status, 200);
  const now = await states([en.id, vi.id]);
  for (const body of [{ title: "Typed before" }, { kind: "post" }]) {
    const late = await api("PATCH", `/posts/${vi.id}`, { expected_version: vi.version, ...body });
    assert.equal(late.status, 409, late.raw);
    assert.deepEqual(await states([en.id, vi.id]), now, "nothing was written");
  }
});

test("a post with no translations changes alone, both ways", async () => {
  const solo = await create({ slug: "solo", title: "Solo" });
  const other = await create({ slug: "other", title: "Other" });
  for (const kind of ["page", "post"]) {
    const r = await patch(solo.id, { kind });
    assert.equal(r.status, 200, r.raw);
    assert.equal(r.json.translations_changed, 0, r.raw);
    assert.deepEqual(await kinds([solo.id, other.id]), [kind, "post"]);
  }
});

test("a kind change refused for its slug changes no version of the group", async () => {
  const en = await create({ slug: "mine", title: "Mine" });
  const vi = await create({ slug: "cua-toi", title: "Cua toi", lang: "vi", translation_of: en.id });
  const fr = await create({ slug: "le-mien", title: "Le mien", lang: "fr", translation_of: en.id, status: "draft" });
  const holder = await create({ slug: "held", title: "Held" });
  const ids = [en.id, vi.id, fr.id, holder.id];
  const was = await states(ids);
  const refused = async (id, body, why) => {
    const r = await patch(id, { kind: "page", ...body });
    assert.equal(r.status, 409, `${why}: ${r.raw}`);
    assert.deepEqual(await states(ids), was, why);
    return r.json;
  };
  await refused(en.id, { slug: "held" }, "taken in its own language");
  // Off, a slug is one address for every language: a clash the store's unique index cannot see.
  assert.ok((await api("PUT", "/settings/multilang", { value: "off" })).status < 300);
  try {
    const r = await refused(vi.id, { slug: "held" }, "taken in another language while off");
    assert.equal(r.post_id, holder.id);
    assert.equal(r.field, "slug");
    await refused(fr.id, { slug: "held", status: "published", published_at: T - DAY }, "a draft going live");
  } finally {
    assert.ok((await api("PUT", "/settings/multilang", { value: "by_lang" })).status < 300);
  }
});

test("with multilingual off, translations sharing a slug change kind together", async () => {
  const en = await create({ slug: "about", title: "About" });
  const vi = await create({ slug: "about", title: "Gioi thieu", lang: "vi", translation_of: en.id });
  const off = await api("PUT", "/settings/multilang", { value: "off" });
  assert.ok(off.status < 300, off.raw);
  const r = await patch(en.id, { kind: "page" });
  assert.equal(r.status, 200, r.raw);
  assert.deepEqual(await kinds([en.id, vi.id]), ["page", "page"]);
});

// Groups left mixed by a version before #911: the API can no longer make one, so it is written here.
const setKind = (id, kind) => worker.exec(`UPDATE posts SET kind = '${kind}' WHERE id = ${id}`);

test("with multilingual off, a mixed group sharing a slug can be made one kind again", async () => {
  assert.ok((await api("PUT", "/settings/multilang", { value: "by_lang" })).status < 300);
  const en = await create({ slug: "contact", title: "Contact" });
  const vi = await create({ slug: "contact", title: "Lien he", lang: "vi", translation_of: en.id, status: "draft" });
  setKind(en.id, "page");
  assert.ok((await api("PUT", "/settings/multilang", { value: "off" })).status < 300);
  try {
    const r = await patch(vi.id, { kind: "page", status: "published", published_at: T - DAY });
    assert.equal(r.status, 200, r.raw);
    assert.equal(r.json.translations_changed, 0, "the other one was a page already");
    assert.deepEqual(await kinds([en.id, vi.id]), ["page", "page"]);
  } finally {
    assert.ok((await api("PUT", "/settings/multilang", { value: "by_lang" })).status < 300);
  }
});

test("a kind change that moved translations is logged with their ids, the session's own draft too", async () => {
  const lines = () => worker.query("SELECT detail FROM system_log WHERE kind = 'content.changed' ORDER BY id").map((r) => r.detail);
  const en = await create({ slug: "logged", title: "Logged", status: "draft" }, SESSION);
  const vi = await create({ slug: "nhat-ky", title: "Nhat ky", lang: "vi", translation_of: en.id }, SESSION);
  const before = lines().length;
  assert.equal((await patch(en.id, { title: "Autosaved" }, SESSION)).status, 200);
  assert.equal(lines().length, before, "an autosave of the session's own draft is not logged");
  assert.equal((await patch(en.id, { kind: "page" }, SESSION)).status, 200);
  const added = lines().slice(before);
  assert.equal(added.length, 1, added.join("\n"));
  assert.ok(added[0].includes("action\tpost.update") && added[0].includes(`translations\t${vi.id}`) && added[0].includes("kind\tpage"), added[0]);
});

test("a create that keeps losing to a kind change says so, not that the language exists", async () => {
  const en = await create({ slug: "loser", title: "Loser" });
  const vi = await create({ slug: "thua", title: "Thua", lang: "vi", translation_of: en.id });
  // Stands in for a group that changes on every try: its first row says page, no member is one.
  worker.exec(`UPDATE posts SET kind = 'page', translation_group = ${vi.id} WHERE id = ${en.id}`);
  const r = await api("POST", "/posts", { slug: "perdant", title: "Perdant", markdown: "x", lang: "fr", translation_of: vi.id });
  assert.equal(r.status, 409, r.raw);
  assert.deepEqual(r.json, { error: "store.conflict", field: "translation_of" });
});

test("a mixed group whose first post is gone still takes a translation of the member named", async () => {
  const en = await create({ slug: "gone", title: "Gone" });
  const vi = await create({ slug: "mat", title: "Mat", lang: "vi", translation_of: en.id });
  const fr = await create({ slug: "parti", title: "Parti", lang: "fr", translation_of: en.id });
  setKind(vi.id, "page");
  assert.equal((await api("POST", `/posts/${en.id}/trash`)).status, 200);
  assert.ok((await api("DELETE", `/posts/${en.id}`)).status < 300);
  const de = await api("POST", "/posts", { slug: "weg", title: "Weg", markdown: "x", lang: "de", translation_of: fr.id });
  assert.equal(de.status, 201, de.raw);
  assert.equal(de.json.kind, "post");
});
