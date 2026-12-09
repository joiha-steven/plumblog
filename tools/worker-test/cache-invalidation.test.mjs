// Every write that changes what readers see must show on the very next request, whatever the
// Cache API and the R2 page copies hold: warm every kind of reader URL, make one change through
// the API, and read them all again at once. Any stale page here is a bug.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { startWorker } from "./harness.mjs";

const T = Date.now();
const DAY = 86_400_000;
const YEAR = `/archive/${new Date(T - DAY).getUTCFullYear()}`;
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const hash = createHash("sha256").update(TOKEN).digest("hex");

let worker;
let tag;
let series;
let alpha;
let beta;
before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T});`,
  });
  tag = (await api("POST", "/tags", { slug: "plums", name: "Plums" })).json;
  series = (await api("POST", "/series", { slug: "orchard", title: "The Orchard", description: "Growing plums." })).json;
  alpha = await create({ slug: "alpha", title: "Alpha original" });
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
const ok = (r) => {
  assert.ok(r.status >= 200 && r.status < 300, `${r.status} ${r.raw}`);
  return r.json;
};
const create = async (post) =>
  ok(await api("POST", "/posts", { markdown: "Some words here.", status: "published", published_at: T - DAY, tags: [tag.id], series_id: series.id, series_position: 1, ...post }));

/** Every reader URL a post change can reach. */
const urls = (slug) => ["/", `/${slug}`, "/tag/plums", "/series/orchard", YEAR, "/feed.xml", "/rss.xml", "/feed.json", "/sitemap.xml", "/llms.txt"];
const read = async (path) => {
  const res = await fetch(`${worker.url}${path}`, { redirect: "manual" });
  return { status: res.status, body: await res.text(), cache: res.headers.get("x-plumblog-cache") };
};
/** Reads each URL until its answer is a cache hit (the first fills it, after the response), at most 5 s. */
async function warm(paths) {
  const hits = [];
  for (const p of paths) {
    let r = await read(p);
    for (let i = 0; i < 50 && r.cache !== "hit"; i++) {
      await new Promise((ok) => setTimeout(ok, 100));
      r = await read(p);
    }
    hits.push(r.cache);
  }
  return hits;
}
/** Next-request check: `want` maps a path to a predicate over its answer. */
async function expectNow(want) {
  for (const [path, check] of Object.entries(want)) {
    const r = await read(path);
    assert.ok(check(r), `${path} is stale: ${r.status} cache=${r.cache} ${r.body.slice(0, 200)}`);
  }
}
const has = (s) => (r) => r.status === 200 && r.body.includes(s);
/** The text is not there (an emptied tag or series is a 404, which also counts). */
const gone = (s) => (r) => !r.body.includes(s);
const lacks = (s) => (r) => r.status === 200 && !r.body.includes(s);

test("the pages are cached before each change (so the checks below mean something)", async () => {
  const hits = await warm(urls("alpha"));
  assert.deepEqual(hits, urls("alpha").map(() => "hit"), urls("alpha").join(" "));
});

const edit = async (fields) => {
  const r = ok(await api("PATCH", `/posts/${alpha.id}`, { ...fields, expected_version: alpha.version }));
  alpha = r;
};

test("editing a post shows everywhere on the next request", async () => {
  await edit({ title: "Alpha edited", markdown: "Brand new words." });
  await expectNow({
    "/": has("Alpha edited"),
    "/alpha": has("Brand new words"),
    "/tag/plums": has("Alpha edited"),
    "/series/orchard": has("Alpha edited"),
    [YEAR]: has("Alpha edited"),
    "/feed.xml": has("Alpha edited"),
    "/rss.xml": has("Alpha edited"),
    "/feed.json": has("Alpha edited"),
    "/llms.txt": has("Alpha edited"),
    "/sitemap.xml": has("/alpha"),
  });
});

test("publishing a new post shows everywhere on the next request", async () => {
  await warm(urls("beta"));
  beta = await create({ slug: "beta", title: "Beta fresh" });
  await expectNow({
    "/": has("Beta fresh"),
    "/beta": has("Beta fresh"),
    "/tag/plums": has("Beta fresh"),
    "/series/orchard": has("Beta fresh"),
    [YEAR]: has("Beta fresh"),
    "/feed.xml": has("Beta fresh"),
    "/feed.json": has("Beta fresh"),
    "/sitemap.xml": has("/beta"),
  });
});

test("unpublishing hides the post everywhere on the next request", async () => {
  await warm(urls("alpha"));
  await edit({ status: "draft", published_at: null });
  await expectNow({
    "/": lacks("Alpha edited"),
    "/tag/plums": lacks("Alpha edited"),
    "/series/orchard": lacks("Alpha edited"),
    [YEAR]: lacks("Alpha edited"),
    "/feed.xml": lacks("Alpha edited"),
    "/feed.json": lacks("Alpha edited"),
    "/sitemap.xml": lacks("/alpha<"),
    "/alpha": (r) => r.status === 404,
  });
});

test("deleting a post hides it everywhere on the next request", async () => {
  await warm(urls("beta"));
  ok(await api("POST", `/posts/${beta.id}/trash`));
  await expectNow({
    "/": gone("Beta fresh"),
    "/tag/plums": gone("Beta fresh"),
    "/series/orchard": gone("Beta fresh"),
    "/feed.xml": gone("Beta fresh"),
    "/sitemap.xml": gone("/beta<"),
    "/beta": (r) => r.status === 404,
  });
});

test("a site title change shows on every page and feed on the next request", async () => {
  await create({ slug: "gamma", title: "Gamma stays" });
  await warm(urls("gamma"));
  ok(await api("PUT", "/settings/site_title", { value: "Renamed Orchard" }));
  await expectNow({
    "/": has("Renamed Orchard"),
    "/gamma": has("Renamed Orchard"),
    "/tag/plums": has("Renamed Orchard"),
    "/series/orchard": has("Renamed Orchard"),
    "/feed.xml": has("Renamed Orchard"),
    "/feed.json": has("Renamed Orchard"),
    "/llms.txt": has("Renamed Orchard"),
  });
});

test("adding a site language shows on the next request", async () => {
  await warm(["/", "/vi/"]);
  ok(await api("PUT", "/settings/multilang", { value: "by_lang" }));
  ok(await api("PUT", "/settings/site_languages", { value: ["en", "vi"] }));
  await expectNow({
    "/": has('hreflang="vi"'),
    "/vi/": (r) => r.status === 200 && r.body.includes('<html lang="vi"'),
  });
});

test("a theme option change shows on the next request", async () => {
  await warm(["/", "/gamma"]);
  ok(await api("PUT", "/themes/spring/options/accent", { value: { light: "#aa0033", dark: "#ff8899" } }));
  await expectNow({ "/": has("#aa0033"), "/gamma": has("#aa0033") });
});

test("enabling and disabling a plugin shows on the next request", async () => {
  await warm(["/", "/gamma"]);
  ok(await api("PUT", "/plugins/back-to-top", { enabled: true }));
  await expectNow({ "/gamma": has("back-to-top") });
  ok(await api("PUT", "/plugins/back-to-top", { enabled: false }));
  await expectNow({ "/gamma": lacks("back-to-top") });
});

test("renaming a tag and a series shows on the next request", async () => {
  await create({ slug: "delta", title: "Delta here" });
  await warm(["/", "/delta", "/tag/plums", "/series/orchard", "/tag", "/series"]);
  ok(await api("PATCH", `/tags/${tag.id}`, { name: "Plum Trees" }));
  ok(await api("PATCH", `/series/${series.id}`, { title: "The Big Orchard" }));
  await expectNow({
    "/tag/plums": has("Plum Trees"),
    "/tag": has("Plum Trees"),
    "/delta": (r) => r.status === 200 && r.body.includes("Plum Trees") && r.body.includes("The Big Orchard"),
    "/series/orchard": has("The Big Orchard"),
    "/series": has("The Big Orchard"),
  });
});

test("a new post is found by search on the next request, a trashed one is not", async () => {
  await warm(["/search?q=zebrafish"]);
  const z = await create({ slug: "zebra", title: "Zebrafish notes", markdown: "Zebrafish swim." });
  await expectNow({ "/search?q=zebrafish": has("Zebrafish notes") });
  ok(await api("POST", `/posts/${z.id}/trash`));
  await expectNow({ "/search?q=zebrafish": gone("Zebrafish notes") });
});

test("adding and removing a redirect shows on the next request", async () => {
  const before = await read("/old-plums");
  assert.equal(before.status, 404);
  ok(await api("PUT", "/redirects", { from: "/old-plums", to: "/delta" }));
  const r = await fetch(`${worker.url}/old-plums`, { redirect: "manual" });
  assert.equal(r.status, 301, "the new redirect answers at once, not the cached 404");
  ok(await api("DELETE", "/redirects?from=%2Fold-plums"));
  assert.equal((await read("/old-plums")).status, 404, "and removing it is as quick");
});

// Cloudflare turns a strong ETag into a weak one (`W/"..."`) when it compresses the answer, so a
// browser sends that form back; a Worker that only matches the exact string answers 200 with the
// whole body every time (seen on the demo's feeds and sitemap).
const status = async (path, inm) => (await fetch(`${worker.url}${path}`, { headers: { "if-none-match": inm } })).status;

test("If-None-Match matches the tag weak, listed or exact, on a warm page (entry) and a cold one (wasm)", async () => {
  await create({ slug: "cold-one", title: "Cold one" }); // never requested: no Cache API or R2 copy
  const tag = (await fetch(`${worker.url}/feed.xml`)).headers.get("etag");
  assert.match(tag, /^W\//, "pages carry a weak ETag: Cloudflare keeps those on HTML it rewrites");
  const bare = tag.replace(/^W\//, "");
  const forms = [tag, bare, `W/${bare}`, `"other", ${tag}`];
  const cold = await fetch(`${worker.url}/cold-one`, { headers: { "if-none-match": forms[2] } });
  assert.equal(cold.status, 304, "cold");
  assert.notEqual(cold.headers.get("x-plumblog-entry"), "js", "the cold answer came from wasm");
  await warm(["/feed.xml"]);
  for (const inm of forms) assert.equal(await status("/feed.xml", inm), 304, `warm ${inm}`);
  assert.equal(await status("/feed.xml", '"other"'), 200, "a different tag still gets the page");
});

// The tag names the site's state, not a path: it must never turn a missing page into a 304.
test("a missing path is a 404 whatever If-None-Match says, `*` and the site's own tag included", async () => {
  const tag = (await fetch(`${worker.url}/feed.xml`)).headers.get("etag");
  for (const inm of ["*", tag, tag.replace(/^W\//, "")]) {
    assert.equal(await status("/no-such-page", inm), 404, inm);
  }
  await warm(["/feed.xml"]);
  assert.equal(await status("/feed.xml", "*"), 200, "`*` is no match on a page that exists either");
});

// A deploy changes templates and the asset stamps in the theme's paths with no content edit. A browser that
// holds the old page must get the new one, so the tag carries the deployed version id (a restart
// of the test Worker is a new version, as a deploy is).
test("a new deploy with the same content changes the ETag, so the old tag gets the new page", async () => {
  await warm(["/gamma"]);
  const before = await fetch(`${worker.url}/gamma`);
  const oldTag = before.headers.get("etag");
  await before.text();
  assert.equal(await status("/gamma", oldTag), 304, "same deploy: 304");
  await worker.stop({ keepState: true });
  worker = await startWorker({ state: worker.state, port: Number(new URL(worker.url).port) });
  const after = await fetch(`${worker.url}/gamma`, { headers: { "if-none-match": oldTag } });
  await after.text();
  assert.equal(after.status, 200, "the old tag must not get a 304 from the new deploy");
  assert.notEqual(after.headers.get("etag"), oldTag);
});
