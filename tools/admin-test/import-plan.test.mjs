// The dry run of a WordPress import (web/admin/src/import/plan.ts). The converter is a stand-in
// that passes the body on and lists its links, as the real one's types promise; the parser is happy-dom.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { DAILY_ROWS, Links, ROWS, buildPlan, clientId, hash } from "../../web/admin/src/import/plan.ts";
import { OldSite, rewriteLinks } from "../../web/admin/src/import/addresses.ts";
import { RESERVED, isDefaultCategory, standing } from "../../web/admin/src/import/fields.ts";
import { isSlug } from "../../web/admin/src/editor/slug.ts";
import { C, fileOf, it, sample, useDom } from "./import-help.mjs";

const NOW = Date.UTC(2026, 0, 1);
const PAST = "2020-01-31 09:05:00";
const AHEAD = "2030-01-31 09:05:00";
const at = (s) => Date.parse(`${s.replace(" ", "T")}Z`);
const OLD = "https://old.example";

const post = (id, o = {}) => {
  const p = { type: "post", status: "publish", title: `T${id}`, slug: `s${id}`, date: PAST, body: `b${id}`, link: `${OLD}/s${id}/`, password: "", terms: [], extra: "", excerpt: "", ...o };
  const terms = p.terms.map(([domain, slug, name]) => `<category domain="${domain}" nicename="${encodeURIComponent(slug)}">${C(name ?? slug)}</category>`).join("");
  return (
    `<item><title>${C(p.title)}</title><link>${p.link.replaceAll("&", "&amp;")}</link><dc:creator>mira</dc:creator><content:encoded>${C(p.body)}</content:encoded>` +
    `<excerpt:encoded>${C(p.excerpt)}</excerpt:encoded><wp:post_id>${id}</wp:post_id><wp:post_date_gmt>${p.date}</wp:post_date_gmt><wp:post_name>${C(p.slug)}</wp:post_name>` +
    `<wp:status>${p.status}</wp:status><wp:post_type>${p.type}</wp:post_type><wp:post_password>${p.password}</wp:post_password>${terms}${p.extra}</item>\n`
  );
};
const category = (id, slug, name = slug, parent = "", about = "") =>
  `<wp:category><wp:term_id>${id}</wp:term_id><wp:category_nicename>${encodeURIComponent(slug)}</wp:category_nicename><wp:category_parent>${parent}</wp:category_parent><wp:cat_name>${C(name)}</wp:cat_name><wp:category_description>${about}</wp:category_description></wp:category>`;
const tag = (id, slug, name = slug) => `<wp:tag><wp:term_id>${id}</wp:term_id><wp:tag_slug>${slug}</wp:tag_slug><wp:tag_name>${C(name)}</wp:tag_name></wp:tag>`;
const NS = ["excerpt", "content", "dc", "wp"].map((n) => `xmlns:${n}="http://x.test/${n}/"`).join(" ");
const blog = (items, { head = "", url = OLD, site = url, link = url } = {}) =>
  `<?xml version="1.0"?>\n<rss ${NS}><channel><title>T</title><link>${link}</link><wp:wxr_version>1.2</wp:wxr_version><wp:base_site_url>${site}</wp:base_site_url><wp:base_blog_url>${url}</wp:base_blog_url>${head}\n${items.join("")}</channel></rss>`;

const convert = (body) => ({ markdown: body, issues: [], pictures: [], links: Array.from(body.matchAll(/\]\((http[^)]+)\)/g), (m) => m[1]) });
const SITE = { lang: "en", plan: "free", posts: [], tags: [], redirects: [], folders: [], webhooks: 0 };
const here = (id, slug, o = {}) => ({ id, slug, kind: "post", status: "published", title: `Here ${id}`, published_at: 1, ...o });
const run = (text, { site = {}, ...opts } = {}) => buildPlan(typeof text === "string" ? fileOf(text) : text, { convert, now: NOW, ...opts, site: { ...SITE, ...site } });
const plan = async (text, opts) => {
  const got = await run(text, opts);
  assert.ok(got.ok, JSON.stringify(got));
  return got.plan;
};
const codes = (item) => item.issues.map((i) => i.code);
const issue = (list, code) => list.find((i) => i.code === code);

test("only `publish` and `future` can make a post public; any other status is a draft", async (t) => {
  useDom(t);
  const cases = [
    ["publish", PAST, "", "published", []],
    ["publish", AHEAD, "", "scheduled", ["date_ahead"]],
    ["publish", "0000-00-00 00:00:00", "", "draft", ["date_missing"]],
    ["publish", "2020-02-30 09:00:00", "", "draft", ["date_missing"]],
    ["future", AHEAD, "", "scheduled", []],
    ["future", PAST, "", "draft", ["schedule_passed", "date_dropped"]],
    ["future", "", "", "draft", ["date_missing"]],
    ["publish", PAST, "lamp", "draft", ["password", "date_dropped"]],
    ["future", AHEAD, "lamp", "draft", ["password", "date_dropped"]],
    ["private", PAST, "", "draft", ["was_private", "date_dropped"]],
    ["pending", PAST, "", "draft", ["was_pending", "date_dropped"]],
    ["draft", PAST, "", "draft", ["was_draft"]],
    ["inherit", PAST, "", "draft", ["status_unknown", "date_dropped"]],
    // What a plugin or a later WordPress may write, near misses included.
    ...["members-only", "Publish", "published", "publish-later", "archived", "constructor"].map((s) => [s, PAST, "", "draft", ["status_unknown", "date_dropped"]]),
  ];
  const got = await plan(blog(cases.map(([status, date, password], i) => post(i + 1, { status, date, password }))));
  assert.equal(got.items.length, cases.length);
  for (const [i, [status, date, , want, listed]] of cases.entries()) {
    const item = got.items[i];
    assert.deepEqual([item.status, item.publishedAt, codes(item)], [want, want === "draft" ? null : at(date), listed], `${status} ${date}`);
    if (want === "draft") assert.deepEqual(item.redirects, []);
  }
  assert.equal(issue(got.items[12].issues, "status_unknown").what, "inherit");
  assert.deepEqual([got.counts.published, got.counts.scheduled, got.counts.draft], [1, 2, cases.length - 3]);
  assert.ok(!JSON.stringify(got).includes("lamp"));
  // Asked again when it is sent: a date that has passed in between publishes nothing late.
  assert.equal(standing({ status: "future", hasPassword: false, date: NOW + 1 }, NOW + 2).status, "draft");
});

test("what is no post of the blog is left out and counted, by reason", async (t) => {
  useDom(t);
  const text = blog([
    post(1),
    post(2, { status: "trash" }),
    post(3, { status: "auto-draft" }),
    ...["revision", "nav_menu_item", "product", "wp_block"].map((type, i) => post(4 + i, { type })),
    post(1, { title: "Again" }),
    post(9, { type: "attachment", status: "inherit" }),
    post(10, { type: "attachment", status: "trash" }),
    "<item><title>no id</title></item>\n",
  ]);
  const got = await plan(text);
  assert.deepEqual(got.items.map((i) => i.id), [1]);
  assert.deepEqual(
    got.skipped.map((s) => [s.index, s.code, s.what, s.title]),
    [[1, "trash", "", "T2"], [2, "auto_draft", "", "T3"], [3, "type", "revision", "T4"], [4, "type", "nav_menu_item", "T5"], [5, "type", "product", "T6"], [6, "type", "wp_block", "T7"], [7, "id_duplicate", "1", "Again"], [9, "trash", "", "T10"], [10, "item_malformed", "", ""]],
  );
  assert.deepEqual(got.attachments.map((a) => a.id), [9]);
});

test("addresses: each is one the server takes, given once, and every change is listed", async (t) => {
  useDom(t);
  const long = "a".repeat(130);
  const got = await plan(
    blog([
      post(1, { slug: "g%E1%BA%A5p" }),
      post(2, { slug: "tag" }),
      post(3, { slug: long }),
      post(4, { slug: "snake_case" }),
      post(5, { slug: "", title: "No Address" }),
      post(6, { slug: "s1" }),
      post(7, { slug: "s1", type: "page" }),
      post(8, { slug: "home" }),
      post(9, { slug: "", title: "\u{1f3ee}" }),
      post(10, { slug: "early", status: "draft" }),
      post(11, { slug: "early" }),
    ]),
    { site: { posts: [here(70, "home"), here(71, "home-2", { status: "trashed" })] } },
  );
  assert.deepEqual(
    got.items.map((i) => [i.slug, ...codes(i).filter((c) => c.startsWith("slug"))]),
    [["g\u1ea5p"], ["tag-2", "slug_reserved"], ["a".repeat(100), "slug_cut"], ["snake-case", "slug_changed"], ["no-address", "slug_missing"], ["s1"], ["s1-2", "slug_duplicate"], ["home-3", "slug_taken"], ["untitled", "slug_missing"], ["early-2", "slug_duplicate"], ["early"]],
  );
  for (const i of got.items) assert.ok(isSlug(i.slug), i.slug);
  assert.equal(new Set(got.items.map((i) => i.slug)).size, got.items.length);

  const skip = await plan(blog([post(1, { slug: "home" }), post(2)]), { site: { posts: [here(70, "home")] }, choices: { onTaken: "skip" } });
  assert.deepEqual([skip.items.map((i) => i.id), skip.skipped.map((s) => [s.code, s.what])], [[2], [["slug_taken", "home"]]]);
});

test("the reserved names are the server's", () => {
  const rust = readFileSync(new URL("../../crates/worker/src/pages/routes.rs", import.meta.url), "utf8");
  const list = /const RESERVED: &\[&str\] = &\[([^\]]+)\]/.exec(rust);
  assert.deepEqual([...RESERVED].sort(), Array.from(list[1].matchAll(/"([^"]+)"/g), (m) => m[1]).sort());
});

test("a post that is here already is known by title and date, and never hides its twin", async (t) => {
  useDom(t);
  const twin = { title: "Same", slug: "same" };
  const text = blog([post(1, twin), post(2, { ...twin, type: "page" }), post(3, twin), post(4, { ...twin, slug: "same-9" })]);
  const same = (id, slug, o) => here(id, slug, { title: "Same", published_at: at(PAST), ...o });
  const already = async (posts) => (await plan(text, { site: { posts } })).items.map((i) => [i.slug, i.already]);
  // Nothing here: four posts, none hidden by another of the same export.
  assert.deepEqual(await already([]), [["same", null], ["same-2", null], ["same-3", null], ["same-9", null]]);
  // One of the twins is here: only that one.
  assert.deepEqual(await already([same(50, "same")]), [["same", 50], ["same-2", null], ["same-3", null], ["same-9", null]]);
  // Only the third is here: the first must not take it for itself and leave the third to be made twice.
  assert.deepEqual(await already([same(52, "same-3")]), [["same", null], ["same-2", null], ["same-3", 52], ["same-9", null]]);
  // All are here: each finds its own.
  assert.deepEqual(await already([same(50, "same"), same(51, "same-2", { kind: "page" }), same(52, "same-3"), same(53, "same-9")]), [["same", 50], ["same-2", 51], ["same-3", 52], ["same-9", 53]]);
  // Another title or date at the address is another post.
  assert.deepEqual((await already([same(50, "same", { published_at: at(PAST) + 1000 })]))[0], ["same-2", null]);
  // Two drafts have no date to tell them apart by.
  const drafts = await plan(blog([post(1, { ...twin, status: "draft" })]), { site: { posts: [same(50, "same", { status: "draft", published_at: null })] } });
  assert.deepEqual([drafts.items[0].slug, drafts.items[0].already], ["same-2", null]);
});

test("titles, excerpts and bodies over the server's caps", async (t) => {
  useDom(t);
  const wide = "\u{1f3ee}";
  const big = "x".repeat(160 * 1024);
  const got = await plan(
    blog([
      post(1, { title: wide.repeat(301), excerpt: "e".repeat(1001) }),
      post(2, { title: "A <em>bold</em> &amp; <script>alert(1)</script>plain", excerpt: "<p>one</p><p>two</p>" }),
      post(3, { title: "" }),
      post(4, { body: big }),
      post(5, { body: `${big}x` }),
      post(6, { body: "\u1ea5".repeat(55_000) }),
      post(7, { body: "" }),
    ]),
  );
  const by = (id) => got.items.find((i) => i.id === id);
  assert.deepEqual([by(1).title, codes(by(1))], [wide.repeat(300), ["title_cut", "excerpt_cut"]]);
  assert.deepEqual([by(2).title, codes(by(2))], ["A bold & plain", ["title_markup", "excerpt_markup"]]);
  assert.deepEqual([codes(by(3)), codes(by(4)), codes(by(7))], [["title_missing"], [], ["body_empty"]]);
  // Never cut: a post that ends in the middle would look whole.
  assert.deepEqual(got.skipped.map((s) => [s.code, s.what]), [["body_too_large", "163841"], ["body_too_large", "165000"]]);
});

test("a body that cannot be converted is left out, and the converter's codes are passed on", async (t) => {
  useDom(t);
  const seen = [];
  const odd = (body, ctx) => {
    seen.push(ctx);
    if (body === "b1") throw new Error("deep");
    return { markdown: "", pictures: [], links: [], issues: body === "b2" ? [{ code: "failed", what: "", count: 1, sample: "" }] : [{ code: "block", what: "poll", count: 2, sample: "secret" }] };
  };
  const files = [3, 2].map((id, i) =>
    post(id + 20, { type: "attachment", status: "inherit", extra: `<wp:post_parent>3</wp:post_parent><wp:menu_order>${i}</wp:menu_order><wp:attachment_url>${OLD}/${id}.jpg</wp:attachment_url><wp:postmeta><wp:meta_key>_wp_attachment_image_alt</wp:meta_key><wp:meta_value>alt</wp:meta_value></wp:postmeta>` }),
  );
  const note = "<wp:postmeta><wp:meta_key>footnotes</wp:meta_key><wp:meta_value>[1]</wp:meta_value></wp:postmeta>";
  const got = await plan(blog([post(1), post(2), post(3, { extra: note }), ...files]), { convert: odd });
  assert.deepEqual(got.skipped.map((s) => s.code), ["body_failed", "body_failed"]);
  assert.deepEqual(got.items[0].issues, [{ code: "body.block", what: "poll", count: 2 }, { code: "body_empty", what: "", count: 1 }]);
  assert.ok(!JSON.stringify(got).includes("secret"), "samples of the text are not kept");
  const ctx = seen[2];
  assert.deepEqual([ctx.id, ctx.footnotes, ctx.link, ctx.siteUrls[0]], [3, "[1]", `${OLD}/s3/`, OLD]);
  assert.deepEqual([ctx.attached().map((a) => a.id), ctx.attachment(22).alt, ctx.attachment(99)], [[23, 22], "alt", undefined]);
});

test("categories and tags become tags: merged by address, reused, renamed when they must", async (t) => {
  useDom(t);
  const head = [category(1, "uncategorized", "Uncategorized"), category(2, "paper", "Paper", "", "About"), category(3, "a_b", "First"), category(4, "unused"), tag(5, "paper", "Papers"), tag(6, "a-b", "Second")].join("");
  const terms = [["category", "uncategorized", "Uncategorized"], ["category", "paper", "Paper"], ["post_tag", "paper", "Papers"], ["category", "a_b", "First"], ["post_tag", "a-b", "Second"], ["craft", "fold"]];
  const text = blog([post(1, { terms }), post(2, { terms: [["category", "loose", "Loose"]] })], { head });
  const got = await plan(text, { site: { tags: [{ id: 8, slug: "paper", name: "Mine" }] } });
  assert.deepEqual(got.tags, [
    { key: "paper", slug: "paper", name: "Paper", id: 8, posts: 1 },
    { key: "a_b", slug: "a-b", name: "First", id: null, posts: 1 },
    { key: "a-b", slug: "a-b-2", name: "Second", id: null, posts: 1 },
    { key: "loose", slug: "loose", name: "Loose", id: null, posts: 1 },
  ]);
  assert.deepEqual(got.items[0].tags, ["paper", "a_b", "a-b"]);
  assert.deepEqual(got.items[0].issues, [{ code: "term_dropped", what: "craft", count: 1 }, { code: "default_category", what: "", count: 1 }]);
  for (const [code, count] of [["tag_merged", 1], ["tag_unused", 1], ["term_description", 1], ["category_unlisted", 1], ["default_category", 1]]) assert.equal(issue(got.issues, code)?.count, count, code);
  const keep = await plan(text, { choices: { defaultCategory: "keep" } });
  assert.equal(keep.items[0].tags[0], "uncategorized");
});

test("the default category is told by slug, name and number, not by the English word", () => {
  for (const [slug, name, id, want] of [
    ["uncategorized", "Uncategorized", 1, true],
    ["uncategorized", "Uncategorized", 40, true],
    ["uncategorized", "Recipes", 1, false],
    ["khong-phan-loai", "Kh\u00f4ng ph\u00e2n lo\u1ea1i", 1, true],
    ["uncategorized", "Kh\u00f4ng ph\u00e2n lo\u1ea1i", 1, true],
    ["non-classe", "Non class\u00e9", 1, true],
    ["allgemein", "Allgemein", 1, true],
    ["allgemein", "Allgemein", 12, false],
    ["my-own", "My own", 1, false],
  ])
    assert.equal(isDefaultCategory({ slug, name, id }), want, `${slug} ${name} ${id}`);
});

test("redirects: only from an address that was public and is not the same", async (t) => {
  useDom(t);
  const head = [category(2, "craft"), category(3, "fold", "Fold", "craft"), category(4, "x_y"), tag(5, "same")].join("");
  const terms = [["category", "fold"], ["category", "x_y"], ["post_tag", "same"]];
  const got = await plan(
    blog(
      [
        post(1, { link: `${OLD}/s1/` }),
        post(2, { link: `${OLD}/2020/01/s2/`, terms }),
        post(3, { link: `${OLD}/?p=3` }),
        post(4, { link: "https://else.example/s4x/" }),
        post(5, { link: `${OLD}/2020/secret/`, status: "private" }),
        post(6, { link: `${OLD}/2020/later/`, status: "future", date: AHEAD }),
        post(7, { link: `${OLD}/s1` }),
        post(8, { link: `${OLD}/owned/` }),
        post(9, { link: `http://www.old.example/en/s9/` }),
        post(10, { link: `${OLD}/`, type: "page" }),
        post(11, { link: `${OLD}/g%e1%ba%a5p/` }),
        post(12, { link: "" }),
        post(13, { link: `${OLD}/2020/01/s2/` }),
        post(14, { link: `${OLD}/done/` }),
      ],
      { head },
    ),
    { site: { redirects: [{ from: "/owned", to: "/kept" }, { from: "/done", to: "/s14" }] } },
  );
  assert.deepEqual(got.items.flatMap((i) => i.redirects), [{ from: "/2020/01/s2", to: "/s2" }, { from: "/g%E1%BA%A5p", to: "/s11" }]);
  const listed = Object.fromEntries(got.items.map((i) => [i.id, codes(i).filter((c) => /address|link|redirect/.test(c)).join()]).filter(([, c]) => c));
  assert.deepEqual(listed, { 3: "address_query", 4: "link_elsewhere", 7: "address_live", 8: "redirect_exists", 10: "address_home", 12: "link_missing", 13: "redirect_duplicate" });
  // A nested or renamed category by its own row, the others by the folder; `/tag/same` stays.
  assert.deepEqual(got.redirects, [{ from: "/category/craft/fold", to: "/tag/fold" }, { from: "/category/x_y", to: "/tag/x-y" }, { from: "/feed", to: "/feed.xml" }, { from: "/category/*", to: "/tag/*" }]);
});

test("a blog in a folder, and a site with folder rules of its own", async (t) => {
  useDom(t);
  const url = `${OLD}/blog`;
  const terms = [["category", "c"], ["post_tag", "g"]];
  const text = blog([post(1, { link: `${url}/s1/`, terms })], { url, site: OLD, head: category(2, "c") + tag(3, "g") });
  const got = await plan(text);
  assert.deepEqual(got.items[0].redirects, [{ from: "/blog/s1", to: "/s1" }]);
  assert.deepEqual(got.redirects, [{ from: "/blog", to: "/" }, { from: "/blog/feed", to: "/feed.xml" }, { from: "/blog/category/*", to: "/tag/*" }, { from: "/blog/tag/*", to: "/tag/*" }]);
  const folders = Array.from({ length: 49 }, (_, i) => ({ from: `/f${i}/*`, to: "/x" }));
  const full = await plan(text, { site: { folders } });
  assert.equal(issue(full.issues, "folder_limit").what, "/blog/tag/*");
  const own = await plan(text, { site: { folders: [{ from: "/blog/category/*", to: "/mine" }] } });
  assert.equal(issue(own.issues, "redirect_exists").what, "/blog/category/*");
  // Nothing public: nothing had an address to lead from.
  const quiet = await plan(blog([post(1, { status: "draft", terms })]));
  assert.deepEqual(quiet.redirects, []);
});

test("links between the posts lead to the new addresses, the others stay and are listed", async (t) => {
  useDom(t);
  const body = `[a](${OLD}/2020/two/#top) [b](${OLD}/?p=2) [c](${OLD}/bin/) [d](${OLD}/wp-content/a.pdf) [e](${OLD}/author/x/) [f](https://else.example/2020/two/) [g](${OLD}/?p=3)`;
  const got = await plan(blog([post(1, { body }), post(2, { link: `${OLD}/2020/two/`, slug: "tag" }), post(3, { status: "trash", link: `${OLD}/bin/` })]));
  assert.deepEqual(got.items[0].issues, [{ code: "link_skipped", what: "", count: 2 }, { code: "link_file", what: "", count: 1 }, { code: "link_page", what: "", count: 1 }]);
  const links = new Links(new OldSite([OLD]), [{ id: 2, link: `${OLD}/2020/two/`, slug: got.items[1].slug }], { ids: new Set([3]), paths: new Map() });
  assert.equal(links.rewrite(body).replaceAll(OLD, "OLD"), "[a](/tag-2#top) [b](/tag-2) [c](OLD/bin/) [d](OLD/wp-content/a.pdf) [e](OLD/author/x/) [f](https://else.example/2020/two/) [g](OLD/?p=3)");
  // The same letters as text or code are not a link.
  const x = (s) => rewriteLinks(s, () => "/new");
  for (const s of ["`[a](u)`", "``x ` [a](u)``", "```\n[a](u)\n```", "\\[a\\](u)"]) assert.equal(x(`${s} [b](u)`), `${s} [b](/new)`);
  assert.equal(x('[![p](u)](u) [t](u "x")'), '[![p](/new)](/new) [t](/new "x")');
});

test("the client id is the same on every read, and another blog's never", async (t) => {
  useDom(t);
  const key = async (o) => (await plan(blog([post(1)], o))).site;
  const base = await key({ url: "https://old.example" });
  assert.equal(base.from, "blog_url");
  for (const url of ["http://old.example/", "https://www.OLD.example"]) assert.deepEqual(await key({ url }), base, url);
  // Two blogs of one network share the site address and count their posts alike.
  assert.notEqual((await key({ url: `${OLD}/two`, site: OLD })).key, base.key);
  assert.deepEqual(await key({ url: "", site: OLD, link: OLD }), { key: base.key, from: "link" });
  assert.deepEqual(await key({ url: "not an address", site: OLD, link: OLD }), { key: base.key, from: "link" });
  const none = { url: "", site: OLD, link: "" };
  const file = await key(none);
  assert.equal(file.from, "file");
  assert.deepEqual(await key(none), file);
  assert.notEqual((await plan(blog([post(2)], none))).site.key, file.key);
  const id = clientId(base.key, Number.MAX_SAFE_INTEGER);
  assert.match(id, /^[A-Za-z0-9_-]{1,64}$/);
  assert.equal((await plan(blog([post(7)]))).items[0].clientId, clientId(base.key, 7));
});

test("rows, days, events and what cannot be known", async (t) => {
  useDom(t);
  const terms = [["category", "c"]];
  const text = blog([post(1, { terms }), post(2, { type: "page" }), post(3, { status: "draft", terms }), post(4, { status: "future", date: AHEAD })], { head: category(2, "c") });
  const got = await plan(text, { site: { webhooks: 2 } });
  const posts = ROWS.published + ROWS.publishedTag + ROWS.page + 2 * 2 * ROWS.webhook + 2 * ROWS.unpublished + ROWS.unpublishedTag;
  assert.deepEqual(got.rows, { tags: ROWS.tag, posts, redirects: ROWS.redirect + ROWS.folder, total: posts + ROWS.tag + ROWS.redirect + ROWS.folder, perDay: 60_000, days: 1 });
  assert.deepEqual(got.events, { webhook: 4, webhookLater: 2, plugin: 1, pluginLater: 1, delayMinutes: 10 });
  assert.deepEqual(got.unknown, ["rows", "rows_today", "same_author", "permalinks", "site_changes", "size"]);
  assert.equal((await plan(text, { site: { plan: "paid" } })).rows.perDay, DAILY_ROWS.paid);
  assert.equal((await plan(text, { site: { plan: "" } })).rows.perDay, DAILY_ROWS.free);
  // One here already is not made again: no rows, no events.
  const again = await plan(text, { site: { webhooks: 2, posts: [here(5, "s1", { title: "T1", published_at: at(PAST) })] } });
  assert.deepEqual([again.counts.already, again.counts.published, again.events.webhook, posts - again.rows.posts], [1, 1, 2, ROWS.published + ROWS.publishedTag + 2 * ROWS.webhook]);
});

test("what a post carries besides its text: cover, pin, comments, parent, other fields", async (t) => {
  useDom(t);
  const meta = (k, v) => `<wp:postmeta><wp:meta_key>${k}</wp:meta_key><wp:meta_value>${v}</wp:meta_value></wp:postmeta>`;
  const extra = `<wp:is_sticky>1</wp:is_sticky><wp:comment_status>open</wp:comment_status><wp:comment/><wp:comment/>${meta("_thumbnail_id", 9)}${meta("mood", "x")}`;
  const got = await plan(blog([post(1, { extra }), post(2, { type: "page", extra: `<wp:post_parent>1</wp:post_parent>${meta("_thumbnail_id", 77)}` }), post(9, { type: "attachment", status: "inherit" })]));
  const [a, b] = got.items;
  assert.deepEqual([a.pinned, a.commentsEnabled, a.coverId, a.issues], [true, true, 9, [{ code: "comments", what: "", count: 2 }, { code: "custom_fields", what: "", count: 1 }]]);
  assert.deepEqual([b.pinned, b.commentsEnabled, b.coverId, codes(b)], [false, false, null, ["page_parent", "cover_missing"]]);
  assert.equal(got.counts.comments, 2);
});

test("a damaged file: what came before the cut is planned, joined posts are counted, never guessed at", async (t) => {
  useDom(t);
  const whole = blog([post(1), post(2), post(3)]);
  const cut = await plan(whole.slice(0, whole.indexOf("b3")));
  assert.deepEqual([cut.end, cut.items.map((i) => i.id)], ["truncated", [1, 2]]);
  const joined = blog([it(1, { body: "<![CDATA[x" }), it(2, { status: "private" }), post(3)]);
  const got = await plan(joined);
  assert.deepEqual([got.items.map((i) => i.id), got.skipped.map((s) => [s.code, s.count])], [[3], [["item_merged", 2]]]);
  assert.deepEqual(await run("plain words"), { ok: false, code: "not_xml" });
  assert.equal((await plan(sample)).items.length, 2);
});

test("stopping, a file that changes, and the hash of an item", async (t) => {
  useDom(t);
  const text = blog([post(1), post(2)]);
  const stop = new AbortController();
  const late = { onProgress: (phase) => phase === "convert" && stop.abort(), signal: stop.signal };
  assert.deepEqual(await run(text, late), { ok: false, code: "cancelled" });
  const got = await plan(text);
  assert.match(got.items[0].hash, /^[0-9a-f]{16}$/);
  assert.equal(await hash(fileOf(text), got.items[0].range), got.items[0].hash);
  assert.notEqual(await hash(fileOf(text.replace("b1", "B1")), got.items[0].range), got.items[0].hash);
  // Another post stands in the range at the second read.
  const [a, b] = [fileOf(text), fileOf(text.replace("<wp:post_id>1<", "<wp:post_id>5<"))];
  let phase = "read";
  const swapped = { ...a, slice: (x, y) => (phase === "read" ? a : b).slice(x, y) };
  let reads = 0;
  const file = { ...swapped, slice: (x, y) => (++reads > 3 && (phase = "convert"), swapped.slice(x, y)) };
  const moved = await plan(file);
  assert.deepEqual(moved.skipped.map((s) => s.code), ["file_changed"]);
});
