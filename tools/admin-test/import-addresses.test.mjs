// Old and new addresses in the dry run: what the site has already and must not lose, which posts are
// here, where links and redirects lead (web/admin/src/import/{addresses,leads,plan}.ts).
import assert from "node:assert/strict";
import { test } from "node:test";
import { standing, tooLarge, plain } from "../../web/admin/src/import/fields.ts";
import { address, oldSite } from "../../web/admin/src/import/addresses.ts";
import { Links } from "../../web/admin/src/import/leads.ts";
import { breather, buildPlan } from "../../web/admin/src/import/plan.ts";
import { OLD, PAST, AHEAD, at, blog, category, convert, post, tag } from "./import-blog.mjs";
import { fileOf, it, useDom } from "./import-help.mjs";

const NOW = Date.UTC(2026, 0, 1);
const SITE = { lang: "en", plan: "free", posts: [], tags: [], redirects: [], folders: [], webhooks: 0 };
const here = (id, slug, o = {}) => ({ id, slug, kind: "post", status: "published", title: `Here ${id}`, published_at: 1, ...o });
const plan = async (text, { site = {}, ...opts } = {}) => {
  const got = await buildPlan(fileOf(text), { convert, now: NOW, ...opts, site: { ...SITE, ...site } });
  assert.ok(got.ok, JSON.stringify(got));
  return got.plan;
};
const codes = (item) => item.issues.map((i) => i.code);
const issue = (list, code) => list.find((i) => i.code === code);
const all = (p) => [...p.items.flatMap((i) => i.redirects), ...p.redirects].map((r) => `${r.from} ${r.to}`);

test("an address the owner redirects is taken: nothing planned makes the site drop that redirect", async (t) => {
  useDom(t);
  const text = blog([post(1, { slug: "promo", link: `${OLD}/promo/` }), post(2, { slug: "g\u1ea5p" }), post(3, { slug: "deal", status: "draft" })]);
  const site = { redirects: [{ from: "/promo", to: "/sale" }, { from: "/en/g%E1%BA%A5p", to: "/sale" }, { from: "/deal", to: "/x" }, { from: "/vi/s9", to: "/x" }] };
  const got = await plan(text, { site });
  assert.deepEqual(got.items.map((i) => [i.slug, ...codes(i).filter((c) => c.startsWith("slug"))]), [["promo-2", "slug_redirect"], ["gap-2", "slug_redirect"], ["deal-2", "slug_redirect"]]);
  assert.deepEqual(got.items[0].redirects, []);
  const skip = await plan(text, { site, choices: { onTaken: "skip" } });
  assert.deepEqual([skip.items.length, skip.skipped.map((s) => s.code)], [0, ["slug_taken", "slug_taken", "slug_taken"]]);

  // The site drops a row at the target of a new one, too, in either spelling.
  const head = category(2, "craft") + category(3, "fold", "Fold", "craft");
  for (const from of ["/tag/fold", "/en/tag/fold"]) {
    const led = await plan(blog([post(1, { terms: [["category", "fold"]] })], { head }), { site: { redirects: [{ from, to: "/series/fold" }, { from: "/feed.xml", to: "/news.xml" }] } });
    assert.ok(!all(led).some((r) => / \/(tag\/fold|feed\.xml)$/.test(r)), JSON.stringify(all(led)));
    assert.equal(issue(led.issues, "redirect_exists").count, 1);
    assert.equal(led.issues.filter((i) => i.code === "redirect_exists").length, 2);
  }
});

test("only this blog's links are its own: not another blog of the same network", async (t) => {
  useDom(t);
  const of = (o, items) => new Links(oldSite({ blogUrl: o.url, link: o.link ?? o.url, siteUrl: o.site }), items, { ids: new Set(), paths: new Map() });
  const sub = { url: "https://blog.net.example", site: "https://net.example" };
  const a = of(sub, [{ id: 1, link: `${sub.url}/about/`, slug: "about", status: "published" }]);
  assert.deepEqual(a.to(`${sub.url}/about/`), { url: "/about", id: 1 });
  assert.equal(a.to("https://net.example/about/"), null);
  const dir = { url: "https://net.example/two", site: "https://net.example" };
  const b = of(dir, [{ id: 5, link: `${dir.url}/a/`, slug: "a", status: "published" }]);
  assert.deepEqual([b.to("https://net.example/two/?p=5"), b.to("https://net.example/two/a/")], [{ url: "/a", id: 5 }, { url: "/a", id: 5 }]);
  for (const url of ["https://net.example/one/?p=5", "https://net.example/?p=5", "https://net.example/twofold/", "https://net.example/a/"]) assert.equal(b.to(url), null, url);
  // The network's first blog has the others below it: there `?p=` counts at its own root only.
  const root = of({ url: "https://net.example", site: "https://net.example" }, [{ id: 5, link: "https://net.example/a/", slug: "a", status: "published" }]);
  assert.deepEqual([root.to("https://net.example/one/?p=5"), root.to("https://net.example/?p=5"), root.to("https://net.example/index.php?p=5")], ["link_page", { url: "/a", id: 5 }, { url: "/a", id: 5 }]);
  assert.deepEqual(oldSite({ blogUrl: "", link: "", siteUrl: OLD }).read(`${OLD}/a/`), { path: "/a", id: 0, hash: "" });
  const got = await plan(blog([post(1, { link: `${sub.site}/about/` })], sub));
  assert.deepEqual([codes(got.items[0]), got.items[0].redirects], [["link_elsewhere"], []]);
});

test("two posts at one old address: its links and its redirect go to the one readers can open", async (t) => {
  useDom(t);
  const links = (items) => new Links(oldSite({ blogUrl: OLD, link: "", siteUrl: "" }), items, { ids: new Set(), paths: new Map() });
  const page = { id: 1, link: `${OLD}/about/`, slug: "about", status: "published" };
  const twin = { id: 2, link: `${OLD}/about/`, slug: "about-2", status: "published" };
  for (const items of [[page, twin], [twin, page], [page, { ...twin, status: "draft" }], [{ ...twin, status: "draft" }, page]]) assert.equal(links(items).to(`${OLD}/about/`).url, "/about");
  assert.equal(links([{ ...page, status: "draft" }, twin]).to(`${OLD}/about/`).url, "/about-2");
  assert.equal(links([{ ...page, status: "draft" }, { ...twin, status: "scheduled" }]).to(`${OLD}/about/`).url, "/about-2");
  // One of them is left out later: the other keeps the address.
  const l = links([page, twin]);
  l.put({ ...page, slug: null });
  assert.equal(l.to(`${OLD}/about/`).url, "/about-2");
  assert.equal(l.to(`${OLD}/?p=1`), "link_page");

  const old = `${OLD}/2020/about/`;
  const got = await plan(blog([post(1, { slug: "about", status: "private", link: old }), post(2, { slug: "about", link: old }), post(3, { slug: "about", link: old }), post(4, { body: `[x](${old})` })]));
  assert.deepEqual(got.items.map((i) => [i.slug, i.redirects.map((r) => r.to)]), [["about-3", []], ["about", ["/about"]], ["about-2", []], ["s4", []]]);
  assert.ok(codes(got.items[2]).includes("redirect_duplicate"));
  assert.deepEqual(codes(got.items[3]), []);
});

test("a post here under another address is not made again", async (t) => {
  useDom(t);
  const same = (id, slug, o) => here(id, slug, { title: "Kite", published_at: at(PAST), ...o });
  const kite = (id, slug = "kite") => post(id, { title: "Kite", slug });
  const got = async (items, posts) => (await plan(blog(items), { site: { posts } })).items.map((i) => [i.slug, i.already]);
  assert.deepEqual(await got([kite(1)], [same(9, "kite-guide")]), [["kite-guide", 9]]);
  // Its own address first, whichever comes first in the file; each post of the site once.
  assert.deepEqual(await got([kite(1), kite(2, "wind")], [same(8, "wind"), same(9, "kite-guide")]), [["kite-guide", 9], ["wind", 8]]);
  assert.deepEqual(await got([kite(1), kite(2)], [same(9, "kite-guide")]), [["kite-guide", 9], ["kite", null]]);
  assert.deepEqual(await got([kite(1)], [same(9, "kite-guide", { kind: "page" })]), [["kite", null]]);
  assert.deepEqual(await got([kite(1), kite(2), kite(3, "kite-2")], [same(9, "kite-2")]), [["kite", null], ["kite-3", null], ["kite-2", 9]]);
  // More twins in the file than here: which one it is cannot be told, and that is said.
  const twins = await plan(blog([kite(1), kite(2)]), { site: { posts: [same(9, "kite-guide")] } });
  assert.ok(codes(twins.items[0]).includes("already_unsure"));

  // Without a date it is made, and what it may be a double of is said; not when that post is another item's.
  const sketch = post(3, { title: "Kite", slug: "kite", status: "draft" });
  const doubt = async (items, posts) => codes((await plan(blog(items), { site: { posts } })).items.at(-1)).includes("already_unsure");
  const none = { status: "draft", published_at: null };
  assert.deepEqual([await doubt([sketch], [same(9, "kite", none)]), await doubt([sketch], [same(9, "kite-2", none)]), await doubt([sketch], [same(9, "kite-guide", none)]), await doubt([sketch], [same(9, "kite", { ...none, kind: "page" })])], [true, true, false, false]);
  assert.equal(await doubt([kite(1), sketch], [same(9, "kite")]), false);

  // Public in the file, still a draft here: not published behind the owner's back, and said.
  const kept = await plan(blog([kite(1)]), { site: { posts: [same(9, "kite", { status: "draft" })] } });
  assert.deepEqual([codes(kept.items[0]), kept.items[0].already], [["already_here", "already_draft"], 9]);
  const trash = await plan(blog([kite(1), post(2, { body: `[k](${OLD}/s1/)` })]), { site: { posts: [same(9, "kite", { status: "trashed" })] } });
  assert.deepEqual([codes(trash.items[0]), trash.items[0].redirects, codes(trash.items[1])], [["already_trashed"], [], ["link_draft"]]);
});

test("eight thousand posts called the same take no longer than others", async (t) => {
  useDom(t);
  const n = 8000;
  const posts = Array.from({ length: n }, (_, i) => here(i + 1, i ? `same-${i + 1}` : "same", { title: "Same", published_at: at(PAST) }));
  const wants = Array.from({ length: n }, () => ({ kind: "post", title: "Same", publishedAt: at(PAST), slug: "same" }));
  for (const site of [posts, posts.map((p) => ({ ...p, title: "Other" }))]) {
    const from = performance.now();
    const got = address(wants, { posts: site, redirects: [], lang: "en" }, true);
    const ms = performance.now() - from;
    assert.equal(new Set(got.map((g) => g.slug)).size, n);
    assert.ok(ms < 3000, `${Math.round(ms)} ms`);
  }
});

test("ids seen in a damaged stretch take no healthy post away, and count for links only", async (t) => {
  useDom(t);
  const text = blog([it(1, { body: "<![CDATA[x" }), it(2, { status: "private" }), post(2), post(3, { body: `[a](${OLD}/?p=1) [b](${OLD}/?p=2)` })]);
  const got = await plan(text);
  assert.deepEqual([got.items.map((i) => i.id), got.skipped.map((s) => s.code)], [[2, 3], ["item_merged"]]);
  assert.deepEqual(got.items[1].issues, [{ code: "link_skipped", what: "", count: 1 }]);
});

test("folder rules the site would refuse are foreseen: a row for each category instead", async (t) => {
  useDom(t);
  const text = blog([post(1, { terms: [["category", "c"], ["category", "d"]] })], { head: category(2, "c") + category(3, "d") });
  for (const [from, to] of [["/tag/*", "/topics/*"], ["/topics/*", "/category/*"], ["/topics/*", "/category/x"]]) {
    const got = await plan(text, { site: { folders: [{ from, to }] } });
    assert.deepEqual(got.redirects, [{ from: "/category/c", to: "/tag/c" }, { from: "/category/d", to: "/tag/d" }, { from: "/feed", to: "/feed.xml" }], `${from} ${to}`);
    assert.equal(issue(got.issues, "folder_conflict").what, "/category/*");
  }
  // Here even the rows would lead round in a circle.
  const ring = await plan(text, { site: { folders: [{ from: "/tag/*", to: "/category/*" }] } });
  assert.deepEqual([all(ring), issue(ring.issues, "redirect_loop").count], [["/feed /feed.xml"], 1]);
  // Full: rows too.
  const full = await plan(text, { site: { folders: Array.from({ length: 50 }, (_, i) => ({ from: `/f${i}/*`, to: "/x" })) } });
  assert.ok(all(full).includes("/category/c /tag/c"));
  // The owner's own rule for the folder is theirs to keep.
  const own = await plan(text, { site: { folders: [{ from: "/category/*", to: "/mine" }] } });
  assert.deepEqual(all(own), ["/feed /feed.xml"]);
  const nested = blog([post(1, { terms: [["category", "d"]] })], { head: category(2, "c") + category(3, "d", "D", "c") });
  assert.deepEqual(all(await plan(nested, { site: { folders: [{ from: "/category/*", to: "/mine" }] } })), ["/feed /feed.xml"]);
});

test("addresses with no redirect say why: the home page, the site's own pages, what no row can hold", async (t) => {
  useDom(t);
  const cases = [
    ["/", "address_home"],
    ["/page/", "address_reserved"],
    ["/archive/2020/", "address_reserved"],
    ["/en/archive/2020/page/2", "address_reserved"],
    ["/feed.xml", "address_reserved"],
    ["/robots.txt", "address_reserved"],
    ["/favicon.ico", "address_reserved"],
    ["/media/a/b", "address_reserved"],
    ["/tag/live/", "address_live"],
    ["/a//b/", "address_unusable"],
    [`/${"x".repeat(1000)}/`, "address_unusable"],
    ["/a%01b/", "address_unusable"],
    ["/x*/", "address_unusable"],
  ];
  const got = await plan(blog(cases.map(([path], i) => post(i + 1, { link: OLD + path }))), { site: { tags: [{ id: 1, slug: "live", name: "Live" }] } });
  assert.deepEqual(got.items.map((i) => [codes(i)[0], i.redirects.length]), cases.map(([, code]) => [code, 0]));
  // These lead somewhere: `/archive/news` is no page of the site.
  const led = await plan(blog(["/archive/news/", "/2020/", "/x.html", "/tag/z/"].map((path, i) => post(i + 1, { link: OLD + path }))));
  assert.deepEqual(led.items.map((i) => i.redirects.length), [1, 1, 1, 1]);
});

test("only a published post, new or already here, leads readers on", async (t) => {
  useDom(t);
  const title = { title: "Kite" };
  const at1 = { title: "Kite", published_at: at(PAST) };
  for (const [status, want] of [["published", 1], ["draft", 0], ["scheduled", 0], ["trashed", 0]]) {
    const got = await plan(blog([post(1, { ...title, link: `${OLD}/2020/kite/` })]), { site: { posts: [here(9, "s1", { ...at1, status })] } });
    assert.deepEqual([got.items[0].already, got.items[0].redirects.length], [9, want], status);
  }
  // A draft here at an old address does not answer there, so the redirect still helps.
  const held = await plan(blog([post(1, { link: `${OLD}/held/` })]), { site: { posts: [here(9, "held", { status: "draft" })] } });
  assert.deepEqual(held.items[0].redirects, [{ from: "/held", to: "/s1" }]);
  // Pages are in no tag's list, so a category only pages use has no page to lead to.
  const head = category(2, "craft") + category(3, "fold", "Fold", "craft");
  const page = await plan(blog([post(1, { type: "page", terms: [["category", "fold"]] })], { head }));
  assert.deepEqual(all(page), ["/feed /feed.xml"]);
  // A renamed tag's old address may be another tag's new one.
  const tags = await plan(blog([post(1, { terms: [["post_tag", "a_b"], ["post_tag", "a-b"]] })], { head: tag(2, "a_b") + tag(3, "a-b") }));
  assert.deepEqual([tags.tags.map((x) => x.slug), all(tags)], [["a-b", "a-b-2"], ["/tag/a_b /tag/a-b", "/feed /feed.xml"]]);
  assert.equal(issue(tags.issues, "address_live").what, "a-b");
});

test("links that lead to nobody's page are listed for what they are", async (t) => {
  useDom(t);
  const l = (path) => `[x](${OLD}${path})`;
  const got = await plan(
    blog([
      post(1, { body: [l("/"), l("/s2/"), l("/s3/"), l("/s4/"), l("/?p=9"), l("/s9/"), l("/s5/")].join(" ") }),
      post(2, { status: "private" }),
      post(3, { status: "future", date: AHEAD }),
      post(4, { body: "x".repeat(170_000) }),
      post(5, { status: "trash", link: `${OLD}/?p=5` }),
      post(6, { status: "draft", body: l("/s2/") }),
      post(9, { type: "attachment", status: "inherit" }),
    ]),
  );
  // Home, the attachment by id and by address, and `/s5/`, which the trashed post never had.
  assert.deepEqual(got.items[0].issues, [{ code: "link_page", what: "", count: 4 }, { code: "link_draft", what: "", count: 1 }, { code: "link_skipped", what: "", count: 1 }]);
  assert.deepEqual(codes(got.items.find((i) => i.id === 6)), ["was_draft"]);
  assert.deepEqual([issue(got.issues, "attachment_address").count, issue(got.issues, "authors")], [1, undefined]);
  const two = await plan(blog([post(1), post(2).replace("mira", "noor")]));
  assert.equal(issue(two.issues, "authors").count, 2);
});

test("a category that is its own grandparent ends", async (t) => {
  useDom(t);
  const got = await plan(blog([post(1, { terms: [["category", "a"]] })], { head: category(2, "a", "a", "b") + category(3, "b", "b", "a") }));
  assert.ok(all(got).includes("/category/b/a /tag/a"));
});

test("the edges of the caps: dates that are now, texts that grow when sent, what is cut unread", (t) => {
  useDom(t);
  const on = (status, date) => standing({ status, date, hasPassword: false }, NOW);
  assert.deepEqual([on("publish", NOW).status, on("publish", NOW + 1).status, on("future", NOW).status, on("future", NOW + 1).status], ["published", "scheduled", "draft", "scheduled"]);
  // Six bytes each once escaped: under the body's cap, over the request's.
  assert.equal(tooLarge("\u0001".repeat(80_000)), 80_000);
  assert.equal(tooLarge('"'.repeat(80_000)), 0);
  assert.deepEqual(plain("a\u0000b\u0085c\td", 300), { text: "abc d", markup: false, cut: false });
  assert.deepEqual(plain(`<p>short</p>${"<br>".repeat(5000)}lost`, 300), { text: "short", markup: true, cut: true });
});

test("the page gets a turn every 12 ms of work, and only then", async () => {
  const pause = breather();
  assert.equal(pause(), undefined);
  let turn = false;
  setTimeout(() => (turn = true), 0);
  for (const from = performance.now(); performance.now() - from < 13; );
  await pause();
  assert.equal(turn, true);
  assert.equal(pause(), undefined);
});
