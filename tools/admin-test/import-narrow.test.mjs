// Choosing less of a WordPress import (`narrow`, web/admin/src/import/plan.ts) and what the screen
// needs from a run's end: nothing that is kept may lead to something that was left out.
import assert from "node:assert/strict";
import { test } from "node:test";
import { buildPlan } from "../../web/admin/src/import/plan.ts";
import { OLD, blog, category, convert, post } from "./import-blog.mjs";
import { fileOf, useDom } from "./import-help.mjs";
import { NOW, TEXT, closed, go, reopen, shown, start, settle, states, world } from "./import-world.mjs";

const SITE = { lang: "en", plan: "free", posts: [], tags: [], redirects: [], folders: [], webhooks: 1 };
const ALL = { drafts: true, pages: true, redirects: true };
const issue = (list, code) => list.find((i) => i.code === code);
const LINKS = [
  post(1, { body: `[a](${OLD}/s2/) [b](${OLD}/s3/) [c](${OLD}/?p=2) [d](${OLD}/s4/)`, terms: [["category", "kept"]] }),
  post(2, { type: "page", terms: [["category", "paged"]] }),
  post(3, { status: "draft", terms: [["category", "sketch"]] }),
  post(4),
];
const HEAD = category(2, "kept") + category(3, "paged") + category(4, "sketch");
const built = async (text, site = {}) => {
  const got = await buildPlan(fileOf(text), { convert, now: NOW, site: { ...SITE, ...site } });
  assert.ok(got.ok, JSON.stringify(got));
  return got;
};

test("everything kept is the dry run itself, asked as often as you like", async (t) => {
  useDom(t);
  const got = await built(blog(LINKS, { head: HEAD }));
  const before = structuredClone(got.plan);
  got.narrow({ drafts: false, pages: false, redirects: false });
  assert.deepEqual(got.narrow(ALL), before);
  assert.deepEqual(got.plan, before);
});

test("a page or draft left out takes its address, tag, redirect and the links to it along", async (t) => {
  useDom(t);
  const got = await built(blog(LINKS, { head: HEAD }));
  const all = got.plan;
  assert.equal(issue(all.items[0].issues, "link_skipped"), undefined);
  assert.equal(issue(all.items[0].issues, "link_draft").count, 1);
  const less = got.narrow({ drafts: false, pages: false, redirects: true });
  assert.deepEqual(less.items.map((i) => i.slug), ["s1", "s4"]);
  // By address twice and by number once; the link to the post that stays is fine.
  assert.equal(issue(less.items[0].issues, "link_skipped").count, 3);
  assert.equal(issue(less.items[0].issues, "link_draft"), undefined);
  assert.equal(issue(less.issues, "link_skipped").count, 3);
  assert.deepEqual(less.tags.map((x) => x.slug), ["kept"]);
  assert.deepEqual([less.counts.posts, less.counts.pages, less.counts.draft, less.counts.published], [2, 0, 0, 2]);
  assert.ok(less.rows.total < all.rows.total);
  assert.equal(less.events.webhook, 2);
  const to = [...less.redirects, ...less.items.flatMap((i) => i.redirects)].map((r) => r.to);
  for (const slug of ["s2", "s3", "paged", "sketch"]) assert.ok(!to.some((x) => x.endsWith(`/${slug}`)), `${slug}: ${to}`);
});

test("no redirects: none is made and none is said to be missing", async (t) => {
  useDom(t);
  const got = await built(blog([post(1, { link: `${OLD}/2020/01/s1/` }), post(2, { link: "https://elsewhere.example/x" })]));
  assert.ok(got.plan.items[0].redirects.length && issue(got.plan.issues, "link_elsewhere"));
  const none = got.narrow({ ...ALL, redirects: false });
  assert.deepEqual([none.redirects, none.items.flatMap((i) => i.redirects), none.rows.redirects], [[], [], 0]);
  assert.equal(issue(none.issues, "link_elsewhere"), undefined);
});

test("a page or draft the blog has already stays in, so links to it are right", async (t) => {
  useDom(t);
  const site = { posts: [{ id: 9, slug: "s2", kind: "page", status: "published", title: "T2", published_at: Date.parse("2020-01-31T09:05:00Z") }] };
  const less = (await built(blog(LINKS, { head: HEAD }), site)).narrow({ drafts: false, pages: false, redirects: true });
  assert.deepEqual(less.items.map((i) => [i.slug, i.already]), [["s1", null], ["s2", 9], ["s4", null]]);
  assert.equal(issue(less.items[0].issues, "link_skipped").count, 1);
});

test("the run sends only what was kept, and writes no link or redirect to the rest", async (t) => {
  const w = world(t, { text: blog(LINKS, { head: HEAD }) });
  const got = await built(blog(LINKS, { head: HEAD }));
  const end = await go(w, { plan: { ok: true, plan: got.narrow({ drafts: false, pages: false, redirects: true }) } });
  assert.equal(end.phase, "done");
  assert.deepEqual(w.site.posts.map((p) => p.slug), ["s1", "s4"]);
  assert.equal(w.site.posts[0].markdown, `[a](${OLD}/s2/) [b](${OLD}/s3/) [c](${OLD}/?p=2) [d](/s4)`);
  const leads = [...w.site.redirects.values()];
  assert.ok(!leads.some((to) => /s2|s3|paged|sketch/.test(to)), String(leads));
});

test("the plan names the old site's language", async (t) => {
  useDom(t);
  assert.equal((await built(blog([post(1)]))).plan.language, "");
  assert.equal((await built(blog([post(1)]).replace("<title>T</title>", "<title>T</title><language>vi</language>"))).plan.language, "vi");
});

test("the end has every title, after a closed tab too, and the browser never kept one", async (t) => {
  const w = world(t);
  const run = await start(w);
  await new Promise((met) => run.onChange((p) => p.counts.created === 2 && met()));
  assert.ok(!states(w).includes("Secret title"));
  closed(w);
  const end = await reopen(w);
  assert.equal(end.phase, "done");
  assert.deepEqual([end.titles.get(0), end.titles.get(4), end.titles.get(6)], ["Secret title", "Diary", "T7"]);
  assert.equal(shown(w.site).posts.length, 6);
  const other = await settle(await start(w, { fresh: false }));
  assert.deepEqual([other.phase, other.code, other.titles.size], ["stopped", "nothing_saved", 0]);
});
