// What turning off, and a new main language while off (crates/worker/src/api/v1/lang_budget.rs
// `slug_check`), may not leave behind. Off serves one post per group at `/<slug>`, the group's
// post in the main language else its original, and a version takes the group's place as soon as
// the others are taken down, so any two live posts of different groups with one slug are a
// clash, in any language. Group 1 has en `a` and fr `x`, group 3 only en `x`: off is refused,
// 409 `settings.multilang_slug_clash`, with nothing written; renamed, it is allowed. A live
// post or page with a router-owned slug (`tag`...) in any language refuses turning off and a
// main-language change, 409 with its `post_id`.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { startWorker } from "./harness.mjs";

const T = Date.now();
const OWNER = `plb_${randomBytes(32).toString("base64url")}`;
const sha = (s) => createHash("sha256").update(s).digest("hex");

let w;
before(async () => {
  w = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (1, 1, 'boss', '${sha(OWNER)}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('site_lang', '"en"', ${T}), ('site_languages', '["en","fr"]', ${T}),
        ('multilang', '"by_lang"', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`,
  });
  w.exec(`INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) VALUES
      (1, 'post', 1, 'en', 'a', 'published', ${T - 3}, 1, 'A', 'Words.', '<p>Words.</p>', ${T}, ${T}),
      (2, 'post', 1, 'fr', 'x', 'published', ${T - 2}, 1, 'X', 'Words.', '<p>Words.</p>', ${T}, ${T}),
      (3, 'post', 3, 'en', 'x', 'published', ${T - 1}, 1, 'X', 'Words.', '<p>Words.</p>', ${T}, ${T});`);
});
after(async () => {
  await w?.stop();
});

async function call(method, key, value) {
  const res = await fetch(`${w.url}/api/v1/settings/${key}`, {
    method,
    headers: { authorization: `Bearer ${OWNER}`, origin: w.url, "content-type": "application/json" },
    body: value === undefined ? undefined : JSON.stringify({ value }),
  });
  const raw = await res.text();
  return { status: res.status, json: raw ? JSON.parse(raw) : null, raw };
}

const rows = (sql) => JSON.stringify(w.query(sql));
/** Settings and every listing table, in order: equal snapshots mean nothing was written. */
const tables = () => ({
  settings: rows("SELECT key, value_json, updated_at FROM settings ORDER BY key"),
  listing: rows("SELECT * FROM listing ORDER BY grp, lang"),
  tags: rows("SELECT * FROM tag_listing ORDER BY grp, lang, tag_id"),
  counts: rows("SELECT * FROM listing_counts ORDER BY kind, lang, key_id"),
  frozen: rows("SELECT * FROM listing_frozen ORDER BY lang"),
  dirty: rows("SELECT * FROM listing_dirty ORDER BY grp"),
});

test("off is refused while another group's live version shares a slug (group 1's fr `x`, group 3's en `x`)", async () => {
  const before = tables();
  const r = await call("PUT", "multilang", "off");
  assert.equal(r.status, 409, r.raw);
  assert.equal(r.json.error, "settings.multilang_slug_clash");
  assert.deepEqual(r.json.clashes, [[2, 3]]);
  assert.deepEqual(
    r.json.clash_posts,
    w.query("SELECT id, title, slug, lang FROM posts WHERE id IN (2, 3) ORDER BY id"),
  );
  assert.deepEqual(tables(), before, "nothing written");
});

test("renamed, turning off and a new main language are allowed", async () => {
  w.exec("UPDATE posts SET slug = 'x-en' WHERE id = 3");
  let r = await call("PUT", "multilang", "off");
  assert.equal(r.status, 204, r.raw);
  r = await call("PUT", "site_lang", "fr");
  assert.equal(r.status, 204, r.raw);
  assert.equal(w.query("SELECT value_json FROM settings WHERE key = 'site_lang'")[0].value_json, '"fr"');
});

test("a main-language change while off is refused while a live post, scheduled post or page has a router-owned slug", async () => {
  const bad = (id, kind, status) =>
    `INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
       VALUES (${id}, '${kind}', ${id}, 'fr', 'tag', '${status}', ${T}, 1, 'Tag', 'x', '<p>x</p>', ${T}, ${T})`;
  for (const [id, kind, status] of [[9101, "post", "scheduled"], [9102, "page", "published"], [9103, "post", "published"]]) {
    w.exec(bad(id, kind, status));
    const before = tables();
    const r = await call("PUT", "site_lang", "en");
    assert.equal(r.status, 409, `${kind} ${status}: ${r.raw}`);
    assert.equal(r.json.error, "settings.multilang_slug_clash");
    assert.equal(r.json.post_id, id);
    assert.deepEqual(tables(), before, "nothing written");
    w.exec(`DELETE FROM posts WHERE id = ${id}`);
  }
  // A draft is no loss: allowed again, and back.
  w.exec(bad(9104, "post", "draft"));
  let r = await call("PUT", "site_lang", "en");
  assert.equal(r.status, 204, r.raw);
  r = await call("PUT", "site_lang", "fr");
  assert.equal(r.status, 204, r.raw);
  w.exec("DELETE FROM posts WHERE id = 9104");
});

test("a router-owned slug in the new main language is found too: by_lang, site_lang vi, then off is refused", async () => {
  // by_lang allows a vi post `tag` (at /vi/tag) and changing site_lang unchecked; off would then
  // serve it at /tag where the router answers: refused with the post named.
  let r = await call("PUT", "multilang", "by_lang");
  assert.equal(r.status, 204, r.raw);
  r = await call("PUT", "site_lang", "en");
  assert.equal(r.status, 204, r.raw);
  w.exec(`INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
    VALUES (9105, 'post', 9105, 'vi', 'tag', 'published', ${T}, 1, 'Tag', 'x', '<p>x</p>', ${T}, ${T})`);
  r = await call("PUT", "site_lang", "vi");
  assert.equal(r.status, 204, r.raw);
  r = await call("PUT", "multilang", "off");
  assert.equal(r.status, 409, r.raw);
  assert.equal(r.json.error, "settings.multilang_slug_clash");
  assert.equal(r.json.post_id, 9105);
  w.exec("DELETE FROM posts WHERE id = 9105");
  r = await call("PUT", "multilang", "off");
  assert.equal(r.status, 204, r.raw);
});
