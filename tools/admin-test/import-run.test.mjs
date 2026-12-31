// The import's engine (web/admin/src/import/run.ts) against a site, a browser storage and a clock
// that can each fail at any step. What the real Worker answers is in worker-test/import-engine.test.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";
import { buildPlan, ROWS } from "../../web/admin/src/import/plan.ts";
import { startRun } from "../../web/admin/src/import/run.ts";
import { openState } from "../../web/admin/src/import/state.ts";
import { AHEAD, OLD, PAST, at, blog, category, convert, post, tag } from "./import-blog.mjs";
import { fileOf, useDom } from "./import-help.mjs";
import { fakeIdb, fakeLocks } from "./import-idb.mjs";
import { fakeClock, fakeSite } from "./import-site.mjs";

const NOW = Date.UTC(2026, 0, 1, 12);
const DAY = 86_400_000;
const paper = [["category", "fold"], ["post_tag", "paper"]];
const HEAD = category(2, "craft") + category(3, "fold", "Fold", "craft") + tag(5, "paper", "Paper");
const ITEMS = [
  post(1, { title: "Secret title", body: "Private words", link: `${OLD}/2020/01/s1/`, terms: paper, excerpt: "Hidden excerpt" }),
  post(2, { type: "page" }),
  post(3, { status: "draft", terms: [["post_tag", "paper"]] }),
  post(4, { status: "future", date: AHEAD }),
  post(5, { status: "private", title: "Diary" }),
  post(6, { slug: "tag", body: `see [one](${OLD}/2020/01/s1/)` }),
  post(7, { status: "trash" }),
];
const TEXT = blog(ITEMS, { head: HEAD });

/** A browser with one export, a site, and nothing imported yet. */
function world(t, { text = TEXT, now = NOW } = {}) {
  useDom(t);
  const clock = fakeClock(now);
  const w = { clock, site: fakeSite({ clock }), idb: fakeIdb(), locks: fakeLocks(), file: fileOf(text), runs: [] };
  globalThis.indexedDB = w.idb;
  t.mock.method(console, "error", () => undefined);
  t.mock.method(console, "warn", () => undefined);
  t.after(() => delete globalThis.indexedDB);
  return w;
}
async function start(w, { fresh = true, file = w.file, convertWith = convert, choices, plan, ...rest } = {}) {
  const site = w.site.facts();
  let begin;
  if (fresh) {
    const got = plan ?? (await buildPlan(file, { convert: convertWith, site, now: w.clock.now(), ...(choices && { choices }) }));
    assert.ok(got.ok, JSON.stringify(got));
    begin = { plan: got.plan, site, ...(choices && { choices }) };
  }
  const opened = await openState();
  assert.ok(opened.ok, opened.code);
  const run = startRun({ api: w.site.api, file, store: opened.store, convert: convertWith, locks: w.locks, now: w.clock.now, sleep: w.clock.sleep, ...(begin && { start: begin }), ...rest });
  w.runs.push(run);
  return run;
}
/** Starts and waits for the run to end or pause. */
async function settle(run) {
  return Promise.race([
    run.done,
    new Promise((done) => {
      const look = (p) => p.phase === "paused" && done(p);
      look(run.progress());
      run.onChange(look);
    }),
    new Promise((_, no) => setTimeout(() => no(new Error(`stuck: ${JSON.stringify(run.progress())}`)), 20_000).unref()),
  ]);
}
const go = async (w, o) => settle(await start(w, o));
/** The tab went away: nothing of its run goes on, and its lock is free. */
const closed = (w) => {
  w.site.before = w.site.after = null;
  w.idb.dieAt = null;
  w.locks.drop();
};
/** Opened again: goes on with what is saved, or starts over when nothing is. */
async function reopen(w, o) {
  const end = await go(w, { fresh: false, ...o });
  return end.code === "nothing_saved" ? go(w, o) : end;
}
const shown = (site) => ({
  posts: site.posts
    .map((p) => [p.client_id, p.kind, p.slug, p.status, p.published_at, p.markdown, p.tags.map((id) => site.tags.find((t) => t.id === id)?.slug)])
    .sort((a, b) => String(a[0]).localeCompare(String(b[0]))),
  tags: site.tags.map((t) => [t.slug, t.name]).sort(),
  redirects: [...site.redirects].sort(),
  folders: [...site.folders].sort(),
});
const twice = (site) => site.made.filter((m, i) => site.made.indexOf(m) !== i);
const states = (w) => JSON.stringify([...w.idb.dbs].map(([n, d]) => [n, d.version, [...d.stores].map(([s, m]) => [s, [...m]])]));

/** The run nothing interrupts, which every other must equal. */
async function whole(t, o) {
  const w = world(t, o);
  const end = await go(w);
  assert.equal(end.phase, "done", JSON.stringify(end));
  return { w, end, shown: shown(w.site), requests: w.site.asked.length, saves: w.idb.landed };
}

test("an import makes each post once, as planned, and forgets itself", async (t) => {
  const { w, end, shown: got } = await whole(t);
  assert.deepEqual(end.counts, { total: 7, created: 6, already: 0, skipped: 1, failed: 0, left: 0 });
  assert.deepEqual(got.posts.map((p) => p.slice(1)), [
    ["post", "s1", "published", at(PAST), "Private words", ["fold", "paper"]],
    ["page", "s2", "published", at(PAST), "b2", []],
    ["post", "s3", "draft", null, "b3", ["paper"]],
    ["post", "s4", "scheduled", at(AHEAD), "b4", []],
    ["post", "s5", "draft", null, "b5", []],
    ["post", "tag-2", "published", at(PAST), "see [one](/s1)", []],
  ]);
  for (const [id] of got.posts) assert.match(String(id), /^wp-[0-9a-f]{12}-\d$/);
  assert.deepEqual(got.redirects, [["/2020/01/s1", "/s1"], ["/category/craft/fold", "/tag/fold"], ["/feed", "/feed.xml"], ["/s6", "/tag-2"]]);
  assert.deepEqual(got.folders, [["/category/*", "/tag/*"]]);
  assert.equal(end.cleared, true);
  assert.ok(!/wp-|s1|paper/.test(states(w)), states(w));
  assert.equal(w.locks.held, false);
  // Reading never costs a write, and the engine never changes or deletes anything.
  assert.deepEqual([...new Set(w.site.asked.map(([m, p]) => `${m} ${p.replace(/\?.*|\d+$/, "")}`))].sort(), ["GET /api/auth/me", "GET /api/v1/redirects", "GET /api/v1/tags", "POST /api/v1/posts", "POST /api/v1/tags", "PUT /api/v1/redirects"]);
});

test("a tab closed before or after any request, or any save, costs nothing", async (t) => {
  const clean = await whole(t);
  const stops = [];
  for (let n = 1; n <= clean.requests; n++) stops.push(["request", "before", n], ["request", "after", n]);
  for (let n = 1; n <= clean.saves; n++) stops.push(["save", "before", n], ["save", "after", n]);
  assert.ok(stops.length > 80, String(stops.length));
  for (const [what, when, n] of stops) {
    const w = world(t);
    const name = `${what} ${when} ${n}`;
    await new Promise((died) => {
      if (what === "save") Object.assign(w.idb, { dieAt: { [when]: n }, died });
      else w.site[when] = (at) => (at === n ? (died(), "hang") : undefined);
      void go(w).catch(() => undefined);
    });
    closed(w);
    const end = await reopen(w);
    assert.equal(end.phase, "done", `${name}: ${JSON.stringify(end)}`);
    assert.deepEqual(shown(w.site), clean.shown, name);
    assert.deepEqual(twice(w.site), [], name);
    // Forgotten with its last save, the import is new again, and finds every post.
    const over = name === `save after ${clean.saves}`;
    assert.deepEqual(end.counts, over ? { ...clean.end.counts, created: 0, already: 6 } : clean.end.counts, name);
  }
});

test("what is done is not sent again", async (t) => {
  const w = world(t);
  await new Promise((died) => {
    w.site.before = (_n, m, _p, b) => (m === "POST" && b.title === "T4" ? (died(), "hang") : undefined);
    void go(w).catch(() => undefined);
  });
  closed(w);
  const from = w.site.asked.length;
  await reopen(w);
  assert.deepEqual(w.site.asked.slice(from).filter(([m, p]) => m === "POST" && p.endsWith("/posts")).map(([, , b]) => b.title), ["T4", "Diary", "T6"]);
  assert.equal(w.site.asked.slice(from).some(([m, p]) => m === "POST" && p.endsWith("/tags")), false);
});

test("an answer lost, or a request that never arrived, is asked again and made once", async (t) => {
  const clean = await whole(t);
  for (const when of ["before", "after"]) {
    for (let n = 1; n <= clean.requests; n++) {
      const w = world(t);
      w.site[when] = (at) => (at === n ? "lost" : undefined);
      const end = await go(w);
      assert.deepEqual([end.phase, shown(w.site), twice(w.site), end.counts], ["done", clean.shown, [], clean.end.counts], `${when} ${n}`);
    }
  }
});

test("run again with nothing remembered: no post twice, and an edited one untouched", async (t) => {
  const { w } = await whole(t);
  const [first, second, third] = w.site.posts;
  Object.assign(first, { title: "Edited", slug: "edited", markdown: "Mine now", version: 2 });
  Object.assign(second, { status: "trashed" });
  Object.assign(third, { title: "Edited draft" });
  const before = structuredClone(w.site.posts);
  w.idb.dbs.clear();
  const end = await go(w);
  assert.deepEqual(w.site.posts, before);
  assert.deepEqual([end.phase, end.counts], ["done", { total: 7, created: 0, already: 6, skipped: 1, failed: 0, left: 0 }]);
  // The old address goes where the post is now.
  assert.ok(![...w.site.redirects.values()].includes("/edited-2"));
});

test("each limit and failure: the right pause, until the right time, and nothing lost", async (t) => {
  const clean = await whole(t);
  const midnight = Date.UTC(2026, 0, 2);
  const no = (status, code, extra = {}) => ({ ok: false, error: { code, status, ...extra } });
  for (const [name, answer, code, until] of [
    ["database", no(503, "store.daily_limit", { resets_at: midnight + 5 }), "daily_limit", midnight + 5],
    ["database, no time given", no(503, "store.daily_limit"), "daily_limit", midnight],
    ["writes", no(429, "api.daily_write_limit", { resets_at: midnight }), "daily_limit", midnight],
    ["uploads", no(429, "media.daily_quota", { resets_at: midnight }), "media_limit", midnight],
    ["Cloudflare's page", no(429, "bad_response"), "daily_requests", midnight],
    ["signed out", no(401, "auth.unauthenticated"), "signed_out", null],
    ["no right", no(403, "auth.forbidden"), "forbidden", null],
    ["demo", no(403, "demo.read_only"), "read_only", null],
    ["offline", no(0, "network"), "offline", null],
    ["server down", no(500, "internal"), "server_error", null],
    ["not our answer", no(502, "bad_response"), "server_error", null],
  ])
    for (const [method, path] of [["GET", "/api/auth/me"], ["POST", "/api/v1/tags"], ["POST", "/api/v1/posts"], ["PUT", "/api/v1/redirects"]]) {
      const w = world(t);
      let down = false;
      w.site.before = (_n, m, p) => (down ||= m === method && p === path) && answer;
      const run = await start(w);
      const at = await settle(run);
      assert.deepEqual([at.phase, at.code, at.until], ["paused", code, until], `${name} ${path}`);
      const asked = w.site.asked.length;
      await new Promise((r) => setTimeout(r, 5));
      assert.equal(w.site.asked.length, asked, `${name}: silent while paused`);
      w.site.before = null;
      run.resume();
      const end = await settle(run);
      assert.deepEqual([end.phase, shown(w.site), twice(w.site), end.counts], ["done", clean.shown, [], clean.end.counts], `${name} ${path}`);
    }
});

test("over the minute's limit it waits as long as it is told, then goes on", async (t) => {
  const w = world(t);
  let left = 2;
  w.site.before = (_n, m) => (m === "POST" && left-- > 0 ? { ok: false, error: { code: "api.rate_limited", status: 429, retry_after: "17" } } : undefined);
  const seen = [];
  const run = await start(w);
  run.onChange((p) => p.phase === "waiting" && seen.push([p.code, p.until]));
  assert.equal((await settle(run)).phase, "done");
  assert.deepEqual(w.clock.slept, [17_000, 17_000]);
  assert.deepEqual(seen[0], ["rate_limited", NOW + 17_000]);
  assert.equal(new Set(w.site.made).size, w.site.made.length);
});

test("the ceiling stops before the request that would cross it, and a new UTC day frees it", async (t) => {
  const clean = await whole(t);
  const cost = (m, p, b) => (m === "GET" ? 0 : p.endsWith("/tags") ? ROWS.tag : p.endsWith("/redirects") ? (b.from.endsWith("/*") ? ROWS.folder : ROWS.redirect) : b.status === "published" ? (b.kind === "page" ? ROWS.page : ROWS.published + ROWS.publishedTag * (b.tags?.length ?? 0)) : ROWS.unpublished + ROWS.unpublishedTag * (b.tags?.length ?? 0));
  const ceiling = 100;
  const w = world(t);
  const days = new Map();
  w.site.before = (_n, m, p, b) => {
    const day = Math.floor(w.clock.now() / DAY);
    days.set(day, (days.get(day) ?? 0) + cost(m, p, b));
  };
  const run = await start(w, { ceiling });
  let at = await settle(run);
  let pauses = 0;
  while (at.phase === "paused") {
    pauses++;
    assert.deepEqual([at.code, at.until % DAY], ["day_ceiling", 0]);
    // Asked again too early, it stays: nothing is sent.
    const before = w.site.made.length;
    if (pauses === 1) {
      run.resume();
      at = await settle(run);
      assert.deepEqual([at.phase, at.code, w.site.made.length], ["paused", "day_ceiling", before]);
    }
    w.clock.at = at.until;
    run.resume();
    at = await settle(run);
  }
  assert.ok(pauses >= 2, String(pauses));
  for (const [day, rows] of days) assert.ok(rows <= ceiling, `${day}: ${rows}`);
  assert.deepEqual([at.phase, shown(w.site)], ["done", clean.shown]);
  // The day's count outlives the import and a closed tab.
  const again = world(t);
  await go(again);
  again.site.posts.length = 0;
  const paused = await go(again, { ceiling: 200 });
  assert.equal(paused.code, "day_ceiling");
});

test("rows are counted before the request: a tab that dies never writes more than it counted", async (t) => {
  const w = world(t);
  const counted = () => w.idb.dbs.get("plumblog-import").stores.get("run").get("rows")?.used ?? 0;
  let sent = 0;
  w.site.before = (_n, m, p, b) => {
    if (m === "GET") return;
    sent += p.endsWith("/posts") ? (b.status === "published" ? ROWS.page : ROWS.unpublished) : 8;
    assert.ok(counted() >= sent, `${counted()} counted, ${sent} sent`);
  };
  assert.equal((await go(w)).phase, "done");
});

test("two tabs: the second is told, and a tab that loses its lock stops", async (t) => {
  const w = world(t);
  let release;
  w.site.before = (_n, m) => (m === "POST" && !release ? new Promise((r) => (release = () => r({ ok: false, error: { code: "network", status: 0 } }))) : undefined);
  const first = await start(w);
  while (!release) await new Promise((r) => setTimeout(r, 1));
  const second = await go(w);
  assert.deepEqual([second.phase, second.code], ["stopped", "busy"]);
  w.locks.steal();
  release();
  const end = await settle(first);
  assert.deepEqual([end.phase, end.code], ["stopped", "lock_lost"]);
  const asked = w.site.asked.length;
  await new Promise((r) => setTimeout(r, 20));
  assert.equal(w.site.asked.length, asked);
  const none = await go(world(t), { locks: null });
  assert.deepEqual([none.phase, none.code], ["stopped", "lock_unavailable"]);
});

test("an address taken since the dry run: the next free one, or left out; the post there is safe", async (t) => {
  for (const onTaken of ["suffix", "skip"]) {
    const w = world(t);
    const plan = await buildPlan(w.file, { convert, site: w.site.facts(), now: NOW, choices: { onTaken } });
    const mine = structuredClone(w.site.add({ slug: "s1", title: "Mine", markdown: "Keep" }));
    const end = await go(w, { plan, choices: { onTaken } });
    assert.deepEqual(w.site.posts.find((p) => p.id === mine.id), mine);
    const got = w.site.posts.find((p) => p.title === "Secret title");
    const item = end.items.find((i) => i.index === 0);
    if (onTaken === "suffix") {
      assert.deepEqual([got.slug, item.outcome.slug, w.site.redirects.get("/2020/01/s1")], ["s1-2", "s1-2", "/s1-2"]);
      // A link written after it follows the post.
      assert.equal(w.site.posts.find((p) => p.slug === "tag-2").markdown, "see [one](/s1-2)");
      assert.ok(item.issues.some((i) => i.code === "slug_taken"));
    } else {
      assert.equal(got, undefined);
      assert.deepEqual([item.outcome.as, item.outcome.code, end.counts.skipped], ["skipped", "slug_taken", 2]);
      assert.equal(w.site.redirects.has("/2020/01/s1"), false);
    }
  }
  // Never the address planned for a later item.
  const y = world(t, { text: blog([post(1), post(2, { slug: "s1-2" })]) });
  const both = await buildPlan(y.file, { convert, site: y.site.facts(), now: NOW });
  y.site.add({ slug: "s1" });
  assert.deepEqual((await go(y, { plan: both })).items.map((i) => i.outcome.slug), ["s1-3", "s1-2"]);
  // The same post, sent since by another owner: known by title and date, once per twin.
  const w = world(t, { text: blog([post(1, { title: "Same" }), post(2, { title: "Same" })]) });
  const plan = await buildPlan(w.file, { convert, site: w.site.facts(), now: NOW });
  w.site.add({ slug: "s1", title: "Same", published_at: at(PAST), author_id: 9 });
  const end = await go(w, { plan });
  assert.deepEqual([end.counts.already, end.counts.created, w.site.posts.length], [1, 1, 2]);
});

test("tags the owner deleted or added meanwhile, and redirects of theirs", async (t) => {
  const w = world(t);
  let gone = false;
  w.site.before = (_n, m, p) => {
    if (m === "POST" && p.endsWith("/posts") && !gone) {
      gone = true;
      w.site.tags.splice(0, 1);
    }
  };
  const end = await go(w);
  assert.equal(end.phase, "done");
  assert.deepEqual(shown(w.site).posts[0][6], ["fold", "paper"]);

  const x = world(t);
  const plan = await buildPlan(x.file, { convert, site: x.site.facts(), now: NOW });
  x.site.tags.push({ id: 7, slug: "paper", name: "Owner's" });
  x.site.redirects.set("/feed", "/mine");
  let added = false;
  // This one arrives while the run is on, after it listed them.
  x.site.after = (_n, m, p) => {
    if (m === "POST" && p.endsWith("/posts") && !added) added = !!x.site.redirects.set("/2020/01/s1", "/mine-too");
  };
  const done = await go(x, { plan });
  assert.equal(x.site.tags.filter((g) => g.slug === "paper").length, 1);
  assert.deepEqual([x.site.redirects.get("/feed"), x.site.redirects.get("/2020/01/s1")], ["/mine", "/mine-too"]);
  assert.ok(done.items[0].issues.some((i) => i.code === "redirect_exists"));
  assert.ok(done.rest.issues.some((i) => i.code === "redirect_exists"));
});

test("a date that passes while the run is paused: published, with its own date", async (t) => {
  const soon = "2026-01-01 13:00:00";
  const w = world(t, { text: blog([post(1, { status: "future", date: soon }), post(2, { status: "publish", date: soon }), post(3, { status: "future", date: PAST })]) });
  // Refused once the text is ready: what goes out is decided again at the next try.
  w.site.before = (_n, m) => (m === "POST" ? { ok: false, error: { code: "auth.unauthenticated", status: 401 } } : undefined);
  const run = await start(w);
  assert.equal((await settle(run)).code, "signed_out");
  assert.equal(w.site.asked.at(-1)[2].status, "scheduled");
  w.site.before = null;
  w.clock.at = at(soon) + DAY;
  run.resume();
  assert.equal((await settle(run)).phase, "done");
  assert.deepEqual(w.site.posts.map((p) => [p.status, p.published_at]), [["published", at(soon)], ["published", at(soon)], ["draft", null]]);
  // A clock here that is behind the site's does not cost the post.
  const x = world(t, { text: blog([post(1, { status: "future", date: soon })]) });
  let first = true;
  x.site.before = (_n, m) => (m === "POST" && first ? ((first = false), { ok: false, error: { code: "input.invalid", status: 400, field: "published_at" } }) : undefined);
  await go(x);
  assert.equal(x.site.asked.findLast(([m]) => m === "POST")[2].status, "published");
});

test("only what the plan called public can go out public, whatever is saved", async (t) => {
  const w = world(t);
  await new Promise((died) => {
    w.site.before = (_n, m) => (m === "POST" ? (died(), "hang") : undefined);
    void go(w).catch(() => undefined);
  });
  closed(w);
  const items = w.idb.dbs.get("plumblog-import").stores.get("items");
  for (const i of items.values()) i.planned = "published";
  await reopen(w);
  assert.deepEqual(w.site.posts.filter((p) => p.title === "Diary" || p.title === "T3").map((p) => p.status), ["draft", "draft"]);
});

test("another file, an edited one, another owner", async (t) => {
  const half = async () => {
    const w = world(t);
    await new Promise((died) => {
      w.site.before = (_n, m, p) => (m === "POST" && p.endsWith("/posts") ? (died(), "hang") : undefined);
      void go(w).catch(() => undefined);
    });
    closed(w);
    return w;
  };
  const a = await half();
  const other = await go(a, { fresh: false, file: fileOf(blog([post(1)])) });
  assert.deepEqual([other.phase, other.code, a.site.posts.length], ["stopped", "other_file", 0]);
  assert.equal((await reopen(a)).phase, "done", "the right file still goes on");

  const b = await half();
  b.site.user = 2;
  const stranger = await go(b, { fresh: false });
  assert.deepEqual([stranger.phase, stranger.code, b.site.posts.length], ["stopped", "other_user", 0]);

  // Signed in as someone else in another tab, while this one runs.
  const c = world(t);
  c.site.before = (_n, m, p) => (m === "POST" && p.endsWith("/posts") ? { ok: false, error: { code: "auth.unauthenticated", status: 401 } } : undefined);
  const run = await start(c);
  await settle(run);
  c.site.before = null;
  c.site.user = 2;
  run.resume();
  const end = await settle(run);
  assert.deepEqual([end.phase, end.code, c.site.posts.length], ["stopped", "other_user", 0]);

  // Edited in the middle, past what tells one file from another: only that item is left.
  const pad = post(90, { status: "trash", body: "x".repeat(1_100_000) });
  const text = (word) => blog([pad, post(1, { body: word }), post(2), pad]);
  const d = world(t, { text: text("one") });
  const plan = await buildPlan(d.file, { convert, site: d.site.facts(), now: NOW });
  const edited = await go(d, { plan, file: fileOf(text("two")) });
  assert.deepEqual([edited.counts.created, edited.counts.failed, edited.items[0].outcome.code], [1, 1, "file_changed"]);
});

test("one bad item never stops the rest, and the totals add up to the plan", async (t) => {
  const bad = { T2: "input.too_complex", T3: "api.body_too_large" };
  const w = world(t);
  const calls = new Map();
  const moody = (body, c) => {
    calls.set(body, (calls.get(body) ?? 0) + 1);
    if (body === "b4" && calls.get(body) > 1) throw new Error("deep");
    return convert(body, c);
  };
  w.site.before = (_n, m, p, b) => {
    if (m !== "POST" || !p.endsWith("/posts")) return undefined;
    if (bad[b.title]) return { ok: false, error: { code: bad[b.title], status: 400 } };
    // A text that kills the Worker each time, on a site that is well.
    return b.title === "Diary" ? { ok: false, error: { code: "bad_response", status: 503 } } : undefined;
  };
  const end = await go(w, { convertWith: moody });
  assert.deepEqual(end.counts, { total: 7, created: 2, already: 0, skipped: 1, failed: 4, left: 0 });
  assert.deepEqual(end.items.map((i) => i.outcome.code), ["", "input.too_complex", "api.body_too_large", "body_failed", "server_error", ""]);
  const { total, ...parts } = end.counts;
  assert.equal(Object.values(parts).reduce((a, b) => a + b), total);

  // Every post failing that way is the site, not the posts: it pauses, and all are sent later.
  const x = world(t);
  x.site.before = (_n, m) => (m === "POST" ? { ok: false, error: { code: "store.failed", status: 500 } } : undefined);
  const text = blog(Array.from({ length: 8 }, (_, i) => post(i + 1)));
  x.file = fileOf(text);
  const run = await start(x);
  assert.deepEqual([(await settle(run)).code, x.site.posts.length], ["server_error", 0]);
  x.site.before = null;
  run.resume();
  assert.deepEqual((await settle(run)).counts, { total: 8, created: 8, already: 0, skipped: 0, failed: 0, left: 0 });
});

test("a redirect or tag the site refuses is listed, and its post is made", async (t) => {
  const w = world(t);
  w.site.before = (_n, m, p, b) => ((m === "PUT" && b.from === "/2020/01/s1") || (p.endsWith("/tags") && m === "POST" && b.slug === "fold") ? { ok: false, error: { code: "redirect.loop", status: 400 } } : undefined);
  const end = await go(w);
  assert.equal(end.counts.created, 6);
  assert.deepEqual(end.items[0].issues.filter((i) => /failed/.test(i.code)), [{ code: "tag_failed", what: "fold", count: 1 }, { code: "redirect_failed", what: "redirect.loop", count: 1 }]);
});

test("storage that fills up, midway or at the start, stops the run safely", async (t) => {
  const clean = await whole(t);
  for (let n = 1; n <= clean.saves; n++) {
    const w = world(t);
    w.idb.refuse = () => (w.idb.begun >= n ? "QuotaExceededError" : undefined);
    const end = await go(w);
    // The last save only forgets: everything is made, and the run says it could not tidy up.
    if (n === clean.saves) assert.deepEqual([end.phase, end.cleared], ["done", false]);
    else assert.deepEqual([end.phase, end.code], ["stopped", "state_full"], String(n));
    assert.equal(w.locks.held, false);
    w.idb.refuse = null;
    const later = await reopen(w);
    assert.deepEqual([later.phase, shown(w.site), twice(w.site)], ["done", clean.shown, []], String(n));
  }
});

test("nothing written, no title, text, excerpt or picture address is stored", async (t) => {
  const w = world(t, { text: blog([...ITEMS, post(9, { body: `![p](${OLD}/lamp.jpg)`, password: "lampword" }), post(8, { type: "attachment", status: "inherit", extra: `<wp:attachment_url>${OLD}/cover.jpg</wp:attachment_url>` })], { head: HEAD }) });
  let most = "";
  w.site.before = () => {
    const now = states(w);
    if (now.length > most.length) most = now;
  };
  await go(w);
  assert.match(most, /paper/);
  assert.doesNotMatch(most, /Secret|Private words|Hidden|Diary|lamp|cover\.jpg|mira|old\.example/);
  const keys = new Set([...most.matchAll(/"(\w+)":/g)].map((m) => m[1]));
  assert.deepEqual([...keys].sort(), ["already", "as", "code", "commentsEnabled", "count", "day", "end", "file", "floor", "from", "hash", "id", "index", "issues", "key", "kind", "lang", "led", "name", "onTaken", "outcome", "perDay", "pictures", "pinned", "planned", "post", "range", "redirects", "refs", "site", "size", "skipped", "slug", "start", "status", "tags", "to", "total", "used", "user", "webhooks", "what"]);
});

test("pause and cancel answer within one request; cancel keeps what was made", async (t) => {
  const clean = await whole(t);
  for (const what of ["pause", "cancel"])
    for (let n = 1; n <= clean.requests; n++) {
      const w = world(t);
      let run;
      w.site.after = (at) => void (at === n && run[what]());
      run = await start(w);
      const end = await settle(run);
      assert.equal(w.site.asked.length, n, `${what} ${n}`);
      if (what === "pause") {
        assert.deepEqual([end.phase, end.code], ["paused", "asked"]);
        run.resume();
        assert.deepEqual([(await settle(run)).phase, shown(w.site), twice(w.site)], ["done", clean.shown, []], `${what} ${n}`);
      } else {
        assert.deepEqual([end.phase, end.counts.created, end.cleared, w.locks.held], ["cancelled", w.site.posts.length, true, false], `${what} ${n}`);
        assert.equal(end.counts.left, 6 - w.site.posts.length);
      }
    }
  // In a wait it does not sit the wait out.
  const w = world(t);
  w.site.before = (_n, m) => (m === "POST" ? { ok: false, error: { code: "api.rate_limited", status: 429, retry_after: "60" } } : undefined);
  const run = await start(w, { sleep: (_ms, signal) => new Promise((r) => signal.addEventListener("abort", () => r(false), { once: true })) });
  while (run.progress().phase !== "waiting") await new Promise((r) => setTimeout(r, 1));
  run.cancel();
  assert.equal((await settle(run)).phase, "cancelled");
});

test("pictures: the step gets what it needs, its notes last, and a stop of its own pauses the run", async (t) => {
  const file = post(8, { type: "attachment", status: "inherit", extra: `<wp:attachment_url>${OLD}/c.jpg</wp:attachment_url>` });
  const text = blog([post(1, { body: "![p](u)", extra: "<wp:postmeta><wp:meta_key>_thumbnail_id</wp:meta_key><wp:meta_value>8</wp:meta_value></wp:postmeta>" }), file]);
  const withPictures = (body, c) => ({ ...convert(body, c), pictures: ["u"] });
  const w = world(t, { text });
  const plain = await go(w, { convertWith: withPictures });
  assert.deepEqual(plain.items[0].issues.filter((i) => /left/.test(i.code)), [{ code: "picture_left", what: "", count: 1 }, { code: "cover_left", what: "", count: 1 }]);

  const x = world(t, { text });
  const seen = [];
  const pictures = async (c) => {
    seen.push([c.saved, c.pictures, c.item.coverId, c.attachment(8).url]);
    if (!c.saved) {
      await c.reserve(10);
      await c.save({ u: 5 });
      return { ok: false, stop: { code: "media_limit", until: 7 } };
    }
    return { ok: true, markdown: "![p](/new)", coverId: 5, issues: [] };
  };
  const run = await start(x, { convertWith: withPictures, pictures });
  const at = await settle(run);
  assert.deepEqual([at.phase, at.code, at.until], ["paused", "media_limit", 7]);
  run.resume();
  assert.equal((await settle(run)).phase, "done");
  assert.deepEqual(seen, [[null, ["u"], 8, `${OLD}/c.jpg`], [{ u: 5 }, ["u"], 8, `${OLD}/c.jpg`]]);
  assert.deepEqual([x.site.posts[0].markdown, x.site.posts[0].cover_media_id], ["![p](/new)", 5]);
});

test("the site's answers decide: links and redirects never lead to an address only planned", async (t) => {
  // Post 1 links to a later one whose address is taken before it is sent, and to one that is left out.
  const old = (n) => `${OLD}/2020/s${n}/`;
  const text = blog([post(1, { body: `[a](${old(2)}) [b](${old(3)}) [c](${old(4)})` }), post(2, { link: old(2) }), post(3, { link: old(3) }), post(4, { link: old(4) })]);
  const w = world(t, { text });
  const plan = await buildPlan(w.file, { convert, site: w.site.facts(), now: NOW });
  w.site.add({ slug: "s2" });
  w.site.before = (_n, m, _p, b) => (m === "POST" && b.title === "T3" ? { ok: false, error: { code: "input.too_complex", status: 400 } } : undefined);
  const end = await go(w, { plan });
  assert.deepEqual(end.items[0].issues, [{ code: "link_stale", what: "", count: 2 }]);
  assert.deepEqual([w.site.redirects.get("/2020/s2"), w.site.redirects.has("/2020/s3"), w.site.redirects.get("/2020/s4")], ["/s2-2", false, "/s4"]);

  // Here since last month, as a draft, and moved by the owner; public in this export.
  const x = world(t, { text: blog([post(1, { link: old(1) }), post(2, { link: old(2) }), post(3, { body: `[a](${old(2)})` })]) });
  const first = await go(x);
  assert.equal(first.counts.created, 3);
  x.site.redirects.clear();
  Object.assign(x.site.posts[0], { status: "draft", title: "Mine" });
  Object.assign(x.site.posts[1], { slug: "moved", title: "Mine too" });
  x.site.posts.pop();
  const again = await go(x);
  assert.deepEqual([again.counts.already, again.counts.created, x.site.posts[0].status], [2, 1, "draft"]);
  assert.deepEqual(again.items[0].issues.map((i) => i.code), ["already_here", "already_draft"]);
  assert.deepEqual([x.site.redirects.has("/2020/s1"), x.site.redirects.get("/2020/s2")], [false, "/moved"]);
  assert.equal(x.site.posts[2].markdown, "[a](/moved)");
});

test("posts found by the dry run are looked at again: moved, or gone for good", async (t) => {
  const text = blog([post(1, { link: `${OLD}/2020/s1/` }), post(2)]);
  const w = world(t, { text });
  for (const n of [1, 2]) w.site.add({ slug: `here-${n}`, title: `T${n}`, published_at: at(PAST), author_id: 9 });
  const plan = await buildPlan(w.file, { convert, site: w.site.facts(), now: NOW });
  assert.equal(plan.plan.counts.already, 2);
  w.site.posts[0].slug = "moved";
  w.site.posts.pop();
  const end = await go(w, { plan });
  assert.deepEqual([end.counts.already, end.counts.created, w.site.redirects.get("/2020/s1"), w.site.posts[1].title], [1, 1, "/moved", "T2"]);
});

test("a redirect the owner adds at a planned address after the dry run stays", async (t) => {
  for (const onTaken of ["suffix", "skip"]) {
    const w = world(t);
    const plan = await buildPlan(w.file, { convert, site: w.site.facts(), now: NOW, choices: { onTaken } });
    let added = false;
    w.site.before = (_n, m, p) => void (m === "POST" && p.endsWith("/tags") && !added && (added = !!w.site.redirects.set("/s1", "/sale")));
    const end = await go(w, { plan, choices: { onTaken } });
    assert.equal(w.site.redirects.get("/s1"), "/sale");
    assert.deepEqual([end.items[0].outcome.as, end.items[0].outcome.slug], onTaken === "suffix" ? ["created", "s1-2"] : ["skipped", ""]);
  }
  // And one at the target of a planned redirect.
  const x = world(t);
  const plan = await buildPlan(x.file, { convert, site: x.site.facts(), now: NOW });
  x.site.redirects.set("/tag/fold", "/series/fold");
  const end = await go(x, { plan });
  assert.equal(x.site.redirects.get("/tag/fold"), "/series/fold");
  assert.deepEqual(end.rest.issues, [{ code: "redirect_exists", what: "", count: 1 }]);
});

test("an answer in another person's name stops the run", async (t) => {
  const w = world(t);
  w.site.after = (_n, m, p, _b, got) => (m === "POST" && p.endsWith("/posts") ? { ok: true, value: { ...got.value, author_id: 2 } } : undefined);
  const end = await go(w);
  assert.deepEqual([end.phase, end.code, end.counts.created], ["stopped", "other_user", 1]);
});

test("three items that break the site each time are passed at the second round", async (t) => {
  const w = world(t, { text: blog([1, 2, 3, 4].map((n) => post(n))) });
  w.site.before = (_n, m, _p, b) => (m === "POST" && b.title !== "T4" ? { ok: false, error: { code: "bad_response", status: 503 } } : undefined);
  const run = await start(w);
  const at = await settle(run);
  assert.deepEqual([at.code, at.counts.left], ["server_error", 4]);
  run.resume();
  const end = await settle(run);
  assert.deepEqual([end.phase, end.counts.failed, end.counts.created], ["done", 3, 1]);
});

test("a cover deleted meanwhile costs the cover, not the post", async (t) => {
  const w = world(t, { text: blog([post(1)]) });
  w.site.before = (_n, m, _p, b) => (m === "POST" && b.cover_media_id ? { ok: false, error: { code: "input.invalid", status: 400, field: "cover_media_id" } } : undefined);
  const end = await go(w, { pictures: ({ markdown }) => Promise.resolve({ ok: true, markdown, coverId: 5, issues: [] }) });
  assert.deepEqual([end.counts.created, end.items[0].issues], [1, [{ code: "cover_left", what: "", count: 1 }]]);
});

test("a thousand posts", { timeout: 60_000 }, async (t) => {
  const w = world(t, { text: blog(Array.from({ length: 1000 }, (_, i) => post(i + 1, { link: `${OLD}/2020/s${i + 1}/`, terms: [["post_tag", `t${i % 20}`]] }))) });
  const end = await go(w, { ceiling: 800_000 });
  assert.deepEqual([end.counts.created, w.site.posts.length, w.site.tags.length, w.site.redirects.size, twice(w.site)], [1000, 1000, 20, 1001, []]);
});
