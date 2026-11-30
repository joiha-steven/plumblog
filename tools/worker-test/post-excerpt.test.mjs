// A written excerpt survives an update that sends only the Markdown (the admin's autosave),
// `excerpt: ""` returns it to automatic, and `excerpt_auto` says which one the post has
// (migration 0017). A row from before the migration (NULL) is decided on its next update, or
// on the single-post read the editor opens it with (written back), so that read never says unknown.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";

const T = Date.now();
const session = randomBytes(32).toString("base64url");
let w;

before(async () => {
  const hash = createHash("sha256").update(session).digest("hex");
  w = await startWorker({
    seedSql: [
      `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
      `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${hash}', 1, ${T}, ${T + 86_400_000});`,
    ].join("\n"),
  });
});
after(async () => {
  await w?.stop();
});

async function api(method, path, body) {
  const headers = { origin: w.url, cookie: `__Host-plumblog_session=${session}` };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(w.url + path, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}
async function ok(method, path, body, status = 200) {
  const r = await api(method, path, body);
  assert.equal(r.status, status, r.text);
  return r.json;
}
const stored = (id) => w.query(`SELECT excerpt, excerpt_auto FROM posts WHERE id = ${id}`)[0];

test("autosave (markdown only) keeps a written excerpt; \"\" returns to automatic", async () => {
  const made = await ok("POST", "/api/v1/posts", { lang: "en", slug: "ex-a", title: "A", markdown: "First body." }, 201);
  assert.equal(made.excerpt, "First body.");
  let p = await ok("PATCH", `/api/v1/posts/${made.id}`, { expected_version: made.version, excerpt: "Written by hand." });
  assert.equal(p.excerpt, "Written by hand.");

  // What the admin's autosave sends: the body, never the excerpt.
  p = await ok("PATCH", `/api/v1/posts/${made.id}`, { expected_version: p.version, markdown: "Second body." });
  assert.equal(p.excerpt, "Written by hand.", "a written excerpt survives a markdown-only update");
  assert.equal(made.excerpt_auto, true, "no excerpt given: automatic");
  assert.equal(p.excerpt_auto, false);
  assert.equal((await ok("GET", `/api/v1/posts/${made.id}`)).excerpt, "Written by hand.");

  p = await ok("PATCH", `/api/v1/posts/${made.id}`, { expected_version: p.version, excerpt: "" });
  assert.equal(p.excerpt, "Second body.", "\"\" is the automatic excerpt of the stored body");
  assert.equal(p.excerpt_auto, true);

  p = await ok("PATCH", `/api/v1/posts/${made.id}`, { expected_version: p.version, markdown: "Third body." });
  assert.equal(p.excerpt, "Third body.", "an automatic excerpt follows the body");
  assert.equal(p.excerpt_auto, true);
  assert.deepEqual(stored(made.id), { excerpt: "Third body.", excerpt_auto: 1 });
});

test("create with an excerpt is written; the list says so too", async () => {
  const made = await ok("POST", "/api/v1/posts", { lang: "en", slug: "ex-b", title: "B", markdown: "Body.", excerpt: "Mine." }, 201);
  assert.equal(made.excerpt_auto, false);
  const p = await ok("PATCH", `/api/v1/posts/${made.id}`, { expected_version: made.version, markdown: "Other body." });
  assert.equal(p.excerpt, "Mine.");
  const list = await ok("GET", "/api/v1/posts?limit=100");
  assert.equal(list.posts.find((x) => x.id === made.id).excerpt_auto, false);
  assert.deepEqual(stored(made.id), { excerpt: "Mine.", excerpt_auto: 0 });
});

test("a row from before the migration (NULL) is decided and written on its next update", async () => {
  const a = await ok("POST", "/api/v1/posts", { lang: "en", slug: "ex-c", title: "C", markdown: "Old auto body." }, 201);
  const b = await ok("POST", "/api/v1/posts", { lang: "en", slug: "ex-d", title: "D", markdown: "Old body.", excerpt: "Old written." }, 201);
  w.exec(`UPDATE posts SET excerpt_auto = NULL WHERE id IN (${a.id}, ${b.id})`);

  // Another field only: nothing about the excerpt matters, so the row stays unknown (no render).
  const t = await ok("PATCH", `/api/v1/posts/${a.id}`, { expected_version: a.version, title: "C2" });
  assert.equal(stored(a.id).excerpt_auto, null);

  const pa = await ok("PATCH", `/api/v1/posts/${a.id}`, { expected_version: t.version, markdown: "New auto body." });
  assert.equal(pa.excerpt, "New auto body.", "equal to the old body's automatic excerpt: it was automatic");
  assert.equal(pa.excerpt_auto, true);
  assert.equal(stored(a.id).excerpt_auto, 1, "self-healed");

  const pb = await ok("PATCH", `/api/v1/posts/${b.id}`, { expected_version: b.version, markdown: "New body." });
  assert.equal(pb.excerpt, "Old written.", "different from the old body's automatic excerpt: it was written");
  assert.equal(pb.excerpt_auto, false);
  assert.equal(stored(b.id).excerpt_auto, 0, "self-healed");
});

test("the single-post read decides a NULL row by the update's rule and writes it back; lists do not render", async () => {
  const a = await ok("POST", "/api/v1/posts", { lang: "en", slug: "ex-e", title: "E", markdown: "Auto from the body." }, 201);
  const b = await ok("POST", "/api/v1/posts", { lang: "en", slug: "ex-f", title: "F", markdown: "Body F.", excerpt: "Written F." }, 201);
  w.exec(`UPDATE posts SET excerpt_auto = NULL WHERE id IN (${a.id}, ${b.id})`);
  // A list never renders per row (CPU budget): an undecided row reads as written there.
  const list = await ok("GET", "/api/v1/posts?limit=100");
  assert.equal(list.posts.find((x) => x.id === a.id).excerpt_auto, false);
  assert.equal(stored(a.id).excerpt_auto, null, "a list writes nothing");

  const ga = await ok("GET", `/api/v1/posts/${a.id}`);
  assert.equal(ga.excerpt_auto, true, "equal to its body's automatic excerpt: automatic");
  assert.equal(ga.version, a.version, "no version bump: an open editor sees no conflict");
  assert.equal(stored(a.id).excerpt_auto, 1, "written back");
  const gb = await ok("GET", `/api/v1/posts/${b.id}`);
  assert.equal(gb.excerpt_auto, false, "differs: written, the safe side");
  assert.equal(stored(b.id).excerpt_auto, 0, "written back");

  // What the editor then sends on autosave: the body only. The automatic excerpt follows it.
  const pa = await ok("PATCH", `/api/v1/posts/${a.id}`, { expected_version: ga.version, markdown: "A new start." });
  assert.equal(pa.excerpt, "A new start.");
  assert.equal(pa.excerpt_auto, true);
});

test("a save naming a series, cover or tag deleted elsewhere is refused with that field", async () => {
  const series = await ok("POST", "/api/v1/series", { slug: "gone-series", title: "Gone series" }, 201);
  const tag = await ok("POST", "/api/v1/tags", { slug: "gone-tag", name: "Gone tag" }, 201);
  const made = await ok("POST", "/api/v1/posts", { lang: "en", slug: "ex-g", title: "G", markdown: "Body G." }, 201);
  w.exec(`DELETE FROM series WHERE id = ${series.id}`);
  w.exec(`DELETE FROM tags WHERE id = ${tag.id}`);
  for (const [body, field] of [
    [{ series_id: series.id }, "series_id"],
    [{ cover_media_id: 999999 }, "cover_media_id"],
    [{ tags: [tag.id] }, "tags"],
  ]) {
    const r = await api("PATCH", `/api/v1/posts/${made.id}`, { expected_version: made.version, markdown: "Edited.", ...body });
    assert.equal(r.status, 400, r.text);
    assert.equal(r.json.error, "input.invalid", r.text);
    assert.equal(r.json.field, field, r.text);
  }
  const created = await api("POST", "/api/v1/posts", { lang: "en", slug: "ex-h", title: "H", markdown: "x", series_id: series.id });
  assert.equal(created.json.field, "series_id", created.text);
  assert.equal(stored(made.id).excerpt_auto, 1, "nothing was written");
});
