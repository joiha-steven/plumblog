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
const sha = (s) => createHash("sha256").update(s).digest("hex");

let worker;
before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (1, 1, 'boss', '${sha(OWNER)}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T}), ('site_languages', '["en","vi","fr"]', ${T});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '"by_lang"', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`,
  });
});
after(async () => {
  await worker?.stop();
});

async function api(method, path, body, as = OWNER) {
  const res = await fetch(`${worker.url}/api/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${as}`, origin: worker.url, "content-type": "application/json" },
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

test("post to page and back changes every translation, drafts and trashed ones too", async () => {
  const en = await create({ slug: "trip", title: "Trip" });
  const vi = await create({ slug: "chuyen", title: "Chuyen", lang: "vi", translation_of: en.id });
  const fr = await create({ slug: "voyage", title: "Voyage", lang: "fr", translation_of: en.id, status: "draft" });
  const ids = [en.id, vi.id, fr.id];
  assert.equal((await api("POST", `/posts/${fr.id}/trash`)).status, 200);
  assert.ok((await page("/feed.xml")).includes("/trip"));
  const stale = (await get(en.id)).version;

  const made = await patch(vi.id, { kind: "page" });
  assert.equal(made.status, 200, made.raw);
  assert.deepEqual(await kinds(ids), ["page", "page", "page"]);
  assert.equal(made.json.translations_changed, 2, made.raw);
  for (const path of ["/feed.xml", "/vi/feed.xml"]) {
    const xml = await page(path);
    assert.ok(!xml.includes("/trip") && !xml.includes("/vi/chuyen"), `${path} lists no page`);
  }
  // A sibling's editor still holding the old version cannot write the old kind back.
  const late = await api("PATCH", `/posts/${en.id}`, { expected_version: stale, kind: "post" });
  assert.equal(late.status, 409, late.raw);

  const back = await patch(en.id, { kind: "post" });
  assert.equal(back.status, 200, back.raw);
  assert.equal(back.json.translations_changed, 2, back.raw);
  assert.deepEqual(await kinds(ids), ["post", "post", "post"]);
  assert.ok((await page("/feed.xml")).includes("/trip"));
  assert.ok((await page("/vi/feed.xml")).includes("/vi/chuyen"));
  // A save that leaves the kind alone says nothing about translations.
  assert.equal("translations_changed" in (await patch(en.id, { title: "Trip 2" })).json, false);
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
