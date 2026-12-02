// The language switcher, the not-translated page and the table of contents, through the real
// Worker and local D1: a translated post links both ways, an untranslated one links to
// `/<lang>/<slug>` (the original with a notice, noindex, canonical to the original), and every
// other address stays a 404. Three site languages, Vietnamese headings.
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
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T}), ('site_languages', '["en","vi","fr"]', ${T});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '"by_lang"', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`,
  });
  await seed();
});
after(async () => {
  await worker?.stop();
});

const get = async (path) => {
  const res = await fetch(`${worker.url}${path}`, { redirect: "manual" });
  return { status: res.status, body: await res.text(), location: res.headers.get("location") };
};
async function create(post) {
  const res = await fetch(`${worker.url}/api/v1/posts`, {
    method: "POST",
    headers: { authorization: `Bearer ${TOKEN}`, origin: worker.url, "content-type": "application/json" },
    body: JSON.stringify({ markdown: "Some words here.", status: "published", published_at: T - DAY, ...post }),
  });
  const raw = await res.text();
  assert.equal(res.status, 201, raw);
  return JSON.parse(raw);
}

const LONG = "A very long title that keeps going and going and going so that it has to wrap on a phone without any overflow";

async function seed() {
  const hello = await create({ lang: "en", slug: "hello", title: "Hello" });
  await create({ lang: "vi", slug: "xin-chao", title: "Xin ch\u00e0o", translation_of: hello.id });
  await create({ lang: "en", slug: "alone", title: LONG });
  await create({ lang: "vi", slug: "chi-tieng-viet", title: "Ch\u1ec9 ti\u1ebfng Vi\u1ec7t" });
  await create({
    lang: "vi",
    slug: "muc-luc",
    title: "C\u00f3 m\u1ee5c l\u1ee5c",
    markdown: "## B\u1eaft \u0111\u1ea7u\n\nCh\u1eef.\n\n### \u0110\u01b0\u1eddng \u0111i\n\nCh\u1eef.\n\n## K\u1ebft th\u00fac\n\nCh\u1eef.\n",
  });
  await create({ lang: "en", slug: "two-headings", title: "Two", markdown: "## One\n\nx\n\n## Two\n\ny\n" });
  await create({ lang: "en", slug: "three-headings", title: "Three", markdown: "## One\n\nx\n\n### One A\n\nz\n\n## Two\n\ny\n" });
}

test("a translated post links to its translation, the rest to the notice page or a home", async () => {
  const en = await get("/hello");
  assert.equal(en.status, 200);
  assert.match(en.body, /<span lang="en" aria-current="true">English<\/span>/);
  assert.match(en.body, /<a lang="vi" hreflang="vi" href="\/vi\/xin-chao">Ti\u1ebfng Vi\u1ec7t<\/a>/);
  assert.match(en.body, /<a lang="fr" rel="nofollow" href="\/fr\/hello">Fran\u00e7ais<\/a>/);
  const vi = await get("/vi/xin-chao");
  assert.match(vi.body, /<span lang="vi" aria-current="true">Ti\u1ebfng Vi\u1ec7t<\/span>/);
  assert.match(vi.body, /<a lang="en" hreflang="en" href="\/hello">English<\/a>/);
  assert.match(vi.body, /rel="nofollow" href="\/fr\/hello">/, "French shows the original of the group");
  assert.match((await get("/vi/chi-tieng-viet")).body, /hreflang="fr" href="\/fr\/">/, "no original to show: the home");
  assert.doesNotMatch(vi.body, /noindex/);
  assert.match((await get("/")).body, /hreflang="vi" href="\/vi\/">/);
});

test("the not-translated page shows the original with a notice, noindex and a canonical", async () => {
  const r = await get("/vi/alone");
  assert.equal(r.status, 200, r.body);
  assert.match(r.body, /<html lang="vi"/);
  assert.match(r.body, /<article lang="en">/);
  assert.match(r.body, /B\u00e0i n\u00e0y ch\u01b0a \u0111\u01b0\u1ee3c d\u1ecbch sang Ti\u1ebfng Vi\u1ec7t\. \u0110ang hi\u1ec3n th\u1ecb b\u1ea3n g\u1ed1c\./);
  assert.match(r.body, /<meta name="robots" content="noindex">/);
  assert.match(r.body, /<link rel="canonical" href="https:\/\/blog\.test\/alone">/);
  assert.doesNotMatch(r.body, /rel="alternate" hreflang/);
  assert.match(r.body, /<h1>A very long title/);
  const fr = await get("/fr/alone");
  assert.equal(fr.status, 200);
  assert.match(fr.body, /Not translated into Fran\u00e7ais yet\. Showing the original\./);
  const map = (await get("/sitemap.xml")).body;
  assert.doesNotMatch(map, /\/(vi|fr)\/alone/);
  assert.match(map, /https:\/\/blog\.test\/alone/);
});

test("every other notice address is a 404", async () => {
  assert.equal((await get("/vi/nope")).status, 404, "unknown slug");
  assert.equal((await get("/de/alone")).status, 404, "language the site does not list");
  const moved = await get("/vi/hello");
  assert.equal(moved.status, 301, "the group already has a vi version: redirect, no notice");
  assert.equal(new URL(moved.location).pathname, "/vi/xin-chao");
  assert.equal((await get("/chi-tieng-viet")).status, 404, "another language's post is never a guess at the root");
  assert.equal((await get("/fr/chi-tieng-viet")).status, 404, "the original must be in the default language");
  const en = await get("/en/alone");
  assert.equal(en.status, 301);
  assert.equal(new URL(en.location).pathname, "/alone");
  assert.match((await get("/vi/xin-chao")).body, /<h1>Xin ch\u00e0o<\/h1>/, "a real translation is no notice");
});

test("the contents list shows from three headings, with anchors that exist in the body", async () => {
  assert.doesNotMatch((await get("/two-headings")).body, /class="toc"/);
  assert.doesNotMatch((await get("/hello")).body, /class="toc"/);
  const three = (await get("/three-headings")).body;
  assert.match(three, /<nav class="toc" aria-labelledby="toc_title">/);
  assert.match(three, /<h2 id="toc_title">Contents<\/h2>/);
  for (const id of ["one", "one-a", "two"]) {
    assert.match(three, new RegExp(`<a href="#${id}">`));
    assert.match(three, new RegExp(`<h[23] id="${id}"`));
  }
  const vi = (await get("/vi/muc-luc")).body;
  assert.match(vi, /<h2 id="toc_title">M\u1ee5c l\u1ee5c<\/h2>/);
  for (const [, id] of vi.matchAll(/<nav class="toc"[\s\S]*?<\/nav>/g).next().value[0].matchAll(/href="#([^"]+)"/g)) {
    assert.match(vi, new RegExp(`id="${id}"`), `anchor ${id} exists`);
  }
  assert.match(vi, />B\u1eaft \u0111\u1ea7u<\/a>/);
  assert.match(vi, />\u0110\u01b0\u1eddng \u0111i<\/a>/);
});
