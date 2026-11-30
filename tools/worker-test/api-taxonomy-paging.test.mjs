// GET /api/v1/tags (by display name) and /api/v1/series (by slug) page with a keyset cursor,
// like the post list. 101 rows at limit 100 is the case that needs the probe row: next_cursor
// must be set.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";

const DAY = 86_400_000;
const T = Date.now();
const session = randomBytes(32).toString("base64url");
const sha = (s) => createHash("sha256").update(s).digest("hex");
let w;

before(async () => {
  w = await startWorker({
    seedSql: [
      `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
      `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(session)}', 1, ${T}, ${T + DAY});`,
    ].join("\n"),
  });
});
after(async () => {
  await w?.stop();
});

async function get(path) {
  const res = await fetch(w.url + path, { headers: { cookie: `__Host-plumblog_session=${session}` } });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}
async function send(method, path, body, status) {
  const res = await fetch(w.url + path, {
    method,
    headers: { cookie: `__Host-plumblog_session=${session}`, origin: w.url, "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  const text = await res.text();
  assert.equal(res.status, status, text);
  return JSON.parse(text);
}
const post = (path, body) => send("POST", path, body, 201);
const b64 = (s) => Buffer.from(s).toString("base64url");

/** Every item of a list, `limit` per page. */
async function walk(route, key, limit) {
  const seen = [];
  let cursor = null;
  do {
    const r = await get(`/api/v1/${route}?limit=${limit}${cursor ? `&cursor=${cursor}` : ""}`);
    assert.equal(r.status, 200, r.text);
    seen.push(...r.json[key]);
    cursor = r.json.next_cursor;
  } while (cursor);
  return seen;
}

// Tags order by name ("Name 900" is p-100, numbers by value), series by slug.
for (const [route, key, mk, order] of [
  ["tags", "tags", (slug, i) => ({ slug, name: `Name ${1000 - i}` }), (slugs) => slugs.toReversed()],
  ["series", "series", (slug, i) => ({ slug, title: `Title ${1000 - i}` }), (slugs) => slugs],
]) {
  test(`${route}: empty list`, async () => {
    const r = await get(`/api/v1/${route}`);
    assert.equal(r.status, 200, r.text);
    assert.deepEqual(r.json, { [key]: [], next_cursor: null });
  });

  test(`${route}: 101 rows, 100 then 1, and the cursor is checked`, async () => {
    // Created newest-slug-first and with names that sort the other way.
    for (let i = 100; i >= 0; i--) await post(`/api/v1/${route}`, mk(`p-${String(i).padStart(3, "0")}`, i));
    const want = order(Array.from({ length: 101 }, (_, i) => `p-${String(i).padStart(3, "0")}`));

    const a = await get(`/api/v1/${route}?limit=100`);
    assert.equal(a.status, 200, a.text);
    assert.equal(a.json[key].length, 100);
    assert.deepEqual(a.json[key].map((x) => x.slug), want.slice(0, 100));
    assert.equal(typeof a.json.next_cursor, "string", "101 rows at limit 100 has a next page");

    const b = await get(`/api/v1/${route}?limit=100&cursor=${a.json.next_cursor}`);
    assert.equal(b.status, 200, b.text);
    assert.deepEqual(b.json[key].map((x) => x.slug), [want[100]]);
    assert.equal(b.json.next_cursor, null);

    // Small pages walk the same order; the default page is 20 rows.
    assert.deepEqual((await walk(route, key, 7)).map((x) => x.slug), want);
    assert.equal((await get(`/api/v1/${route}`)).json[key].length, 20, "the default page is 20, as for posts");

    for (const q of ["cursor=!!", "cursor=Qm9n", "cursor=", "limit=0", "limit=101", "limit=x"]) {
      const r = await get(`/api/v1/${route}?${q}`);
      assert.equal(r.status, 400, `${q}: ${r.text}`);
      assert.equal(r.json.error, "input.invalid");
      assert.equal(r.json.field, q.split("=")[0]);
    }
  });
}

test("tags: a cursor from when tags paged by slug, or a made-up one, asks to start over", async () => {
  for (const c of [b64("p-050"), b64("x:abc"), b64("01:A"), b64("5:\u0001"), b64("-1:A")]) {
    const r = await get(`/api/v1/tags?cursor=${c}`);
    assert.equal(r.status, 400, `${c}: ${r.text}`);
    assert.equal(r.json.error, "input.invalid");
    assert.equal(r.json.field, "cursor");
  }
  // A well-formed cursor past every key is an empty last page, not an error.
  const past = await get(`/api/v1/tags?cursor=${b64("9:~")}`);
  assert.equal(past.status, 200, past.text);
  assert.deepEqual(past.json, { tags: [], next_cursor: null });
});

test("tags: Vietnamese names and numbers in name order; a rename moves a tag", async () => {
  const made = {};
  for (const [slug, name] of [
    ["v-zebra", "Zebra"],
    ["v-the-10", "Th\u1ebb 10"],
    ["v-da-lat", "\u0110\u00e0 L\u1ea1t"],
    ["v-the-2", "Th\u1ebb 2"],
    ["v-dua", "D\u1eeba"],
    ["v-am-thuc", "\u1ea8m th\u1ef1c"],
    ["v-du-lich", "Du l\u1ecbch"],
    ["v-o-mai", "\u00d4 mai"],
    ["v-ostrich", "Ostrich"],
  ]) {
    made[slug] = (await post("/api/v1/tags", { slug, name })).id;
  }
  const ours = async () => (await walk("tags", "tags", 3)).map((t) => t.slug).filter((s) => s.startsWith("v-"));
  const want = ["v-am-thuc", "v-du-lich", "v-dua", "v-da-lat", "v-ostrich", "v-o-mai", "v-the-2", "v-the-10", "v-zebra"];
  assert.deepEqual(await ours(), want);
  await send("PATCH", `/api/v1/tags/${made["v-zebra"]}`, { name: "\u0102n chay" }, 200);
  assert.deepEqual(await ours(), ["v-zebra", ...want.slice(0, -1)]);
});
