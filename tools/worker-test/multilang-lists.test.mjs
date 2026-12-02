// Reader lists by translation group, through the real Worker and local D1: in each language a
// home, tag, series, author or search page lists every group once, by its post in that
// language, else by its original at the original's own URL. Feeds stay one language, and a tag
// page with no post in the page's language is still a 404. Two site languages, 2 per page.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { startWorker } from "./harness.mjs";

const T = Date.now();
const DAY = 86_400_000;
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const hash = createHash("sha256").update(TOKEN).digest("hex");

let worker;
before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T}), ('site_languages', '["en","vi"]', ${T}), ('site_per_page', '2', ${T});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '"by_lang"', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`,
  });
  await seed();
});
after(async () => {
  await worker?.stop();
});

const get = async (path) => {
  const res = await fetch(`${worker.url}${path}`, { redirect: "manual" });
  return { status: res.status, body: await res.text() };
};
async function api(method, path, body) {
  const res = await fetch(`${worker.url}/api/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${TOKEN}`, origin: worker.url, "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  const raw = await res.text();
  assert.ok(res.status === 200 || res.status === 201, `${method} ${path}: ${res.status} ${raw}`);
  return JSON.parse(raw);
}
/** Post links of a listing or of search results, in order. */
const links = (html) => {
  const list = html.split('<ol class="posts">')[1]?.split("</ol>")[0] ?? "";
  return [...list.matchAll(/<a class="entry[^"]*" href="([^"]+)"/g)].map((m) => m[1]);
};

// G1 vi only, G2 en only, G3 en first and its vi translation; every post tagged `t`, in series
// `s` (positions 1, 2, 3) and found by `kiwi`; `v` tags the vi-only post alone, `e` the
// en-only post alone.
async function seed() {
  const t = await api("POST", "/tags", { slug: "t", name: "T" });
  const v = await api("POST", "/tags", { slug: "v", name: "V" });
  const e = await api("POST", "/tags", { slug: "e", name: "E" });
  const s = await api("POST", "/series", { slug: "s", title: "S", description: "" });
  const post = (p) =>
    api("POST", "/posts", { markdown: "Kiwi words here.", status: "published", tags: [t.id], series_id: s.id, ...p });
  await post({ lang: "vi", slug: "chi-viet", title: "Chi viet", tags: [t.id, v.id], series_position: 1, published_at: T - 5 * DAY });
  await post({ lang: "en", slug: "only-en", title: "Only en", tags: [t.id, e.id], series_position: 2, published_at: T - 4 * DAY });
  const both = await post({ lang: "en", slug: "both-en", title: "Both en", series_position: 3, published_at: T - 3 * DAY });
  await post({ lang: "vi", slug: "ca-hai", title: "Ca hai", series_position: 3, published_at: T - 2 * DAY, translation_of: both.id });
}

/** Every page of a listing from `first` (`/page/N` appended), until a 404. */
async function pages(first) {
  const out = [];
  for (let n = 1; ; n++) {
    const path = n === 1 ? first : `${first.replace(/\/$/, "")}/page/${n}`;
    const r = await get(path);
    if (n > 1 && r.status === 404) return out;
    assert.equal(r.status, 200, `${path}: ${r.body.slice(0, 300)}`);
    out.push(links(r.body));
    assert.ok(n < 10, "paging ends");
  }
}

const EN_DATE = [["/both-en", "/only-en"], ["/vi/chi-viet"]];
const VI_DATE = [["/vi/ca-hai", "/only-en"], ["/vi/chi-viet"]];

test("home pages list each group once, the fallback at its own URL", async () => {
  assert.deepEqual(await pages("/"), EN_DATE);
  assert.deepEqual(await pages("/vi/"), VI_DATE);
  assert.equal((await get("/page/2")).status, 200);
  assert.equal((await get("/page/3")).status, 404, "3 groups, 2 per page");
  // Each page's links are themselves: the fallback rows link to their own language's URL.
  for (const path of ["/vi/chi-viet", "/only-en"]) assert.equal((await get(path)).status, 200, path);
});

test("tag, series and author pages list each group once, by the representative's order", async () => {
  assert.deepEqual(await pages("/tag/t"), EN_DATE);
  assert.deepEqual(await pages("/vi/tag/t"), VI_DATE);
  // Reading order (positions 1, 2, 3).
  assert.deepEqual(await pages("/series/s"), [["/vi/chi-viet", "/only-en"], ["/both-en"]]);
  assert.deepEqual(await pages("/vi/series/s"), [["/vi/chi-viet", "/only-en"], ["/vi/ca-hai"]]);
  assert.deepEqual(await pages("/author/olga"), EN_DATE);
  assert.deepEqual(await pages("/vi/author/olga"), VI_DATE);
});

test("a tag with no post in the page's language is still a 404", async () => {
  assert.equal((await get("/tag/v")).status, 404);
  assert.deepEqual(await pages("/vi/tag/v"), [["/vi/chi-viet"]]);
});

test("search finds each group once", async () => {
  assert.deepEqual(links((await get("/search?q=kiwi")).body), EN_DATE.flat());
  assert.deepEqual(links((await get("/vi/search?q=kiwi")).body), VI_DATE.flat());
});

test("feeds stay one language", async () => {
  const en = (await get("/feed.xml")).body;
  const vi = (await get("/vi/feed.xml")).body;
  for (const slug of ["both-en", "only-en"]) assert.ok(en.includes(`blog.test/${slug}`), slug);
  assert.ok(!en.includes("chi-viet") && !en.includes("ca-hai"), "no vi post in the en feed");
  for (const slug of ["ca-hai", "chi-viet"]) assert.ok(vi.includes(`blog.test/vi/${slug}`), slug);
  assert.ok(!vi.includes("only-en") && !vi.includes("both-en"), "no en post in the vi feed");
});

/** `/tag` or `/series` index rows as `[href, count]`, the count read from its text. */
const indexRows = (html) =>
  [...html.matchAll(/<li><a href="([^"]+)" dir="auto">[^<]*<\/a><span class="count">([^<]*)<\/span>/g)].map((m) => [
    m[1],
    Number(m[2].match(/\d+/)?.[0]),
  ]);

test("the /tag and /series indexes count each page's own entries, fallbacks included", async () => {
  for (const index of ["/tag", "/vi/tag", "/series", "/vi/series"]) {
    const r = await get(index);
    assert.equal(r.status, 200, index);
    const rows = indexRows(r.body);
    assert.ok(rows.length > 0, `${index}: no rows in ${r.body.slice(0, 300)}`);
    for (const [href, count] of rows) {
      const entries = (await pages(href)).flat();
      assert.equal(count, entries.length, `${index}: ${href} shows ${count}, its page lists ${entries}`);
    }
  }
  // t on every group: 3 entries in both languages (one fallback each); e and v each only in
  // their own language's index.
  assert.deepEqual(indexRows((await get("/tag")).body).sort(), [["/tag/e", 1], ["/tag/t", 3]]);
  assert.deepEqual(indexRows((await get("/vi/tag")).body).sort(), [["/vi/tag/t", 3], ["/vi/tag/v", 1]]);
});

test("a tag only on another language's posts is neither in the index nor a page", async () => {
  assert.ok(!(await get("/vi/tag")).body.includes("/vi/tag/e"), "/vi/tag lists e");
  assert.equal((await get("/vi/tag/e")).status, 404);
  assert.equal((await get("/tag/e")).status, 200);
});

test("a fallback entry links to its own language: its post URL and its tag pages", async () => {
  const vi = (await pages("/vi/tag/t")).flat();
  assert.ok(vi.includes("/only-en"), `the vi tag page lists the en-only post at its en URL: ${vi}`);
  const post = await get("/only-en");
  assert.equal(post.status, 200);
  const tags = [...post.body.matchAll(/<a href="([^"]+)" rel="tag">/g)].map((m) => m[1]).sort();
  assert.deepEqual(tags, ["/tag/e", "/tag/t"]);
  for (const href of tags) assert.equal((await get(href)).status, 200, href);
});
