// What one editor autosave costs D1 (issue #251): `meta.rows_written` per statement, which the test
// build logs as `d1.rows <name> written=<n>`. A draft save that changes only the text must not
// write a system log row, must not rewrite the post's unchanged media links, and every table it
// leaves alone (search, media links, listings, tags) must still be right afterwards.
import assert from "node:assert/strict";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { after, before, describe, test } from "node:test";

import { seedSample, startWorker } from "./harness.mjs";

const DAY = 86_400_000;
const T = Date.now();
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const SESSION = randomBytes(32).toString("base64url");
const WRITER_SESSION = randomBytes(32).toString("base64url");
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
let w;

before(async () => {
  w = await startWorker();
  await seedSample(w);
  w.exec(`INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
      (101, 'as-olga', 'as-olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
    INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
      (102, 'as-will', 'as-will', 'Will', 'writer', NULL, NULL, ${T}, ${T});
    INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(sha256hex(SESSION))}, 101, ${T}, ${T + DAY}),
      (${sq(sha256hex(WRITER_SESSION))}, 102, ${T}, ${T + DAY});
    INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
      (31, 101, 'as-bot', ${sq(sha256hex(TOKEN))}, 'owner', ${T}, NULL, NULL);
    INSERT INTO media (id, r2_key, mime, bytes, width, height, created_at, uploaded_by) VALUES
      (901, 'o/901.jpg', 'image/jpeg', 10, 4, 3, ${T}, 101),
      (902, 'o/902.jpg', 'image/jpeg', 10, 4, 3, ${T}, 101),
      (903, 'o/903.jpg', 'image/jpeg', 10, 4, 3, ${T}, 101);`);
});
after(async () => {
  await w?.stop();
});

const origin = () => {
  const r = w.query("SELECT value_json FROM settings WHERE key = 'origin'")[0];
  return r ? JSON.parse(r.value_json) : w.url;
};

/** One request as the owner's session; D1's rows per statement in it, once the request's log is in. */
async function measure(method, path, body, as = "owner") {
  const lines = () => (w.log().match(/\[wrangler:info\] [A-Z]+ \/api\//g) ?? []).length;
  const seen = lines();
  const mark = w.log().length;
  const res = await fetch(w.url + path, {
    method,
    headers: {
      origin: origin(),
      "content-type": "application/json",
      ...(as === "token" ? { authorization: `Bearer ${TOKEN}` } : { cookie: `__Host-plumblog_session=${as === "writer" ? WRITER_SESSION : SESSION}` }),
    },
    body: JSON.stringify(body),
  });
  const text = await res.text();
  for (let i = 0; i < 200 && lines() <= seen; i++) await sleep(50);
  const log = w.log().slice(mark);
  const stmts = [...log.matchAll(/d1\.rows (\S+) written=(\d+)/g)].map((m) => [m[1], Number(m[2])]);
  const count = (name) => stmts.filter(([n]) => n === name).length;
  return { status: res.status, json: text.startsWith("{") ? JSON.parse(text) : null, text, stmts, count, total: stmts.reduce((t, [, n]) => t + n, 0) };
}

const img = (n) => `![i${n}](/media/90${n}.avif)`;
const md = (extra, imgs = [1, 2, 3]) => `# Draft\n\nSome text ${extra}.\n\n${imgs.map(img).join("\n\n")}\n`;
const logRows = (action) => w.query(`SELECT COUNT(*) AS n FROM system_log WHERE kind = 'content.changed' AND detail LIKE '%${action}%'`)[0].n;
const links = (id) => w.query(`SELECT media_id FROM post_media WHERE post_id = ${id} ORDER BY media_id`).map((r) => r.media_id);
const hits = (term) => w.query(`SELECT rowid FROM posts_fts WHERE posts_fts MATCH ${sq(term)}`).map((r) => r.rowid);

describe("one editor autosave, rows written to D1", () => {
  test("a draft save of changed text: no log row, no media rewrite; search, links and tags stay right", async () => {
    const tags = [];
    for (const slug of ["as-a", "as-b", "as-c"]) {
      const t = await measure("POST", "/api/v1/tags", { slug, name: slug });
      assert.equal(t.status, 201, t.text);
      tags.push(t.json.id);
    }
    const create = await measure("POST", "/api/v1/posts", { lang: "en", slug: "as-draft", title: "As draft", markdown: md("alpha"), tags, client_id: randomUUID() });
    assert.equal(create.status, 201, create.text);
    const id = create.json.id;
    assert.deepEqual(links(id), [901, 902, 903]);
    assert.equal(logRows("post.create"), 1, "creating a post is logged");

    const save1 = await measure("PATCH", `/api/v1/posts/${id}`, { expected_version: create.json.version, title: "As draft", markdown: md("bravo") });
    assert.equal(save1.status, 200, save1.text);
    const save2 = await measure("PATCH", `/api/v1/posts/${id}`, { expected_version: save1.json.version, title: "As draft", markdown: md("charlie") });
    assert.equal(save2.status, 200, save2.text);
    console.log(`autosave rows_written: first save (3 tags, 3 images) ${create.total}; draft save of changed text ${save2.total} = ${JSON.stringify(save2.stmts)}`);

    assert.equal(logRows("post.update"), 0, "a draft that stays a draft writes no system log row");
    assert.equal(save2.count("log_append"), 0);
    assert.deepEqual(links(id), [901, 902, 903], "the unchanged media links are still there");
    assert.deepEqual(w.query(`SELECT tag_id FROM post_tags WHERE post_id = ${id} ORDER BY tag_id`).map((r) => r.tag_id), [...tags].sort((a, b) => a - b), "tags untouched");
    assert.deepEqual(hits("charlie"), [id], "the new text is searchable");
    assert.deepEqual(hits("bravo"), [], "the old text is not");
    assert.equal(w.query(`SELECT COUNT(*) AS n FROM revisions WHERE post_id = ${id}`)[0].n, 3, "each text change keeps its revision");
    // The counter (1) plus the save's batch (18): the post row and its index entries, the search row
    // rewritten, the revision and its index entries. Nothing varies with the text, so exact: a
    // new index or trigger that adds a row per save must change this number on purpose.
    assert.equal(save2.total, 19, `draft autosave wrote ${save2.total} rows: ${JSON.stringify(save2.stmts)}`);
    assert.equal(save1.total, save2.total, "a save costs the same each time");

    // Media: drop one image and add none; then bring it back. Links follow the body.
    const drop = await measure("PATCH", `/api/v1/posts/${id}`, { expected_version: save2.json.version, title: "As draft", markdown: md("delta", [1, 3]) });
    assert.equal(drop.status, 200, drop.text);
    assert.deepEqual(links(id), [901, 903], "a dropped image loses its link");
    const back = await measure("PATCH", `/api/v1/posts/${id}`, { expected_version: drop.json.version, title: "As draft", markdown: md("echo", [1, 2, 3]) });
    assert.equal(back.status, 200, back.text);
    assert.deepEqual(links(id), [901, 902, 903], "an added image gets its link");
    const none = await measure("PATCH", `/api/v1/posts/${id}`, { expected_version: back.json.version, title: "As draft", markdown: md("foxtrot", []) });
    assert.equal(none.status, 200, none.text);
    assert.deepEqual(links(id), [], "a body with no image holds no link");

    // A draft that goes live, a live post edited and a live post going back to draft are logged.
    const live = await measure("PATCH", `/api/v1/posts/${id}`, { expected_version: none.json.version, status: "published" });
    assert.equal(live.status, 200, live.text);
    assert.equal(live.count("log_append"), 1, "publishing is logged");
    const edit = await measure("PATCH", `/api/v1/posts/${id}`, { expected_version: live.json.version, title: "As draft", markdown: md("golf") });
    assert.equal(edit.status, 200, edit.text);
    assert.ok(edit.count("log_append") >= 1, "editing a live post is logged (plus the missing-sizes notice for the sample images)");
    const down = await measure("PATCH", `/api/v1/posts/${id}`, { expected_version: edit.json.version, status: "draft", published_at: null });
    assert.equal(down.status, 200, down.text);
    assert.equal(down.count("log_append"), 1, "unpublishing is logged");
    assert.equal(logRows("post.update"), 3);
  });

  test("who is logged: only a session saving its own draft, draft to draft, is skipped", async () => {
    const mine = await measure("POST", "/api/v1/posts", { lang: "en", slug: "as-audit-own", title: "Own", markdown: "x", client_id: randomUUID() });
    assert.equal(mine.status, 201, mine.text);
    const theirs = await measure("POST", "/api/v1/posts", { lang: "en", slug: "as-audit-will", title: "Will's", markdown: "x", client_id: randomUUID() }, "writer");
    assert.equal(theirs.status, 201, theirs.text);
    const updates = (id) => w.query(`SELECT detail FROM system_log WHERE kind = 'content.changed' AND detail LIKE '%post.update%' AND detail LIKE '%post\t${id}%'`);
    const patch = (post, body, as) => measure("PATCH", `/api/v1/posts/${post.json.id}`, { expected_version: post.json.version, ...body }, as);

    // Skipped: the author's own session.
    const own = await patch(mine, { markdown: "y" });
    assert.equal(own.status, 200, own.text);
    assert.equal(own.count("log_append"), 0);
    const ownSlug = await patch(own, { slug: "as-audit-own-2" });
    assert.equal(ownSlug.count("log_append"), 0, "a slug change by the author's session is still an editor save");
    assert.equal(updates(mine.json.id).length, 0);

    // Logged: a token on the author's own draft, via token with its client.
    const viaToken = await patch(ownSlug, { markdown: "z" }, "token");
    assert.equal(viaToken.status, 200, viaToken.text);
    assert.equal(viaToken.count("log_append"), 1, "an API token or MCP save leaves a trace");
    assert.match(updates(mine.json.id)[0].detail, /via\ttoken/);

    // Logged: another user (the owner, edit_any) changing a writer's draft.
    const other = await patch(theirs, { slug: "as-audit-will-2", tags: [] }, "owner");
    assert.equal(other.status, 200, other.text);
    assert.equal(other.count("log_append"), 1, "another user's session save is logged");
    assert.equal(w.query(`SELECT actor_id FROM system_log WHERE detail LIKE '%post.update%' AND detail LIKE '%post\t${theirs.json.id}%'`)[0].actor_id, 101, "as the user who did it");

    // The word goal only: the same rule.
    const goalOwn = await patch(other, { word_goal: 500 }, "writer");
    assert.equal(goalOwn.status, 200, goalOwn.text);
    assert.equal(goalOwn.count("log_append"), 0, "a goal change by the author's session is skipped");
    const goalToken = await patch(goalOwn, { word_goal: 600 }, "token");
    assert.equal(goalToken.status, 200, goalToken.text);
    assert.equal(goalToken.count("log_append"), 1, "a goal change through a token is logged");
  });
});
