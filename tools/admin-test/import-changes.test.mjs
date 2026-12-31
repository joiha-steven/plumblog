// What an owner, another importer or a clock changes while an import waits (web/admin/src/import/):
// nothing of theirs is undone, and nothing leads nowhere.
import assert from "node:assert/strict";
import { test } from "node:test";
import { buildPlan, ROWS } from "../../web/admin/src/import/plan.ts";
import { judge } from "../../web/admin/src/import/answers.ts";
import { forget } from "../../web/admin/src/import/run.ts";
import { openState } from "../../web/admin/src/import/state.ts";
import { OLD, PAST, at, blog, category, convert, post } from "./import-blog.mjs";
import { fileOf } from "./import-help.mjs";
import { DAY, NOW, closed, go, owner, reopen, settle, start, twice, world } from "./import-world.mjs";

const old = (n) => `${OLD}/2020/s${n}/`;
const no = (status, code, extra = {}) => ({ ok: false, error: { code, status, ...extra } });
const codes = (item) => item.issues.map((i) => i.code);
const sent = (w, m, part) => w.site.asked.filter(([how, path]) => how === m && path.endsWith(part));
/** Runs to its end over as many days as it takes; `paused(n)` is called in each pause. */
async function days(w, o, paused = () => undefined) {
  const run = await start(w, o);
  let now = await settle(run);
  for (let n = 1; now.phase === "paused"; n++) {
    assert.ok(n < 60, JSON.stringify(now));
    await paused(n);
    w.clock.at = now.until ?? w.clock.at;
    run.resume();
    now = await settle(run);
  }
  return now;
}

test("whatever the owner does during a wait, at any point, is kept and led to right", async (t) => {
  const text = blog([post(1, { link: old(1), terms: [["category", "fold"]] }), post(2, { link: old(2) })], { head: category(3, "fold", "Fold", "craft") + category(2, "craft") });
  const acts = {
    "a redirect at a planned address": (w) => owner.redirect(w, "/s1", "/sale") && ["/s1", "/sale"],
    "the same, spelled with the language": (w) => owner.redirect(w, "/s1", "/x") && w.site.redirects.delete("/s1") && owner.redirect(w, "/en/s1", "/sale") && ["/en/s1", "/sale"],
    "a redirect at an old address": (w) => !w.site.redirects.has("/2020/s1") && owner.redirect(w, "/2020/s1", "/mine") && ["/2020/s1", "/mine"],
    "a redirect at a tag's page": (w) => owner.redirect(w, "/en/tag/fold", "/series/fold") && ["/en/tag/fold", "/series/fold"],
    "a folder rule": (w) => !w.site.folders.has("/category/*") && !!w.site.folders.set("/category/*", "/elsewhere/*") && null,
    "a post renamed": (w) => owner.rename(w, "T1", "s1-new") && null,
    "a post in the trash": (w) => owner.trash(w, "T1") && null,
    "a post gone for good": (w) => owner.remove(w, "T1") && null,
    "a tag gone": (w) => w.site.tags.length > 0 && !w.site.tags.splice(0) && null,
  };
  let done = 0;
  // Each ceiling makes it wait at other requests.
  for (const [name, act] of Object.entries(acts))
    for (let ceiling = ROWS.published; ceiling <= 130; ceiling += 3)
      for (const when of [1, 2, 3]) {
        const w = world(t, { text });
        let mine;
        let had = new Map();
        const end = await days(w, { ceiling }, (n) => {
          if (n !== when) return;
          mine = act(w);
          if (mine !== false) done++;
          had = new Map(w.site.redirects);
        });
        const label = `${name}, ceiling ${ceiling}, wait ${when}`;
        assert.equal(end.phase, "done", label);
        if (mine) assert.equal(w.site.redirects.get(mine[0]), mine[1], label);
        const there = new Set(["/feed.xml", "/", ...w.site.posts.filter((p) => p.status === "published").map((p) => `/${p.slug}`), ...w.site.tags.map((g) => `/tag/${g.slug}`)]);
        for (const [from, to] of w.site.redirects) if (had.get(from) !== to) assert.ok(there.has(to) && !w.site.redirects.has(to), `${label}: ${from} -> ${to}`);
        assert.deepEqual(twice(w.site).filter((x) => x.startsWith("post")), [], label);
      }
  assert.ok(done > 200, String(done));
});

test("a client_id that is another post's: told apart, left alone, nothing leads to it", async (t) => {
  // Two blogs exported from one address, as `localhost` often is.
  const w = world(t, { text: blog([post(1, { title: "First blog", link: old(1) }), post(2, { title: "Draft one", status: "draft" }), post(3, { title: "Kept" })]) });
  await go(w);
  const before = structuredClone(w.site.posts);
  const plain = { title: "Second blog", slug: "other", link: `${OLD}/2024/other/`, date: "2024-01-01 00:00:00" };
  w.file = fileOf(blog([post(1, plain), post(2, { title: "Draft two", slug: "draft-two", status: "draft" }), post(3, { title: "Kept", slug: "kept", date: "2024-02-02 00:00:00" })]));
  const end = await go(w);
  assert.deepEqual(w.site.posts, before);
  assert.deepEqual(end.items.map((i) => [i.outcome.as, i.outcome.code, i.outcome.post]), [["skipped", "client_id_taken", null], ["skipped", "client_id_taken", null], ["skipped", "already_unsure", null]]);
  assert.deepEqual([end.counts.already, end.counts.skipped], [0, 3]);
  assert.equal(w.site.redirects.has("/2024/other"), false);
  assert.ok(end.items.slice(0, 2).every((i) => !codes(i).includes("already_here")));
});

test("the same client_id is the same post only when enough else is the same", async (t) => {
  const link = `${OLD}/2024/b/`;
  const later = "2024-01-01 00:00:00";
  const A = { title: "Hello world!", slug: "hello-world", body: "A" };
  const B = { ...A, body: "B", link };
  const draft = { status: "draft" };
  for (const [name, a, b, as, code] of [
    ["WordPress's own first post, of two blogs", A, { ...B, date: later }, "skipped", "already_unsure"],
    ["title only", A, { ...B, slug: "hi", date: later }, "skipped", "already_unsure"],
    ["date only", A, { ...B, title: "Hi", slug: "hi" }, "skipped", "already_unsure"],
    ["address only", A, { ...B, title: "Hi", date: later }, "skipped", "already_unsure"],
    ["nothing", A, { ...B, title: "Hi", slug: "hello-world-guide", date: later }, "skipped", "client_id_taken"],
    ["nothing, though one address begins like the other", { ...A, slug: "hello-world-guide" }, { ...B, title: "Hi", date: later }, "skipped", "client_id_taken"],
    ["date and address", A, { ...B, title: "Hi" }, "already", ""],
    ["untitled, date and address", { ...A, title: "" }, { ...B, title: "" }, "already", ""],
    ["untitled, nothing else", { ...A, title: "" }, { ...B, title: "", slug: "hi", date: later }, "skipped", "client_id_taken"],
    ["untitled drafts at one address", { ...A, ...draft, title: "" }, { ...B, ...draft, title: "" }, "skipped", "already_unsure"],
    ["untitled drafts", { ...A, ...draft, title: "" }, { ...B, ...draft, title: "", slug: "hi" }, "skipped", "client_id_taken"],
    ["drafts, title and address", { ...A, ...draft }, { ...B, ...draft }, "already", ""],
    ["drafts, title only", { ...A, ...draft }, { ...B, ...draft, slug: "hi" }, "skipped", "already_unsure"],
    ["a draft that is public now, title and address", { ...A, ...draft }, B, "already", ""],
    ["a page and a post", { ...A, type: "page" }, B, "skipped", "already_unsure"],
    ["a page and a post, nothing", { ...A, type: "page" }, { ...B, title: "Hi", slug: "hi", date: later }, "skipped", "client_id_taken"],
  ]) {
    const w = world(t, { text: blog([post(1, a)]) });
    await go(w);
    const before = structuredClone(w.site.posts);
    w.file = fileOf(blog([post(1, b)]));
    const end = await go(w);
    const [item] = end.items;
    assert.deepEqual([item.outcome.as, item.outcome.code, w.site.posts], [as, code, before], name);
    assert.equal(w.site.redirects.has("/2024/b"), as === "already" && before[0].status === "published", name);
    assert.deepEqual(codes(item).filter((c) => c.startsWith("already")), as === "already" ? ["already_here", ...(b.status !== "draft" && a.status === "draft" ? ["already_draft"] : [])] : [], name);
  }
});

test("another person's import of the same drafts is told of, not taken for new", async (t) => {
  const items = [post(1, { status: "draft" }), post(2, { status: "draft", title: "" }), post(3, { status: "draft" }), post(4)];
  const w = world(t, { text: blog(items) });
  await go(w);
  w.site.posts[2].title = "Mine now";
  // The same person's: the site knows them, so there is nothing to be unsure of.
  const own = await go(w);
  assert.deepEqual(own.items.map((i) => [i.outcome.as, codes(i).includes("already_unsure")]), [["already", false], ["skipped", false], ["skipped", false], ["already", false]]);
  w.site.user = 2;
  const other = await go(w);
  assert.deepEqual(other.items.map((i) => [i.outcome.as, i.slug, codes(i).includes("already_unsure")]), [["created", "s1-2", true], ["created", "s2-2", false], ["created", "s3-2", false], ["already", "s4", false]]);

  // Two in the file for one here: which is a guess, and the run keeps saying so.
  const x = world(t, { text: blog([post(1, { title: "Kite" }), post(2, { title: "Kite" })]) });
  x.site.add({ slug: "kite-guide", title: "Kite", published_at: at(PAST) });
  assert.deepEqual(codes((await go(x)).items[0]), ["already_here", "already_unsure"]);
});

test("a post the owner deleted since stays deleted, and nothing leads to it", async (t) => {
  // Between its creation and its redirect, which comes a day later.
  for (const act of ["remove", "trash"]) {
    const w = world(t, { text: blog([post(1, { link: old(1) }), post(2, { body: `[a](${old(1)})` })]) });
    const end = await days(w, { ceiling: ROWS.published }, (n) => n === 1 && owner[act](w, "T1"));
    assert.equal(w.site.redirects.has("/2020/s1"), false, act);
    assert.equal(sent(w, "POST", "/posts").filter(([, , b]) => b.title === "T1").length, 1, act);
    const [one] = end.items;
    assert.deepEqual([one.outcome.as, one.outcome.code, one.outcome.status], act === "remove" ? ["skipped", "post_deleted", ""] : ["created", "", "trashed"]);
    assert.equal(codes(one).includes("redirect_no_target"), true);
    assert.deepEqual([end.counts.created, end.counts.skipped], act === "remove" ? [1, 1] : [2, 0]);
    // The post written after it does not name an address nobody is at.
    assert.equal(w.site.posts.find((p) => p.title === "T2").markdown, `[a](${old(1)})`, act);
  }
});

test("left out when the address is taken: not a post this import made, its answer lost, then renamed", async (t) => {
  for (const onTaken of ["skip", "suffix"]) {
    const w = world(t, { text: blog([post(1, { link: old(1) })]) });
    const choices = { onTaken };
    await new Promise((died) => {
      w.site.after = (_n, m, p) => (m === "POST" && p.endsWith("/posts") ? (died(), "hang") : undefined);
      void go(w, { choices }).catch(() => undefined);
    });
    closed(w);
    owner.rename(w, "T1", "renamed");
    const end = await reopen(w, { choices });
    assert.deepEqual([end.counts.created, end.counts.skipped, w.site.posts.length], [1, 0, 1], onTaken);
    assert.deepEqual([end.items[0].issues, w.site.redirects.get("/2020/s1")], [[], "/renamed"], onTaken);
  }
});

test("a post only the site failed on is sent once more by the next run", async (t) => {
  const w = world(t, { text: blog([1, 2, 3].map((n) => post(n, { terms: [["category", "x_y"]] })), { head: category(2, "x_y") }) });
  w.site.before = (_n, m, p, b) => {
    if (m === "POST" && b.title === "T1") return no(503, "bad_response");
    if (m === "POST" && p.endsWith("/tags")) return no(400, "input.invalid");
    return m === "POST" && b.title === "T3" ? no(401, "auth.unauthenticated") : undefined;
  };
  const run = await start(w);
  const paused = await settle(run);
  assert.deepEqual([paused.code, paused.counts.failed, paused.counts.left], ["signed_out", 1, 1]);
  closed(w);
  const end = await reopen(w);
  assert.deepEqual([end.counts.created, end.counts.failed], [3, 0]);
  assert.deepEqual(end.items[0].issues, []);
  // Still failing, it is failed, not tried for ever.
  const x = world(t, { text: blog([post(1), post(2)]) });
  x.site.before = (_n, m, _p, b) => (m === "POST" && b.title === "T1" ? no(503, "bad_response") : m === "POST" ? no(401, "auth.unauthenticated") : undefined);
  await settle(await start(x));
  closed(x);
  x.site.before = (_n, m, _p, b) => (m === "POST" && b.title === "T1" ? no(503, "bad_response") : undefined);
  assert.deepEqual((await reopen(x)).counts, { total: 2, created: 1, already: 0, skipped: 0, failed: 1, left: 0 });
});

test("nothing leads to a tag the site refused or no longer has", async (t) => {
  const head = category(2, "x_y") + category(3, "deep", "Deep", "x_y") + category(4, "good", "Good", "deep");
  const refuse = (slugs) => (_n, m, p, b) => (m === "POST" && p.endsWith("/tags") && slugs.includes(b.slug) ? no(400, "input.invalid") : undefined);
  const items = [post(1, { terms: [["category", "x_y"], ["category", "deep"], ["category", "good"]] })];
  const w = world(t, { text: blog(items, { head }) });
  const plan = await buildPlan(w.file, { convert, site: w.site.facts(), now: NOW });
  const [bad, deep, good] = plan.plan.tags.map((g) => g.slug);
  w.site.before = refuse([bad, deep]);
  const end = await go(w, { plan });
  assert.deepEqual([...w.site.redirects.values()].sort(), ["/feed.xml", `/tag/${good}`]);
  assert.deepEqual([...w.site.folders], [["/category/*", "/tag/*"]]);
  assert.ok(end.rest.issues.some((i) => i.code === "redirect_no_target" && i.what === `/tag/${deep}`));
  assert.equal(codes(end.items[0]).filter((c) => c === "tag_failed").length, 2);
  // None of the folder's tags is there: no rule for it.
  const x = world(t, { text: blog(items, { head }) });
  x.site.before = refuse([bad, deep, good]);
  const none = await go(x);
  assert.deepEqual([[...x.site.folders], [...x.site.redirects.values()]], [[], ["/feed.xml"]]);
  assert.ok(none.rest.issues.some((i) => i.code === "redirect_no_target" && i.what === "/tag/*"));
  // Renamed by the owner after its post: the old address leads to the new name.
  const y = world(t, { text: blog(items, { head }) });
  y.site.after = (_n, m, p) => void (m === "POST" && p.endsWith("/posts") && (y.site.tags.find((g) => g.slug === "deep").slug = "deeper"));
  await go(y);
  assert.equal(y.site.redirects.get("/category/x_y/deep"), "/tag/deeper");
});

test("a site whose clock is behind: the old address is led once the post is out, or it is told", async (t) => {
  for (const comes of [true, false]) {
    const w = world(t, { text: blog([post(1, { date: "2026-01-01 11:59:00", link: old(1) }), post(2), post(3)]) });
    w.site.before = (_n, m, p, b) => {
      if (m !== "POST" || !p.endsWith("/posts")) return undefined;
      if (b.status === "published" && b.title === "T1") return no(400, "post.published_in_future", { field: "published_at" });
      if (b.title === "T1") {
        w.site.add({ ...b });
        return { ok: true, value: { ...w.site.posts[0] } };
      }
      // The site's cron run gets to it while the others are sent.
      if (b.title === "T3" && comes) w.site.posts[0].status = "published";
      return undefined;
    };
    const end = await go(w);
    assert.equal(end.phase, "done");
    assert.equal(w.site.redirects.get("/2020/s1"), comes ? "/s1" : undefined);
    assert.deepEqual([end.items[0].outcome.status, codes(end.items[0])], comes ? ["published", []] : ["scheduled", ["redirect_not_yet"]]);
  }
});

test("a lock the browser refuses ends the run; it does not hang", async (t) => {
  const w = world(t);
  const end = await go(w, { locks: { request: () => Promise.reject(Object.assign(new Error("x"), { name: "SecurityError" })) } });
  assert.deepEqual([end.phase, end.code, w.site.asked.length], ["stopped", "lock_unavailable", 0]);
  const thrown = await go(w, { locks: { request: () => { throw new Error("x"); } } });
  assert.deepEqual([thrown.phase, thrown.code], ["stopped", "lock_unavailable"]);
});

test("there is always a way out: another file, another person, a state nobody can read", async (t) => {
  const half = async () => {
    const w = world(t, { text: blog([post(1), post(2)]) });
    const run = await start(w, { ceiling: 60 });
    assert.equal((await settle(run)).code, "day_ceiling");
    closed(w);
    return w;
  };
  const other = { file: fileOf(blog([post(8)])) };
  for (const [code, o, act] of [["other_file", other, () => undefined], ["other_user", {}, (w) => (w.site.user = 2)]]) {
    const w = await half();
    act(w);
    // A new import does not write over it by itself.
    assert.equal((await go(w, o)).code, code);
    const { store } = await openState();
    assert.deepEqual(await forget({ store, locks: w.locks }), { ok: true });
    assert.equal(w.locks.held, false);
    const end = await go(w, { ...o, ceiling: 1e6 });
    assert.equal(end.phase, "done", code);
  }
  // Not while a run is at it.
  const busy = await half();
  const run = await start(busy, { fresh: false, ceiling: 60 });
  await settle(run);
  const { store } = await openState();
  assert.deepEqual(await forget({ store, locks: busy.locks }), { ok: false, code: "busy" });
  assert.deepEqual(await forget({ store, locks: null }), { ok: false, code: "lock_unavailable" });
  run.cancel();
  // An older shape, item by item: as if there were none, and a new import starts.
  for (const spoil of [
    (items) => items.forEach((i) => { delete i.redirects; delete i.issues; }),
    (items) => (items[0].range = null),
    (items) => (items[1].led = "0"),
    (_items, main) => delete main.get("head").floor,
    (_items, main) => (main.get("rest").skipped = {}),
    (_items, main) => main.set("tags", [1]),
    (_items, main) => main.set("rows", 5),
  ]) {
    const w = await half();
    const stores = w.idb.dbs.get("plumblog-import").stores;
    const rowsOnly = spoil.toString().includes('"rows"');
    spoil([...stores.get("items").values()], stores.get("run"));
    const now = await go(w, { fresh: false, ceiling: 1e6 });
    assert.deepEqual([now.phase, now.code], rowsOnly ? ["done", null] : ["stopped", "nothing_saved"], spoil.toString());
    const end = await go(w, { ceiling: 1e6 });
    assert.deepEqual([end.phase, w.site.posts.length, twice(w.site)], ["done", 2, []], spoil.toString());
  }
});

test("a clock set back or forward does not give a spent day again, nor block for years", async (t) => {
  const spend = async () => {
    const w = world(t, { text: blog([1, 2, 3, 4, 5, 6, 7, 8].map((n) => post(n))) });
    const run = await start(w, { ceiling: 100 });
    assert.equal((await settle(run)).code, "day_ceiling");
    return { w, run, made: w.site.posts.length };
  };
  const on = async (run) => {
    run.resume();
    return settle(run);
  };
  const { w, run, made } = await spend();
  for (const days of [-3, 3, -1, 1, -400, 400]) {
    w.clock.at += days * DAY;
    const p = await on(run);
    assert.deepEqual([p.code, p.until, w.site.posts.length], ["day_ceiling", (Math.floor(w.clock.at / DAY) + 1) * DAY, made], String(days));
  }
  w.clock.at += DAY;
  await on(run);
  assert.ok(w.site.posts.length > made);
  run.cancel();

  // It was years ahead, and is put right: a day's wait at most, also after a restart.
  const x = await spend();
  x.w.clock.at -= 2000 * DAY;
  assert.equal((await on(x.run)).code, "day_ceiling");
  closed(x.w);
  x.w.clock.at += DAY;
  const again = await start(x.w, { fresh: false, ceiling: 100 });
  await settle(again);
  assert.ok(x.w.site.posts.length > x.made);
  again.cancel();
});

test("a clock set back to a day that has rows left does not give them", async (t) => {
  const w = world(t, { text: blog([1, 2, 3, 4, 5, 6, 7, 8].map((n) => post(n))), now: NOW - DAY });
  const run = await start(w, { ceiling: 200 });
  let once = false;
  run.onChange((p) => p.counts.created === 1 && !once && (once = true) && run.pause());
  assert.equal((await settle(run)).code, "asked");
  w.clock.at += DAY;
  run.resume();
  assert.equal((await settle(run)).code, "day_ceiling");
  const made = w.site.posts.length;
  assert.ok(made > 1 && made < 8, String(made));
  w.clock.at -= DAY;
  run.resume();
  assert.equal((await settle(run)).code, "day_ceiling");
  assert.equal(w.site.posts.length, made);
  run.cancel();
});

test("a limit is over when the site says, whatever this clock shows, and a timer never hammers", async (t) => {
  assert.equal(judge({ code: "store.daily_limit", status: 503, resets_at: NOW + 5, retry_after: "99999999" }, NOW).stop.until, NOW + 5);
  for (const code of ["store.daily_limit", "api.daily_write_limit"])
    for (const off of [-3 * DAY, 3_600_000, 3 * DAY]) {
      const w = world(t, { text: blog([post(1)]) });
      w.site.before = (_n, m) => (m === "POST" ? { ok: false, error: { code, status: 503, resets_at: NOW - off, retry_after: "7200" } } : undefined);
      const run = await start(w);
      assert.equal((await settle(run)).until, NOW + 7_200_000, `${code} ${off}`);
      run.cancel();
    }

  // An answer that does not say how long: never at once, and later each time.
  const w = world(t, { text: blog([1, 2].map((n) => post(n))) });
  let limit = true;
  w.site.before = (_n, m) => (m === "POST" && limit ? { ok: false, error: { code: "media.daily_quota", status: 429, resets_at: NOW - DAY } } : undefined);
  const run = await start(w);
  const waits = [];
  const wait = async () => {
    const { until } = await settle(run);
    waits.push((until - w.clock.at) / 60_000);
    w.clock.at = until;
    run.resume(until);
  };
  for (let i = 0; i < 8; i++) await wait();
  assert.deepEqual(waits, [1, 2, 4, 8, 16, 32, 60, 60]);
  // Once a write went through it starts from the beginning.
  limit = false;
  w.site.after = (_n, m, p) => void (m === "POST" && p.endsWith("/posts") && w.site.posts.length === 1 && (limit = true));
  await wait();
  assert.deepEqual(waits.slice(8), [1]);
  run.cancel();
});

test("a timer may resume at `until`, early, late or twice, and never undoes a person's pause", async (t) => {
  const w = world(t, { text: blog([1, 2, 3, 4, 5, 6].map((n) => post(n))) });
  const run = await start(w, { ceiling: 100 });
  const first = await settle(run);
  // A little early: it waits on for the same time.
  w.clock.at = first.until - 3;
  run.resume(first.until);
  assert.deepEqual([(await settle(run)).until, w.site.posts.length], [first.until, 2]);
  w.clock.at = first.until;
  run.resume(first.until);
  run.resume(first.until);
  run.resume();
  const second = await settle(run);
  assert.deepEqual([second.code, second.until, w.site.posts.length], ["day_ceiling", first.until + DAY, 4]);
  // The first day's timer once more, and one after a pause by hand.
  run.resume(first.until);
  assert.equal(run.progress().phase, "paused");
  run.pause();
  assert.deepEqual([run.progress().phase, run.progress().code, run.progress().until], ["paused", "asked", null]);
  w.clock.at = second.until;
  run.resume(second.until);
  assert.deepEqual([run.progress().code, w.site.posts.length], ["asked", 4]);
  run.resume();
  assert.deepEqual([(await settle(run)).phase, w.site.posts.length, twice(w.site)], ["done", 6, []]);
  run.resume(second.until);
  assert.equal(run.progress().phase, "done");
});
