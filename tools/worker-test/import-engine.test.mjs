// A WordPress import from the file to the reader (web/admin/src/import/): the dry run, then the
// engine against the real Worker, with what an owner may change while it waits. The exports are
// written here. Storage and locks are the admin tests' own.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { buildPlan } from "../../web/admin/src/import/plan.ts";
import { convertBody } from "../../web/admin/src/import/html.ts";
import { startRun } from "../../web/admin/src/import/run.ts";
import { openState } from "../../web/admin/src/import/state.ts";
import { AHEAD, OLD, PAST, at, blog, category, convert, post, tag } from "../admin-test/import-blog.mjs";
import { fileOf, useDom } from "../admin-test/import-help.mjs";
import { fakeIdb, fakeLocks } from "../admin-test/import-idb.mjs";
import { startWorker } from "./harness.mjs";

const T = Date.now();
const SESSION = randomBytes(32).toString("base64url");
const token = createHash("sha256").update(SESSION).digest("hex");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const realFetch = globalThis.fetch;
let w;

before(async () => {
  w = await startWorker();
  w.exec(`INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
      (101, 'im-olga', 'im-olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
    INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${token}', 101, ${T}, ${T + 86_400_000});`);
});
after(async () => {
  await w?.stop();
});

const HEAD = category(2, "craft") + category(3, "fold", "Fold", "craft") + tag(5, "paper", "Paper");
const both = [["category", "fold"], ["post_tag", "paper"]];
const TEXT = blog(
  [
    post(1, { title: "Lantern", body: "First words", link: `${OLD}/2020/01/s1/`, terms: both }),
    post(2, { title: "About", type: "page" }),
    post(3, { title: "Later", status: "future", date: AHEAD }),
    post(4, { title: "Diary", body: "for nobody", status: "private" }),
    post(5, { title: "Kite", slug: "taken", body: `see [one](${OLD}/2020/01/s1/)`, terms: [["post_tag", "paper"]] }),
    post(6, { title: "Again", link: `${OLD}/promo/`, slug: "promo" }),
    post(7, { title: "Bin", status: "trash" }),
  ],
  { head: HEAD },
);

/** Every request the engine makes, with the rows D1 wrote for it as the test build logs them. */
const rows = [];
const api = {
  async me() {
    const got = await api.call("GET", "/api/auth/me");
    return got.ok ? { ok: true, value: got.value.user } : got;
  },
  async call(method, path, body) {
    const lines = () => (w.log().match(/\[wrangler:info\] [A-Z]+ \/api\//g) ?? []).length;
    const seen = lines();
    const mark = w.log().length;
    const res = await realFetch(w.url + path, {
      method,
      headers: { origin: w.url, cookie: `__Host-plumblog_session=${SESSION}`, ...(body && { "content-type": "application/json" }) },
      ...(body && { body: JSON.stringify(body) }),
    });
    const text = await res.text();
    if (method !== "GET") {
      for (let i = 0; i < 200 && lines() <= seen; i++) await sleep(25);
      const written = [...w.log().slice(mark).matchAll(/d1\.rows \S+ written=(\d+)/g)].reduce((t, m) => t + Number(m[1]), 0);
      rows.push({ method, path, body, written });
    }
    const json = text.startsWith("{") ? JSON.parse(text) : undefined;
    return res.ok ? { ok: true, value: json } : { ok: false, error: { ...json, status: res.status, code: json?.error ?? "bad_response" } };
  },
};
const must = async (...a) => {
  const got = await api.call(...a);
  assert.ok(got.ok, JSON.stringify(got));
  return got.value;
};
async function facts() {
  const posts = w.query("SELECT id, kind, slug, status, title, published_at FROM posts");
  const { redirects, folders } = await must("GET", "/api/v1/redirects?limit=100");
  return { lang: "en", plan: "free", posts, tags: w.query("SELECT id, slug, name FROM tags"), redirects, folders, webhooks: 0 };
}
/** Plans and starts an import; `on()` goes on a day later, `end()` is how it ends. */
async function begun(text, { ceiling = 1e6, choices, lang = "en", convertWith = convert, ...rest } = {}) {
  const site = { ...(await facts()), lang };
  const file = fileOf(text);
  const got = await buildPlan(file, { convert: convertWith, site, ...(choices && { choices }) });
  assert.ok(got.ok, JSON.stringify(got));
  const opened = await openState();
  let now = Date.now();
  const run = startRun({ api, file, store: opened.store, convert: convertWith, locks: fakeLocks(), now: () => now, ceiling, start: { plan: got.plan, site, ...(choices && { choices }) }, ...rest });
  const stop = () =>
    Promise.race([
      run.done,
      new Promise((done) => {
        const look = (p) => p.phase === "paused" && done(p);
        look(run.progress());
        run.onChange(look);
      }),
    ]);
  const on = () => {
    now += 86_400_000;
    run.resume();
    return stop();
  };
  return { plan: got.plan, run, stop, on };
}
async function imported(text = TEXT, o) {
  const it = await begun(text, o);
  const end = await it.stop();
  if (end.phase === "paused") it.run.cancel();
  return { plan: it.plan, end: await it.run.done };
}
/** Nothing remembered from before. */
function browser(t) {
  useDom(t);
  globalThis.indexedDB = fakeIdb();
  t.after(() => delete globalThis.indexedDB);
}
/** Where a path is redirected, in the short spelling: a rename in the admin writes `/en/x`. */
const redirect = (from) => w.query("SELECT from_path, to_path FROM redirects").find((r) => [from, `/en${from}`].includes(r.from_path))?.to_path.replace(/^\/en\//, "/");
const titled = (title) => w.query(`SELECT id, slug, status, version, lang, kind, markdown, cover_media_id FROM posts WHERE title = '${title}'`)[0];
const table = () => ({
  posts: w.query("SELECT slug, kind, status, published_at, title, markdown, version FROM posts ORDER BY id"),
  tags: w.query("SELECT slug, name FROM tags ORDER BY slug"),
  redirects: w.query("SELECT from_path, to_path FROM redirects ORDER BY from_path"),
  folders: w.query("SELECT * FROM redirect_prefixes ORDER BY 1"),
});
const reader = async (path) => {
  const res = await realFetch(w.url + path, { redirect: "manual" });
  return { status: res.status, to: res.headers.get("location")?.replace(w.url, "") ?? null, text: await res.text() };
};

test("an export becomes posts readers can open at their old addresses; a second run adds nothing", async (t) => {
  browser(t);
  await must("POST", "/api/v1/posts", { lang: "en", slug: "taken", title: "Owner's", markdown: "mine", status: "published" });
  await must("PUT", "/api/v1/redirects", { from: "/promo", to: "/sale" });
  rows.length = 0;
  const { plan, end } = await imported();
  assert.deepEqual([end.phase, end.code, end.counts], ["done", null, { total: 7, created: 6, already: 0, skipped: 1, failed: 0, left: 0 }], JSON.stringify(end.items.map((i) => [i.outcome, i.issues])));

  const made = table();
  const mine = made.posts.filter((p) => p.title !== "Owner's" && /^(Lantern|About|Later|Diary|Kite|Again|Bin)$/.test(p.title));
  assert.deepEqual(mine.map((p) => [p.title, p.slug, p.kind, p.status, p.published_at]), [
    ["Lantern", "s1", "post", "published", at(PAST)],
    ["About", "s2", "page", "published", at(PAST)],
    ["Later", "s3", "post", "scheduled", at(AHEAD)],
    ["Diary", "s4", "post", "draft", null],
    ["Kite", "taken-2", "post", "published", at(PAST)],
    ["Again", "promo-2", "post", "published", at(PAST)],
  ]);
  assert.deepEqual(made.posts.filter((p) => p.title === "Owner's").map((p) => [p.slug, p.markdown, p.version]), [["taken", "mine", 1]]);
  for (const [from, to] of [["/2020/01/s1", "/s1"], ["/promo", "/sale"], ["/category/craft/fold", "/tag/fold"], ["/feed", "/feed.xml"]]) assert.equal(made.redirects.find((r) => r.from_path === from)?.to_path, to, from);

  // What a reader sees.
  const one = await reader("/s1");
  assert.equal(one.status, 200);
  assert.match(one.text, /First words/);
  assert.match(one.text, /2020/);
  assert.equal((await reader("/s2")).status, 200);
  assert.match((await reader("/taken-2")).text, /href="\/s1"/);
  for (const path of ["/s3", "/s4", "/s7"]) assert.equal((await reader(path)).status, 404, path);
  for (const path of ["/", "/archive", "/feed.xml", "/tag/paper", "/sitemap.xml"]) assert.doesNotMatch((await reader(path)).text, /Diary|for nobody|Later/, path);
  for (const [from, to] of [["/2020/01/s1", "/s1"], ["/category/fold", "/tag/fold"], ["/category/craft/fold", "/tag/fold"], ["/feed", "/feed.xml"]]) {
    const got = await reader(from);
    assert.deepEqual([got.status, got.to], [301, to], from);
    assert.equal((await reader(to)).status, 200, to);
  }

  // The estimate against what D1 wrote.
  const sum = (part) => rows.filter((r) => r.path.endsWith(part)).reduce((n, r) => n + r.written, 0);
  const real = { tags: sum("/tags"), posts: sum("/posts"), redirects: sum("/redirects") };
  console.log(`import rows real=${JSON.stringify(real)} estimate=${JSON.stringify(plan.rows)}`);
  for (const [part, n] of Object.entries(real)) assert.ok(n > 0 && Math.abs(n - plan.rows[part]) <= plan.rows[part] * 0.15, `${part}: ${n} written, ${plan.rows[part]} planned`);

  // Once more, with nothing remembered.
  globalThis.indexedDB = fakeIdb();
  rows.length = 0;
  const second = await imported();
  assert.deepEqual([second.end.phase, second.end.counts], ["done", { total: 7, created: 0, already: 6, skipped: 1, failed: 0, left: 0 }], JSON.stringify(second.end.items.map((i) => [i.outcome, i.issues])));
  assert.deepEqual(table(), made);
  // Only the draft, which has no date to know it by, is sent again; the site answers with the one it has.
  assert.deepEqual(rows.map((r) => r.body.title), ["Diary"]);
  assert.ok(rows[0].written <= 1, String(rows[0].written));

  // A post in the trash still answers for itself, so the import neither revives nor repeats it.
  const id = w.query("SELECT id FROM posts WHERE title = 'About'")[0].id;
  await must("POST", `/api/v1/posts/${id}/trash`, {});
  globalThis.indexedDB = fakeIdb();
  const third = await imported();
  assert.equal(third.end.counts.already, 6);
  assert.ok(third.end.items.some((i) => i.issues.some((x) => x.code === "already_trashed")));
  assert.deepEqual(w.query("SELECT status FROM posts WHERE title = 'About'"), [{ status: "trashed" }]);
});

const link = (name) => ({ link: `${OLD}/2020/${name}/`, slug: name });
const POST = 45;

test("what the owner changes while it waits for the next day is kept, and led to right", async (t) => {
  browser(t);
  // A redirect at the address planned for the second post.
  let it = await begun(blog([post(11, { title: "One" }), post(12, { title: "Two", slug: "deal" })]), { ceiling: POST + 5 });
  assert.equal((await it.stop()).code, "day_ceiling");
  await must("PUT", "/api/v1/redirects", { from: "/deal", to: "/sale" });
  await it.on();
  assert.deepEqual([redirect("/deal"), titled("Two").slug], ["/sale", "deal-2"]);
  it.run.cancel();
  await it.run.done;

  // One at the old address of a post, one for a post renamed, one for a post gone for good.
  const after = async (name, title, act) => {
    globalThis.indexedDB = fakeIdb();
    it = await begun(blog([post(20 + title.length, { title, ...link(name) })]), { ceiling: POST + 5 });
    assert.equal((await it.stop()).code, "day_ceiling", title);
    await act(titled(title));
    await it.on();
    it.run.cancel();
    return it.run.done;
  };
  await after("three", "Three", () => must("PUT", "/api/v1/redirects", { from: "/2020/three", to: "/mine" }));
  assert.equal(redirect("/2020/three"), "/mine");
  await after("four", "Four", ({ id, version }) => must("PATCH", `/api/v1/posts/${id}`, { expected_version: version, slug: "four-new" }));
  assert.deepEqual([redirect("/2020/four"), redirect("/four")], ["/four-new", "/four-new"]);
  assert.deepEqual([(await reader("/2020/four")).to, (await reader("/four")).to, (await reader("/four-new")).status], ["/four-new", "/four-new", 200]);
  const gone = await after("removed", "Removed", async ({ id }) => {
    await must("POST", `/api/v1/posts/${id}/trash`, {});
    await must("DELETE", `/api/v1/posts/${id}`);
  });
  assert.deepEqual([gone.items[0].outcome.code, redirect("/2020/removed"), titled("Removed")], ["post_deleted", undefined, undefined]);
});

test("a post is asked for by its client_id: found though it moved, and another blog's is not taken for it", async (t) => {
  browser(t);
  const text = blog([post(31, { title: "Moved", ...link("moved") })]);
  const choices = { onTaken: "skip" };
  // Its answer is lost, with everything the browser knew of it but the plan.
  let lost;
  const it = await begun(text, { choices, api: { ...api, call: async (m, p, b) => (m === "POST" && p.endsWith("/posts") && !lost ? ((lost = await api.call(m, p, b)), { ok: false, error: { status: 401, code: "auth.unauthenticated" } }) : api.call(m, p, b)) } });
  assert.equal((await it.stop()).code, "signed_out");
  await must("PATCH", `/api/v1/posts/${lost.value.id}`, { expected_version: lost.value.version, slug: "moved-on" });
  assert.equal(redirect("/moved"), "/moved-on");
  rows.length = 0;
  const end = await it.on();
  assert.deepEqual([end.counts.created, end.counts.skipped, redirect("/2020/moved")], [1, 0, "/moved-on"], JSON.stringify(end.items));
  assert.ok(rows[0].body.slug === "/" && rows[0].written <= 1, JSON.stringify(rows[0]));

  // Not known: refused before anything is written.
  const before = w.query("SELECT count(*) AS n FROM posts")[0].n;
  const asked = await api.call("POST", "/api/v1/posts", { client_id: "wp-000000000000-1", slug: "/", title: "", markdown: "" });
  assert.deepEqual([asked.error.status, asked.error.code, w.query("SELECT count(*) AS n FROM posts")[0].n], [400, "input.invalid", before]);
  assert.ok(rows.at(-1).written <= 1, String(rows.at(-1).written));

  globalThis.indexedDB = fakeIdb();
  const other = await imported(blog([post(31, { title: "Another blog", slug: "another", link: `${OLD}/2024/another/`, date: "2024-01-01 00:00:00" })]));
  assert.deepEqual([other.end.items[0].outcome.code, other.end.counts.already, titled("Another blog"), redirect("/2024/another")], ["client_id_taken", 0, undefined, undefined]);

  // WordPress gives every new blog the same first post: same number, title and address.
  const hello = { title: "Hello world!", slug: "hello-world" };
  await imported(blog([post(32, { ...hello, link: `${OLD}/2020/hello/` })]));
  globalThis.indexedDB = fakeIdb();
  const second = await imported(blog([post(32, { ...hello, link: `${OLD}/2024/hello/`, date: "2024-01-01 00:00:00" })]));
  assert.deepEqual([second.end.items[0].outcome.code, second.end.counts.already, redirect("/2020/hello"), redirect("/2024/hello")], ["already_unsure", 0, "/hello-world", undefined]);
  assert.equal(w.query("SELECT count(*) AS n FROM posts WHERE title = 'Hello world!'")[0].n, 1);
});

test("the real converter: a gallery, a cover, shortcodes and blocks, as a reader sees them", async (t) => {
  browser(t);
  w.exec(`INSERT INTO media (id, r2_key, mime, bytes, width, height, created_at) VALUES (900, 'cover-key.png', 'image/png', 10, 4, 3, ${T});`);
  const file = (id, extra = "") => post(id, { type: "attachment", status: "inherit", title: `Picture ${id}`, link: `${OLD}/picture-${id}/`, extra: `<wp:attachment_url>${OLD}/wp-content/uploads/p${id}.jpg</wp:attachment_url>${extra}` });
  const body = `<!-- wp:paragraph -->\n<p>See <a href="${OLD}/2020/target/">the other</a>.</p>\n<!-- /wp:paragraph -->\n\nOld <b>style</b>\nsecond line\n\n[gallery ids="62,63"]\n\n[caption id="x" width="9"]<img src="${OLD}/wp-content/uploads/p64.jpg" alt="Boat" /> At sea[/caption]\n\n[code]if (a < b) go();[/code]\n\n[odd_box color="red"]Inside words[/odd_box]\n\n[[gallery]]`;
  const cover = "<wp:postmeta><wp:meta_key>_thumbnail_id</wp:meta_key><wp:meta_value>62</wp:meta_value></wp:postmeta>";
  const text = blog([post(60, { title: "Voyage", ...link("voyage"), body, extra: cover, terms: [["post_tag", "paper"]] }), post(61, { title: "Target", ...link("target"), body: "Here" }), file(62), file(63), file(64)], { head: tag(5, "paper", "Paper") });
  const seen = [];
  const pictures = async ({ item, markdown, pictures: list }) => (seen.push([item.coverId, list]), { ok: true, markdown, coverId: item.coverId && 900, issues: [] });
  const { end } = await imported(text, { convertWith: convertBody, pictures });
  assert.deepEqual([end.phase, end.counts.created, end.counts.failed], ["done", 2, 0], JSON.stringify(end.items.map((i) => [i.outcome, i.issues])));
  const picture = (n) => `${OLD}/wp-content/uploads/p${n}.jpg`;
  assert.deepEqual(seen, [[62, [picture(62), picture(63), picture(64)]], [null, []]]);
  assert.deepEqual(end.items[0].issues.map((i) => [i.code, i.what]).filter(([c]) => c === "body.shortcode"), [["body.shortcode", "odd_box"]]);
  const made = titled("Voyage");
  assert.equal(made.cover_media_id, 900);
  assert.doesNotMatch(made.markdown, /\[gallery ids|\[caption|\[odd_box|<!--/);
  const page = await reader("/voyage");
  assert.equal(page.status, 200);
  for (const want of [/href="\/target"[^>]*>the other</, /<strong>style<\/strong>/, /p62\.jpg/, /p63\.jpg/, /alt="Boat"/, /At sea/, /if \(a &lt; b\) go\(\);/, /Inside words/, /\[gallery\]/]) assert.match(page.text, want);
  assert.equal((await reader("/2020/voyage")).to, "/voyage");
  // Again, with nothing remembered: the same text, nothing new.
  globalThis.indexedDB = fakeIdb();
  const again = await imported(text, { convertWith: convertBody, pictures });
  assert.deepEqual([again.end.counts.already, again.end.counts.created, titled("Voyage")], [2, 0, made]);
});

test("two languages: posts go into the main one, and the other's addresses are safe", async (t) => {
  browser(t);
  await must("PUT", "/api/v1/settings/site_languages", { value: ["vi", "en"] });
  await must("PUT", "/api/v1/settings/site_lang", { value: "vi" });
  const mine = await must("POST", "/api/v1/posts", { lang: "en", slug: "lotus", title: "Lotus", markdown: "English one", status: "published" });
  await must("PUT", "/api/v1/redirects", { from: "/vi/river", to: "/sale" });
  const language = (slug) => [["language", slug, slug]];
  const text = blog([
    post(71, { title: "Hoa sen", ...link("lotus"), body: `[b](${OLD}/2020/rain/)`, terms: language("vi") }),
    post(72, { title: "Rain", ...link("rain"), terms: [...language("en"), ["post_tag", "lake"]] }),
    post(73, { title: "River", ...link("river"), terms: language("vi") }),
  ], { head: tag(6, "lake", "Lake") });
  const { end } = await imported(text, { lang: "vi" });
  assert.deepEqual([end.phase, end.counts.created], ["done", 3], JSON.stringify(end.items.map((i) => [i.outcome, i.issues])));
  assert.deepEqual(["Hoa sen", "Rain", "River"].map((x) => [titled(x).slug, titled(x).lang]), [["lotus-2", "vi"], ["rain", "vi"], ["river-2", "vi"]]);
  assert.deepEqual([titled("Lotus").id, titled("Lotus").version, redirect("/vi/river")], [mine.id, 1, "/sale"]);
  assert.ok(end.items.every((i) => i.issues.some((x) => x.code === "term_dropped" && x.what === "language")));
  for (const [from, to] of [["/2020/lotus", "/lotus-2"], ["/2020/rain", "/rain"], ["/2020/river", "/river-2"]]) assert.deepEqual([(await reader(from)).to, (await reader(to)).status], [to, 200], from);
  assert.match((await reader("/lotus-2")).text, /href="\/rain"/);
  // The site itself shows a post without a translation at its short address.
  assert.match((await reader("/lotus")).text, /English one/);
  assert.equal((await reader("/tag/lake")).status, 200);
  globalThis.indexedDB = fakeIdb();
  const again = await imported(text, { lang: "vi" });
  assert.deepEqual([again.end.counts.already, again.end.counts.created], [3, 0]);
});
