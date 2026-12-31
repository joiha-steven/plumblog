// A WordPress import from the file to the reader (web/admin/src/import/): the dry run, then the
// engine twice against the real Worker. The export is written here; the body converter is a
// stand-in, as the real one has its own tests. Storage and locks are the admin tests' own.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { buildPlan } from "../../web/admin/src/import/plan.ts";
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
    return res.ok ? { ok: true, value: json } : { ok: false, error: { status: res.status, code: "bad_response", ...(json?.error ?? json) } };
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
async function imported() {
  const site = await facts();
  const file = fileOf(TEXT);
  const got = await buildPlan(file, { convert, site });
  assert.ok(got.ok, JSON.stringify(got));
  const opened = await openState();
  const run = startRun({ api, file, store: opened.store, convert, locks: fakeLocks(), start: { plan: got.plan, site } });
  run.onChange((p) => p.phase === "paused" && run.cancel());
  return { plan: got.plan, end: await run.done };
}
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
  useDom(t);
  globalThis.indexedDB = fakeIdb();
  t.after(() => delete globalThis.indexedDB);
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
