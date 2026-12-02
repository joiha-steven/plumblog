// Tag and series counters (migration 0016, issue #207) through the real Worker and local D1:
// after every API write path and the cron's publishing run, `/tag` and `/series` (and the
// `/vi/` forms) show the counts of a recount, the footer links follow, and the counter tables
// equal a recount read straight from D1. The store contract (crates/store/src/contract/
// counts.rs) runs the same paths on the store alone.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { startWorker } from "./harness.mjs";
import { cron } from "./subreq.mjs";

const T = Date.now();
const DAY = 86_400_000;
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const hash = createHash("sha256").update(TOKEN).digest("hex");

let worker;
before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T}), ('site_languages', '["en","vi"]', ${T});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '"by_lang"', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`,
  });
});
after(async () => {
  await worker?.stop();
});

async function api(method, path, body) {
  const res = await fetch(`${worker.url}/api/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${TOKEN}`, origin: worker.url, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const raw = await res.text();
  return { status: res.status, raw, json: raw ? JSON.parse(raw) : null };
}
async function ok(method, path, body, status = 200) {
  const r = await api(method, path, body);
  assert.equal(r.status, status, `${method} ${path}: ${r.raw}`);
  return r.json;
}
const page = async (path) => {
  const res = await fetch(`${worker.url}${path}`, { redirect: "manual" });
  return { status: res.status, body: await res.text() };
};
/** `name count` of each row of an index page (the number only: the label is localized), sorted; [] for a 404. */
async function shown(path) {
  const r = await page(path);
  if (r.status === 404) return [];
  assert.equal(r.status, 200, path);
  return [...r.body.matchAll(/<li><a href="[^"]+"[^>]*>([^<]*)<\/a><span class="count">([^<]*)<\/span>/g)].map((m) => `${m[1]} ${m[2].match(/\d+/)[0]}`).sort();
}
/** The footer's tag and series links of a page. */
async function footer(path) {
  const html = (await page(path)).body;
  const nav = html.split('<nav class="foot-links"')[1]?.split("</nav>")[0] ?? "";
  return [...nav.matchAll(/<a href="([^"]+)">/g)].map((m) => m[1]).filter((h) => /\/(tag|series)$/.test(h));
}

const LISTED = "p.status = 'published' AND p.kind = 'post'";
const STORED = `SELECT 't' AS k, tag_id AS id, lang, posts AS n FROM tag_counts WHERE posts <> 0
  UNION ALL SELECT 's', series_id, lang, posts FROM series_counts WHERE posts <> 0`;
const RECOUNT = `SELECT 't' AS k, pt.tag_id AS id, p.lang, COUNT(*) AS n FROM post_tags pt JOIN posts p ON p.id = pt.post_id
    WHERE ${LISTED} GROUP BY pt.tag_id, p.lang
  UNION ALL SELECT 's', p.series_id, p.lang, COUNT(*) FROM posts p WHERE p.series_id IS NOT NULL AND ${LISTED}
    GROUP BY p.series_id, p.lang`;
const rowsOf = (sql) => worker.query(`SELECT k || ' ' || id || ' ' || lang || ' ' || n AS r FROM (${sql}) ORDER BY 1`).map((r) => r.r);

/** After `step`: D1's counters equal a recount, and the pages show `want` (by language). */
async function agree(step, want) {
  assert.deepEqual(rowsOf(STORED), rowsOf(RECOUNT), `${step}: counter tables equal a recount`);
  for (const [lang, prefix] of [["en", ""], ["vi", "/vi"]]) {
    const w = want[lang] ?? { tags: [], series: [] };
    assert.deepEqual(await shown(`${prefix}/tag`), [...w.tags].sort(), `${step}: ${prefix}/tag`);
    assert.deepEqual(await shown(`${prefix}/series`), [...w.series].sort(), `${step}: ${prefix}/series`);
    const links = [];
    if (w.tags.length) links.push(`${prefix}/tag`);
    if (w.series.length) links.push(`${prefix}/series`);
    assert.deepEqual((await footer(`${prefix}/`)).sort(), links.sort(), `${step}: footer of ${prefix}/`);
  }
}

test("every write path keeps /tag, /series and the footer equal to a recount", async () => {
  const tag = async (slug, name) => (await ok("POST", "/tags", { slug, name }, 201)).id;
  const [a, b, c] = [await tag("a", "Alpha"), await tag("b", "Beta"), await tag("c", "Gamma")];
  const series = async (slug, title) => (await ok("POST", "/series", { slug, title, description: "" }, 201)).id;
  const [s, r] = [await series("s", "Sigma"), await series("r", "Rho")];
  await agree("empty", {});

  // Create published, and a draft that counts nothing.
  let one = await ok("POST", "/posts", { lang: "vi", slug: "one", title: "One", markdown: "Words.", status: "published", published_at: T - DAY, tags: [a, b], series_id: s }, 201);
  let two = await ok("POST", "/posts", { lang: "vi", slug: "two", title: "Two", markdown: "Words.", status: "draft", tags: [a], series_id: s }, 201);
  const vi1 = { tags: ["Alpha 1", "Beta 1"], series: ["Sigma 1"] };
  await agree("create", { vi: vi1 });
  const patch = async (p, body) => ok("PATCH", `/posts/${p.id}`, { expected_version: p.version, ...body });

  // Publish the draft.
  two = await patch(two, { status: "published", published_at: T - DAY });
  const vi2 = { tags: ["Alpha 2", "Beta 1"], series: ["Sigma 2"] };
  await agree("publish draft", { vi: vi2 });

  // Scheduled, then live through the cron.
  let three = await ok("POST", "/posts", { lang: "en", slug: "three", title: "Three", markdown: "Words.", status: "scheduled", published_at: T + DAY, tags: [c], series_id: r }, 201);
  await agree("scheduled", { vi: vi2 });
  // Due now: only the date moves (no counted column), the cron does the publishing.
  worker.exec(`UPDATE posts SET published_at = ${Date.now() - 1000} WHERE id = ${three.id}`);
  await cron(worker);
  assert.equal(worker.query(`SELECT status FROM posts WHERE id = ${three.id}`)[0].status, "published");
  three = await ok("GET", `/posts/${three.id}`);
  const en1 = { tags: ["Gamma 1"], series: ["Rho 1"] };
  await agree("cron publish", { vi: vi2, en: en1 });

  // Unpublish to draft, publish again, back to scheduled, publish again.
  three = await patch(three, { status: "draft", published_at: null });
  await agree("unpublish", { vi: vi2 });
  three = await patch(three, { status: "published", published_at: T - DAY });
  await agree("republish", { vi: vi2, en: en1 });
  three = await patch(three, { status: "scheduled", published_at: T + DAY });
  await agree("published to scheduled", { vi: vi2 });
  three = await patch(three, { status: "published", published_at: T - DAY });
  await agree("published again", { vi: vi2, en: en1 });

  // Trash, restore, trash and delete.
  await ok("POST", `/posts/${three.id}/trash`);
  await agree("trash", { vi: vi2 });
  await ok("POST", `/posts/${three.id}/restore`);
  await agree("restore", { vi: vi2, en: en1 });
  await ok("POST", `/posts/${three.id}/trash`);
  await ok("DELETE", `/posts/${three.id}`, undefined, 204);
  await agree("delete", { vi: vi2 });

  // Retag: add, remove, replace.
  one = await patch(one, { tags: [a, b, c] });
  await agree("add a tag", { vi: { tags: ["Alpha 2", "Beta 1", "Gamma 1"], series: ["Sigma 2"] } });
  one = await patch(one, { tags: [a] });
  await agree("remove tags", { vi: { tags: ["Alpha 2"], series: ["Sigma 2"] } });
  one = await patch(one, { tags: [b, c] });
  const replaced = { tags: ["Alpha 1", "Beta 1", "Gamma 1"], series: ["Sigma 2"] };
  await agree("replace tags", { vi: replaced });

  // Language, series and kind.
  one = await patch(one, { lang: "en" });
  // A count is the page's own total: Sigma lists one and two in both languages (each the
  // other's fallback); Alpha in en and Beta, Gamma in vi have only fallbacks, so no page.
  await agree("change language", { vi: { tags: ["Alpha 1"], series: ["Sigma 2"] }, en: { tags: ["Beta 1", "Gamma 1"], series: ["Sigma 2"] } });
  one = await patch(one, { series_id: r });
  await agree("change series", { vi: { tags: ["Alpha 1"], series: ["Sigma 1"] }, en: { tags: ["Beta 1", "Gamma 1"], series: ["Rho 1"] } });
  one = await patch(one, { kind: "page" });
  await agree("post becomes a page", { vi: { tags: ["Alpha 1"], series: ["Sigma 1"] } });
  one = await patch(one, { kind: "post" });
  const back = { vi: { tags: ["Alpha 1"], series: ["Sigma 1"] }, en: { tags: ["Beta 1", "Gamma 1"], series: ["Rho 1"] } };
  await agree("page becomes a post", back);

  // Renames change the names shown, not the counts.
  await ok("PATCH", `/tags/${b}`, { name: "Bravo" });
  await ok("PATCH", `/series/${r}`, { title: "Rome" });
  await agree("rename", { vi: back.vi, en: { tags: ["Bravo 1", "Gamma 1"], series: ["Rome 1"] } });

  // Deletes take the tag or series out of every count.
  await ok("DELETE", `/tags/${c}`, undefined, 204);
  await agree("delete tag", { vi: back.vi, en: { tags: ["Bravo 1"], series: ["Rome 1"] } });
  await ok("DELETE", `/series/${r}`, undefined, 204);
  await agree("delete series", { vi: back.vi, en: { tags: ["Bravo 1"], series: [] } });
  await ok("DELETE", `/series/${s}`, undefined, 204);
  await agree("delete the last series", { vi: { tags: ["Alpha 1"], series: [] }, en: { tags: ["Bravo 1"], series: [] } });
  assert.ok(two.id > 0);
});

test("a published post deleted by hand is counted down once (the FK cascade is not counted twice)", () => {
  const before = rowsOf(STORED);
  const id = worker.query("SELECT p.id FROM posts p WHERE p.status = 'published' AND EXISTS (SELECT 1 FROM post_tags WHERE post_id = p.id) LIMIT 1")[0].id;
  worker.exec(`DELETE FROM posts WHERE id = ${id}`);
  assert.deepEqual(rowsOf(STORED), rowsOf(RECOUNT));
  assert.notDeepEqual(rowsOf(STORED), before);
});

test("a tag link moved by hand (UPDATE post_tags) moves its count", () => {
  const link = worker.query(`SELECT pt.post_id, pt.tag_id FROM post_tags pt JOIN posts p ON p.id = pt.post_id WHERE ${LISTED} LIMIT 1`)[0];
  const other = worker.query(`SELECT id FROM tags WHERE id <> ${link.tag_id} AND id NOT IN (SELECT tag_id FROM post_tags WHERE post_id = ${link.post_id}) LIMIT 1`)[0];
  assert.ok(link && other, "a listed link and a free tag to move it to");
  const before = rowsOf(STORED);
  worker.exec(`UPDATE post_tags SET tag_id = ${other.id} WHERE post_id = ${link.post_id} AND tag_id = ${link.tag_id}`);
  assert.deepEqual(rowsOf(STORED), rowsOf(RECOUNT));
  assert.notDeepEqual(rowsOf(STORED), before);
});
