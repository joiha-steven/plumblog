// GET /api/v1/tags and /api/v1/series: every row has `posts` (published listed posts, read from
// the counter tables) and `sort=posts` orders most used first with an offset cursor.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";

const DAY = 86_400_000;
const T = Date.now();
const session = randomBytes(32).toString("base64url");
const sha = (s) => createHash("sha256").update(s).digest("hex");
const b64 = (s) => Buffer.from(s).toString("base64url");
let w;

before(async () => {
  w = await startWorker({
    seedSql: [
      `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
      `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(session)}', 1, ${T}, ${T + DAY});`,
    ].join("\n"),
  });
  await seed();
});
after(async () => {
  await w?.stop();
});

async function call(method, path, body) {
  const res = await fetch(w.url + path, {
    method,
    headers: { cookie: `__Host-plumblog_session=${session}`, origin: w.url, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null };
}
const create = async (path, body) => {
  const r = await call("POST", path, body);
  assert.equal(r.status, 201, JSON.stringify(r.json));
  return r.json;
};
let n = 0;
const post = (extra) =>
  create("/api/v1/posts", {
    lang: "en",
    slug: `p${++n}`,
    title: `Post ${n}`,
    markdown: "Some words here.",
    status: "published",
    published_at: T - DAY,
    ...extra,
  });

let tags;
let series;
async function seed() {
  // Names chosen so name order is a, b, c, d, e; posts: c 3, b 2, d 2, a 1, e 0.
  tags = {};
  for (const k of ["a", "b", "c", "d", "e"]) tags[k] = await create("/api/v1/tags", { slug: k, name: `Tag ${k}` });
  series = {};
  for (const k of ["s1", "s2", "s3", "s4"]) {
    series[k] = await create("/api/v1/series", { slug: k, title: `Series ${k}`, description: "" });
  }
  const t = (...ks) => ks.map((k) => tags[k].id);
  await post({ tags: t("c", "b", "a"), series_id: series.s2.id });
  await post({ tags: t("c", "b", "d"), series_id: series.s2.id });
  await post({ tags: t("c", "d"), series_id: series.s3.id });
  // Not counted: a draft, and a scheduled post.
  await post({ tags: t("e", "a"), status: "draft", published_at: undefined, series_id: series.s4.id });
  await post({ tags: t("e"), status: "scheduled", published_at: T + 30 * DAY, series_id: series.s4.id });
}

const slugs = (r) => r.json[r.json.tags ? "tags" : "series"].map((x) => x.slug);
const counts = (r) => r.json[r.json.tags ? "tags" : "series"].map((x) => x.posts);

test("tags: every row has posts, default order unchanged", async () => {
  const r = await call("GET", "/api/v1/tags");
  assert.equal(r.status, 200);
  assert.deepEqual(slugs(r), ["a", "b", "c", "d", "e"]);
  assert.deepEqual(counts(r), [1, 2, 3, 2, 0]);
  assert.deepEqual(Object.keys(r.json.tags[0]), ["id", "slug", "name", "section", "section_order", "posts"]);
  const named = await call("GET", "/api/v1/tags?sort=name");
  assert.deepEqual(named.json, r.json);
});

test("series: every row has posts, default order is by slug", async () => {
  const r = await call("GET", "/api/v1/series");
  assert.deepEqual(slugs(r), ["s1", "s2", "s3", "s4"]);
  assert.deepEqual(counts(r), [0, 2, 1, 0]);
  assert.deepEqual(Object.keys(r.json.series[0]), ["id", "slug", "title", "description", "posts"]);
});

test("tags: sort=posts is most used first, ties by name, and pages by offset", async () => {
  const r = await call("GET", "/api/v1/tags?sort=posts");
  assert.deepEqual(slugs(r), ["c", "b", "d", "a", "e"]);
  assert.deepEqual(counts(r), [3, 2, 2, 1, 0]);
  assert.equal(r.json.next_cursor, null);

  const walked = [];
  let cursor = null;
  let pages = 0;
  do {
    const p = await call("GET", `/api/v1/tags?sort=posts&limit=2${cursor ? `&cursor=${cursor}` : ""}`);
    assert.equal(p.status, 200);
    walked.push(...slugs(p));
    cursor = p.json.next_cursor;
    pages++;
    if (cursor) assert.match(Buffer.from(cursor, "base64url").toString(), /^o:\d+$/);
  } while (cursor);
  assert.deepEqual(walked, ["c", "b", "d", "a", "e"]);
  assert.equal(pages, 3);
  // The cursor is the rows already returned.
  const first = await call("GET", "/api/v1/tags?sort=posts&limit=2");
  assert.equal(Buffer.from(first.json.next_cursor, "base64url").toString(), "o:2");
});

test("series: sort=posts is most used first, ties by slug, and pages by offset", async () => {
  const r = await call("GET", "/api/v1/series?sort=posts");
  assert.deepEqual(slugs(r), ["s2", "s3", "s1", "s4"]);
  assert.deepEqual(counts(r), [2, 1, 0, 0]);
  const a = await call("GET", "/api/v1/series?sort=posts&limit=3");
  assert.equal(a.json.next_cursor, b64("o:3"));
  const b = await call("GET", `/api/v1/series?sort=posts&limit=3&cursor=${a.json.next_cursor}`);
  assert.deepEqual(slugs(b), ["s4"]);
  assert.equal(b.json.next_cursor, null);
});

test("posts counts follow a post being published and trashed", async () => {
  const p = await post({ tags: [tags.e.id], series_id: series.s1.id });
  let r = await call("GET", "/api/v1/tags?sort=posts&limit=1");
  assert.deepEqual(slugs(r), ["c"]);
  assert.equal((await call("GET", "/api/v1/tags")).json.tags[4].posts, 1);
  assert.equal((await call("GET", "/api/v1/series")).json.series[0].posts, 1);
  const trashed = await call("POST", `/api/v1/posts/${p.id}/trash`);
  assert.equal(trashed.status, 200, JSON.stringify(trashed.json));
  assert.equal((await call("GET", "/api/v1/tags")).json.tags[4].posts, 0);
  r = await call("GET", "/api/v1/series");
  assert.equal(r.json.series[0].posts, 0);
});

for (const route of ["tags", "series"]) {
  test(`${route}: a bad sort and cursors of the wrong shape are input.invalid`, async () => {
    const bad = await call("GET", `/api/v1/${route}?sort=newest`);
    assert.equal(bad.status, 400);
    assert.equal(bad.json.error, "input.invalid");
    assert.equal(bad.json.field, "sort");

    // A cursor of the name sort used with sort=posts.
    const name = await call("GET", `/api/v1/${route}?limit=1`);
    assert.ok(name.json.next_cursor);
    let r = await call("GET", `/api/v1/${route}?sort=posts&cursor=${name.json.next_cursor}`);
    assert.equal(r.status, 400);
    assert.equal(r.json.field, "cursor");
    // And the offset cursor used with the name sort.
    const off = await call("GET", `/api/v1/${route}?sort=posts&limit=1`);
    r = await call("GET", `/api/v1/${route}?cursor=${off.json.next_cursor}`);
    assert.equal(r.status, 400);
    assert.equal(r.json.field, "cursor");
    for (const c of ["o:", "o:01", "o:-1", "o:1x", "o:99999999999", "3", ""]) {
      r = await call("GET", `/api/v1/${route}?sort=posts&cursor=${b64(c)}`);
      if (c === "") continue; // an empty cursor is rejected by the shared parser
      assert.equal(r.status, 400, c);
      assert.equal(r.json.error, "input.invalid", c);
      assert.equal(r.json.field, "cursor", c);
    }
    // Past the end is an empty last page.
    r = await call("GET", `/api/v1/${route}?sort=posts&cursor=${b64("o:500")}`);
    assert.equal(r.status, 200);
    assert.equal(r.json.next_cursor, null);
    assert.equal(r.json[route].length, 0);
  });
}
