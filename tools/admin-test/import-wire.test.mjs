// The small rules of a run, each on its own: what counts against a day, what a pause in an odd place
// does, what an answer means, which file is which (web/admin/src/import/{wire,answers,source,steps}.ts).
import assert from "node:assert/strict";
import { test } from "node:test";
import { judge, nextDay } from "../../web/admin/src/import/answers.ts";
import { buildPlan, ROWS } from "../../web/admin/src/import/plan.ts";
import { fingerprint } from "../../web/admin/src/import/source.ts";
import { OLD, blog, convert, post } from "./import-blog.mjs";
import { fileOf } from "./import-help.mjs";
import { DAY, NOW, closed, go, owner, reopen, settle, start, world } from "./import-world.mjs";

const no = (status, code, extra = {}) => ({ ok: false, error: { code, status, ...extra } });
const isPost = (m, p) => m === "POST" && p.endsWith("/posts");
const saved = (w, name) => w.idb.dbs.get("plumblog-import").stores.get(name);
const used = (w) => saved(w, "run").get("rows").days.map((d) => d.used);

test("a request sent again counts again; one that found nothing to do gives its rows back", async (t) => {
  const w = world(t, { text: blog([post(1)]) });
  let first = true;
  w.site.after = (_n, m, p) => (isPost(m, p) && first ? ((first = false), no(500, "internal")) : undefined);
  await go(w);
  assert.deepEqual(used(w), [2 * ROWS.published + ROWS.redirect]);
  // The redirect is there already, to the same place: nothing is sent, nothing listed.
  const x = world(t, { text: blog([post(1, { link: `${OLD}/2020/s1/` }), post(2)]) });
  const plan = await buildPlan(x.file, { convert, site: x.site.facts(), now: NOW });
  x.site.redirects.set("/2020/s1", "/s1");
  const end = await go(x, { plan });
  assert.deepEqual(x.site.asked.filter(([m]) => m === "PUT").map(([, , b]) => b.from), ["/feed"]);
  assert.deepEqual(end.items[0].issues, []);
  assert.deepEqual(used(x), [2 * ROWS.published + ROWS.redirect]);
});

test("a wait that goes past midnight counts on the new day", async (t) => {
  const w = world(t, { text: blog([post(1)]), now: Date.UTC(2026, 0, 1, 23, 59, 50) });
  let first = true;
  w.site.before = (_n, m, p) => (isPost(m, p) && first ? ((first = false), no(429, "api.rate_limited", { retry_after: "30" })) : undefined);
  await go(w);
  assert.deepEqual(used(w), [ROWS.published, ROWS.published + ROWS.redirect]);
  // Without a wait: the look before the post is what passes it.
  const x = world(t, { text: blog([post(1)]), now: Date.UTC(2026, 0, 1, 23, 59, 59) });
  let looks = 0;
  x.site.after = (_n, m, p) => void (m === "GET" && p.startsWith("/api/v1/redirects?limit=1&") && ++looks === 2 && (x.clock.at += 2000));
  await go(x);
  assert.deepEqual(used(x), [ROWS.published, ROWS.published + ROWS.redirect]);
});

test("a request larger than the whole ceiling has a day of its own", async (t) => {
  const w = world(t, { text: blog([post(1), post(2)]) });
  const run = await start(w, { ceiling: 5 });
  const made = [];
  for (let p = await settle(run); p.phase === "paused"; p = await settle(run)) {
    made.push(w.site.made.length);
    assert.ok(made.length < 9);
    w.clock.at = p.until;
    run.resume();
  }
  assert.deepEqual([made, w.site.made.length], [[1, 2], 3]);
});

test("a pause, a cancel, a lost lock or another person while the rows are being counted: nothing is sent", async (t) => {
  const tagged = { terms: [["post_tag", "paper"]] };
  // With a tag, which is made without a look at what is there, and without one.
  for (const [what, terms] of ["pause", "cancel", "steal"].flatMap((x) => [[x, {}], [x, tagged]])) {
    const w = world(t, { text: blog([post(1, terms)]) });
    let run;
    w.idb.refuse = (_op, key) => void (key === "rows" && (what === "steal" ? w.locks.steal() : run[what]()));
    run = await start(w);
    const end = await settle(run);
    assert.equal(end.phase, { pause: "paused", cancel: "cancelled", steal: "stopped" }[what]);
    assert.equal(w.site.asked.some(([m]) => m === "POST"), false, what);
    run.cancel();
  }
  // Another person signs in during the wait for the next day: asked first, not found out by a post.
  const w = world(t, { text: blog([post(1), post(2, tagged)]) });
  const run = await start(w, { ceiling: ROWS.published });
  const p = await settle(run);
  w.site.user = 2;
  w.clock.at = p.until;
  run.resume();
  assert.equal((await settle(run)).code, "other_user");
  assert.deepEqual([w.site.posts.length, w.site.tags.length], [1, 0]);
});

test("a pause during the look before a write: the look is made again", async (t) => {
  // It asks twice, once for each spelling of the address.
  for (const at of [1, 2]) {
    const w = world(t, { text: blog([post(1, { link: `${OLD}/2020/s1/` })]) });
    let run;
    let n = 0;
    w.site.after = (_n, m, p) => void (m === "GET" && p.startsWith("/api/v1/redirects?limit=1&") && ++n === at && run.pause());
    run = await start(w);
    assert.equal((await settle(run)).code, "asked");
    assert.equal(w.site.posts.length, 0);
    w.site.redirects.set("/s1", "/sale");
    run.resume();
    await settle(run);
    assert.deepEqual([w.site.redirects.get("/s1"), w.site.posts[0].slug], ["/sale", "s1-2"], String(at));
  }
});

test("a person's pause is theirs to end, whatever else happens at that moment", async (t) => {
  // The request on its way ends in a wait for tomorrow: a timer must not go on then.
  const w = world(t, { text: blog([post(1)]) });
  let run;
  w.site.before = (_n, m) => (m === "POST" ? (run.pause(), no(429, "bad_response")) : undefined);
  run = await start(w);
  const p = await settle(run);
  assert.deepEqual([p.code, p.until], ["asked", null]);
  w.site.before = null;
  run.resume();
  assert.equal((await settle(run)).phase, "done");
  // And in a short wait that has a time of its own.
  const x = world(t, { text: blog([post(1)]) });
  x.site.before = (_n, m) => (m === "POST" ? no(429, "api.rate_limited", { retry_after: "9" }) : undefined);
  const sleep = async () => {
    held.pause();
    held.resume(held.progress().until);
    return true;
  };
  const held = await start(x, { sleep });
  assert.equal((await settle(held)).code, "asked");
  held.cancel();
});

test("a post its owner moved to its old address needs no redirect", async (t) => {
  const w = world(t, { text: blog([post(1, { link: `${OLD}/old-name/` })]) });
  const run = await start(w, { ceiling: ROWS.published });
  const p = await settle(run);
  owner.rename(w, "T1", "old-name");
  w.clock.at = p.until;
  run.resume();
  const end = await settle(run);
  assert.deepEqual([end.phase, end.items[0].issues, w.site.redirects.has("/old-name")], ["done", [], false]);
});

test("what an answer means", () => {
  const kind = (status, code) => {
    const v = judge({ status, code, message: "" }, NOW);
    return [v.kind, v.stop?.code, v.stop?.until ?? null];
  };
  // Whatever it is called.
  assert.deepEqual(kind(401, "bad_response"), ["stop", "signed_out", null]);
  assert.deepEqual(kind(401, "auth.session_gone"), ["stop", "signed_out", null]);
  // A page in place of the answer: sent again when it calls itself fine, refused when it does not.
  assert.deepEqual(kind(200, "bad_response"), ["retry", "server_error", null]);
  assert.deepEqual(kind(302, "bad_response"), ["retry", "server_error", null]);
  for (const status of [400, 403, 404, 413]) assert.equal(kind(status, "bad_response")[0], "refused", String(status));
  assert.deepEqual(kind(429, "bad_response"), ["stop", "daily_requests", nextDay(NOW)]);
  assert.equal(nextDay(NOW), (Math.floor(NOW / DAY) + 1) * DAY);
});

test("files of one size are told apart by their start and by their end", async (t) => {
  const long = (a, b) => fileOf(`${a}${"x".repeat(2_500_000)}${b}`);
  const hashes = await Promise.all([long("a", "a"), long("b", "a"), long("a", "b")].map(fingerprint));
  assert.equal(new Set(hashes.map((h) => h.size)).size, 1);
  assert.equal(new Set(hashes.map((h) => h.hash)).size, 3);

  const w = world(t, { text: blog([post(1, { body: "one" }), post(2)]) });
  await settle(await start(w, { ceiling: ROWS.published }));
  closed(w);
  const twin = blog([post(1, { body: "two" }), post(2)]);
  const end = await go(w, { fresh: false, file: fileOf(twin) });
  assert.deepEqual([end.code, w.site.posts.length], ["other_file", 1]);
});

test("a picture that is in the old blog's trash is not offered", async (t) => {
  const file = (id, status) => post(id, { type: "attachment", status, extra: `<wp:attachment_url>${OLD}/${id}.jpg</wp:attachment_url>` });
  const w = world(t, { text: blog([post(1), file(8, "inherit"), file(9, "trash")]) });
  const seen = [];
  await go(w, { pictures: async ({ markdown, attachment }) => (seen.push(attachment(8)?.url, attachment(9)), { ok: true, markdown, coverId: null, issues: [] }) });
  assert.deepEqual(seen, [`${OLD}/8.jpg`, undefined]);
});

test("a text is left out only when it is too large once its pictures are in", async (t) => {
  for (const [text, code] of [["x".repeat(160 * 1024), ""], ["x".repeat(160 * 1024 + 1), "body_too_large"], ["\x01".repeat(100 * 1024), "body_too_large"]]) {
    const w = world(t, { text: blog([post(1), post(2)]) });
    const end = await go(w, { pictures: async ({ item, markdown }) => ({ ok: true, markdown: item.id === 1 ? text : markdown, coverId: null, issues: [] }) });
    assert.deepEqual(end.items.map((i) => i.outcome.code), [code, ""], `${text.length} ${code}`);
  }
});

test("an address that is always taken ends the item, not the run", async (t) => {
  const w = world(t, { text: blog([post(1), post(2)]) });
  w.site.before = (_n, m, p, b) => (isPost(m, p) && b.title === "T1" ? no(409, "store.conflict", { field: "slug" }) : undefined);
  const end = await go(w);
  assert.deepEqual(end.items.map((i) => [i.outcome.as, i.outcome.code]), [["failed", "slug_taken"], ["created", ""]]);
  assert.equal(w.site.asked.filter(([m, p, b]) => isPost(m, p) && b.title === "T1").length, 20);
});

test("what the dry run called a draft stays one", async (t) => {
  const w = world(t, { text: blog([post(1), post(2)]) });
  await settle(await start(w, { ceiling: ROWS.published }));
  closed(w);
  saved(w, "items").get(1).planned = "draft";
  await reopen(w);
  assert.deepEqual(w.site.posts.map((p) => [p.status, p.published_at === null]), [["published", false], ["draft", true]]);
});
