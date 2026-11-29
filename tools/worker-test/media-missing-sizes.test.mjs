// Images uploaded through the API get no sizes (the Worker never encodes). The API says so:
// `GET /api/v1/media?missing_sizes=true` lists them, a published post that shows one answers with
// a `media.missing_sizes` notice and leaves one system log line, and adding the sizes clears both.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { after, before, describe, test } from "node:test";

import { startWorker } from "./harness.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const owner = randomBytes(32).toString("base64url");
const fixture = (name) => readFileSync(new URL(`./fixtures/${name}`, import.meta.url));
// Real 480x360 encodings: a 480 px wide original needs exactly these two (the rule: widths [480]).
const AVIF480 = fixture("variant-480.avif");
const WEBP480 = fixture("variant-480.webp");
const CODE = "media.missing_sizes";

/** JPEG headers only: the original the sizes are made from. */
function jpeg(w, h) {
  const sof = Buffer.from([0xff, 0xc0, 0, 11, 8, h >> 8, h & 255, w >> 8, w & 255, 1, 1, 0x11, 0]);
  const app0 = Buffer.from([0xff, 0xe0, 0, 16, 0x4a, 0x46, 0x49, 0x46, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0]);
  return Buffer.concat([Buffer.from([0xff, 0xd8]), app0, sof, Buffer.from([0xff, 0xd9])]);
}

let w;
before(async () => {
  const seed = [
    `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at)
       VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
    `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(sha256hex(owner))}, 1, ${T}, ${T + 29 * DAY});`,
  ].join("\n");
  w = await startWorker({ seedSql: seed });
});
after(async () => {
  await w?.stop();
});

async function api(method, path, { body, raw } = {}) {
  const headers = { origin: w.url, cookie: `${COOKIE}=${owner}` };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(w.url + path, { method, headers, body: body === undefined ? raw : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, text, json: text ? JSON.parse(text) : null };
}

let n = 0;
/** A 480x360 JPEG original with no sizes; its id. */
async function upload() {
  const q = new URLSearchParams({ name: `heron-${++n}.jpg`, mime: "image/jpeg", width: 480, height: 360 });
  const r = await api("POST", `/api/v1/media?${q}`, { raw: jpeg(480, 360) });
  assert.equal(r.status, 201, r.text);
  assert.equal(r.json.missing_sizes, true, "a new upload has no sizes");
  return r.json.id;
}
const addSize = (id, bytes, mime) =>
  api("POST", `/api/v1/media/${id}/variants?${new URLSearchParams({ mime, width: 480, height: 360, sha256: sha256hex(bytes) })}`, { raw: bytes });
const addSizes = async (id) => {
  assert.equal((await addSize(id, AVIF480, "image/avif")).status, 201);
  assert.equal((await addSize(id, WEBP480, "image/webp")).status, 201);
};
/** Every id `missing_sizes=true` lists, following the cursor to the end. */
async function listMissing(limit = 100) {
  const ids = [];
  let cursor;
  for (let page = 0; page < 50; page++) {
    const q = new URLSearchParams({ missing_sizes: "true", limit });
    if (cursor) q.set("cursor", cursor);
    const r = await api("GET", `/api/v1/media?${q}`);
    assert.equal(r.status, 200, r.text);
    assert.ok(r.json.media.length <= limit);
    ids.push(...r.json.media.map((m) => m.id));
    if (r.json.next_cursor === null) return ids;
    cursor = r.json.next_cursor;
  }
  throw new Error("the cursor never ended");
}
const logLines = () => w.query(`SELECT kind, detail FROM system_log WHERE kind = ${sq(CODE)} ORDER BY id`);
let slug = 0;
const post = (body) => api("POST", "/api/v1/posts", { body: { lang: "en", slug: `p-${++slug}`, title: "Herons", markdown: "Text", ...body } });

describe("media without sizes", () => {
  test("the filter is in the reference; a new upload lists, then stops listing once it has its sizes", async () => {
    const ref = await api("GET", "/api/v1/reference");
    const route = ref.json.routes.find((r) => r.method === "GET" && r.path === "/api/v1/media");
    const f = route.fields.find((x) => x.name === "missing_sizes");
    assert.equal(f.type, "boolean");
    const a = await upload();
    const b = await upload();
    assert.deepEqual((await listMissing()).filter((id) => [a, b].includes(id)), [b, a], "newest first");
    await addSizes(a);
    assert.deepEqual((await listMissing()).filter((id) => [a, b].includes(id)), [b]);
    const one = await api("GET", `/api/v1/media/${a}`);
    assert.equal(one.json.missing_sizes, false);
    // One size of two is still missing sizes: the set must be whole.
    assert.equal((await addSize(b, AVIF480, "image/avif")).status, 201);
    assert.ok((await listMissing()).includes(b));
  });

  test("paging follows the cursor with short pages and never repeats an item", async () => {
    const made = [await upload(), await upload(), await upload()];
    await addSizes(made[1]);
    const seen = await listMissing(1);
    assert.equal(new Set(seen).size, seen.length, "no item twice");
    assert.deepEqual(seen.filter((id) => made.includes(id)), [made[2], made[0]]);
    const bad = await api("GET", "/api/v1/media?missing_sizes=maybe");
    assert.equal(bad.status, 400);
  });

  test("a published post that shows an unsized image answers with a notice and one log line; a draft does not", async () => {
    const id = await upload();
    const before = logLines().length;
    const draft = await post({ markdown: `![Heron](/media/${id}/heron.jpg)` });
    assert.equal(draft.status, 201, draft.text);
    assert.deepEqual(draft.json.notices, []);
    assert.equal(logLines().length, before, "a draft logs nothing");

    const live = await post({ markdown: `![Heron](/media/${id}/heron.jpg)`, status: "published" });
    assert.equal(live.status, 201, "the save is never refused: " + live.text);
    assert.deepEqual(live.json.notices, [{ code: CODE, ids: [id] }]);
    assert.deepEqual(live.json.warnings, []);
    const lines = logLines();
    assert.equal(lines.length, before + 1);
    assert.match(lines.at(-1).detail, new RegExp(`ids\\t${id}\\b`));

    // An update of the live post: the same notice, one more line; the write is not changed.
    const upd = await api("PATCH", `/api/v1/posts/${live.json.id}`, { body: { expected_version: live.json.version, title: "Herons again" } });
    assert.equal(upd.status, 200, upd.text);
    assert.equal(upd.json.title, "Herons again");
    assert.deepEqual(upd.json.notices, [{ code: CODE, ids: [id] }]);
    assert.equal(logLines().length, before + 2);

    // The sizes arrive: the next save is quiet.
    await addSizes(id);
    const again = await api("PATCH", `/api/v1/posts/${live.json.id}`, { body: { expected_version: upd.json.version, title: "Herons, sized" } });
    assert.deepEqual(again.json.notices, []);
    assert.equal(logLines().length, before + 2, "no new line once the sizes exist");
    assert.ok(!(await listMissing()).includes(id));
  });

  test("a cover counts, a scheduled post counts, a post with no media costs nothing", async () => {
    const cover = await upload();
    const r = await post({ status: "scheduled", published_at: Date.now() + DAY, cover_media_id: cover });
    assert.equal(r.status, 201, r.text);
    assert.deepEqual(r.json.notices, [{ code: CODE, ids: [cover] }]);
    const plain = await post({ status: "published" });
    assert.deepEqual(plain.json.notices, []);
    // The same two images, one sized: only the other is named, ids ascending.
    const [x, y] = [await upload(), await upload()];
    await addSizes(x);
    const mixed = await post({ status: "published", markdown: `![a](/media/${y}/a.jpg) ![b](/media/${x}/b.jpg)`, cover_media_id: y });
    assert.deepEqual(mixed.json.notices, [{ code: CODE, ids: [y] }]);
  });

  test("a create replayed with the same client_id answers the notice again and logs nothing more", async () => {
    const id = await upload();
    const body = { client_id: "retry-1", markdown: `![Heron](/media/${id}/heron.jpg)`, status: "published" };
    const before = logLines().length;
    const first = await post(body);
    assert.equal(first.status, 201, first.text);
    assert.deepEqual(first.json.notices, [{ code: CODE, ids: [id] }]);
    assert.equal(logLines().length, before + 1);
    const again = await post(body);
    assert.equal(again.status, 201, again.text);
    assert.equal(again.json.id, first.json.id, "the same post");
    assert.deepEqual(again.json.notices, [{ code: CODE, ids: [id] }], "the lost answer is not told sizes are fine");
    assert.equal(logLines().length, before + 1, "a replay writes no log line");
  });

  test("an update resent with the same version and body answers the notice again and logs nothing more", async () => {
    const id = await upload();
    const live = await post({ markdown: `![Heron](/media/${id}/heron.jpg)`, status: "published" });
    const before = logLines().length;
    const patch = { expected_version: live.json.version, title: "Herons resent" };
    const first = await api("PATCH", `/api/v1/posts/${live.json.id}`, { body: patch });
    assert.equal(first.status, 200, first.text);
    assert.deepEqual(first.json.notices, [{ code: CODE, ids: [id] }]);
    assert.equal(logLines().length, before + 1);
    const again = await api("PATCH", `/api/v1/posts/${live.json.id}`, { body: patch });
    assert.equal(again.status, 200, again.text);
    assert.equal(again.json.version, first.json.version, "nothing was written");
    assert.deepEqual(again.json.notices, [{ code: CODE, ids: [id] }]);
    assert.equal(logLines().length, before + 1, "the stale-but-equal answer writes no log line");
  });

  test("GET of a post shows the notice, logs nothing, and is empty once the sizes exist; lists carry no notices", async () => {
    const id = await upload();
    const live = await post({ markdown: `![Heron](/media/${id}/heron.jpg)`, status: "published" });
    const before = logLines().length;
    const got = await api("GET", `/api/v1/posts/${live.json.id}`);
    assert.equal(got.status, 200, got.text);
    assert.deepEqual(got.json.notices, [{ code: CODE, ids: [id] }]);
    const draft = await post({ markdown: `![Heron](/media/${id}/heron.jpg)` });
    assert.deepEqual((await api("GET", `/api/v1/posts/${draft.json.id}`)).json.notices, [], "a draft has none");
    const list = await api("GET", "/api/v1/posts?limit=100");
    assert.ok(list.json.posts.length > 0);
    assert.ok(list.json.posts.every((p) => !("notices" in p)), "lists do no per-row reads");
    assert.equal(logLines().length, before, "GET logs nothing");
    await addSizes(id);
    assert.deepEqual((await api("GET", `/api/v1/posts/${live.json.id}`)).json.notices, []);
  });
});
