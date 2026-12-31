// A browser, a site and a run of the import between them, for the tests of web/admin/src/import/run.ts.
import assert from "node:assert/strict";
import { buildPlan } from "../../web/admin/src/import/plan.ts";
import { startRun } from "../../web/admin/src/import/run.ts";
import { openState } from "../../web/admin/src/import/state.ts";
import { AHEAD, OLD, blog, category, convert, post, tag } from "./import-blog.mjs";
import { fileOf, useDom } from "./import-help.mjs";
import { fakeIdb, fakeLocks } from "./import-idb.mjs";
import { fakeClock, fakeSite } from "./import-site.mjs";

export const NOW = Date.UTC(2026, 0, 1, 12);
export const DAY = 86_400_000;
export const paper = [["category", "fold"], ["post_tag", "paper"]];
export const HEAD = category(2, "craft") + category(3, "fold", "Fold", "craft") + tag(5, "paper", "Paper");
export const ITEMS = [
  post(1, { title: "Secret title", body: "Private words", link: `${OLD}/2020/01/s1/`, terms: paper, excerpt: "Hidden excerpt" }),
  post(2, { type: "page" }),
  post(3, { status: "draft", terms: [["post_tag", "paper"]] }),
  post(4, { status: "future", date: AHEAD }),
  post(5, { status: "private", title: "Diary" }),
  post(6, { slug: "tag", body: `see [one](${OLD}/2020/01/s1/)` }),
  post(7, { status: "trash" }),
];
export const TEXT = blog(ITEMS, { head: HEAD });

/** A browser with one export, a site, and nothing imported yet. */
export function world(t, { text = TEXT, now = NOW } = {}) {
  useDom(t);
  const clock = fakeClock(now);
  const w = { clock, site: fakeSite({ clock }), idb: fakeIdb(), locks: fakeLocks(), file: fileOf(text), runs: [] };
  globalThis.indexedDB = w.idb;
  t.mock.method(console, "error", () => undefined);
  t.mock.method(console, "warn", () => undefined);
  t.after(() => delete globalThis.indexedDB);
  return w;
}
export async function start(w, { fresh = true, file = w.file, convertWith = convert, choices, plan, ...rest } = {}) {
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
export async function settle(run) {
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
export const go = async (w, o) => settle(await start(w, o));
/** The tab went away: nothing of its run goes on, and its lock is free. */
export const closed = (w) => {
  w.site.before = w.site.after = null;
  w.idb.dieAt = null;
  w.locks.drop();
};
/** Opened again: goes on with what is saved, or starts over when nothing is. */
export async function reopen(w, o) {
  const end = await go(w, { fresh: false, ...o });
  return end.code === "nothing_saved" ? go(w, o) : end;
}
export const shown = (site) => ({
  posts: site.posts
    .map((p) => [p.client_id, p.kind, p.slug, p.status, p.published_at, p.markdown, p.tags.map((id) => site.tags.find((t) => t.id === id)?.slug)])
    .sort((a, b) => String(a[0]).localeCompare(String(b[0]))),
  tags: site.tags.map((t) => [t.slug, t.name]).sort(),
  redirects: [...site.redirects].sort(),
  folders: [...site.folders].sort(),
});
export const twice = (site) => site.made.filter((m, i) => site.made.indexOf(m) !== i);
export const states = (w) => JSON.stringify([...w.idb.dbs].map(([n, d]) => [n, d.version, [...d.stores].map(([s, m]) => [s, [...m]])]));

/** The run nothing interrupts, which every other must equal. */
export async function whole(t, o) {
  const w = world(t, o);
  const end = await go(w);
  assert.equal(end.phase, "done", JSON.stringify(end));
  return { w, end, shown: shown(w.site), requests: w.site.asked.length, saves: w.idb.landed };
}

/** What an owner does in the admin while an import is under way, as the site carries it out. */
export const owner = {
  redirect(w, from, to) {
    if (w.site.posts.some((p) => p.status === "published" && `/${p.slug}` === from)) return false;
    return !!w.site.redirects.set(from, to);
  },
  rename(w, title, slug) {
    const p = w.site.posts.find((x) => x.title === title);
    if (!p) return false;
    for (const [from, to] of w.site.redirects) if (to === `/${p.slug}`) w.site.redirects.set(from, `/${slug}`);
    if (p.status === "published") w.site.redirects.set(`/${p.slug}`, `/${slug}`);
    p.slug = slug;
    return true;
  },
  trash(w, title) {
    const p = w.site.posts.find((x) => x.title === title);
    if (p) p.status = "trashed";
    return !!p;
  },
  /** For good. */
  remove(w, title) {
    const p = w.site.posts.find((x) => x.title === title);
    if (!p) return false;
    w.site.posts.splice(w.site.posts.indexOf(p), 1);
    for (const [from, to] of w.site.redirects) if (to === `/${p.slug}`) w.site.redirects.delete(from);
    return true;
  },
};
