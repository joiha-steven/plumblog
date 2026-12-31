// WordPress export records (web/admin/src/import/wxr.ts). The parser here is happy-dom with CDATA
// rewritten (import-help.mjs), so real browser parsing is not covered.
import assert from "node:assert/strict";
import { test } from "node:test";
import { readExport, readItem } from "../../web/admin/src/import/wxr.ts";
import { C, WIDE, all, fileOf, it, sample, useDom, wxr } from "./import-help.mjs";

const codes = (events) => events.map((e) => e.code ?? e.kind);
const read = (text, opts) => all(readExport(typeof text === "string" ? fileOf(text) : text, opts));

test("header and items come out typed", async (t) => {
  useDom(t);
  const got = await read(sample);
  assert.deepEqual(codes(got), ["header", "item", "item", "item", "end"]);
  const { namespaces, ...header } = got[0].header;
  assert.match(namespaces, / xmlns:wp="http:\/\/wordpress.org\/export\/1.2\/"/);
  assert.deepEqual(header, {
    version: "1.2",
    link: "https://lanterns.example/blog",
    siteUrl: "https://lanterns.example",
    blogUrl: "https://lanterns.example/blog",
    language: "en-US",
    categories: [{ domain: "category", slug: "how-to", name: "How & why", id: 3, parent: "craft\u00e9", described: true }],
    tags: [{ domain: "post_tag", slug: "gi\u1ea5y", name: `gi${WIDE}y`, id: 5, parent: "", described: false }],
    terms: [{ domain: "craft", slug: "gi\u1ea5y-do", name: "Do & fold", id: 7, parent: "", described: false }],
  });
  const [post, page, picture] = got.slice(1, 4).map((e) => e.item);
  assert.deepEqual(post, {
    id: 11,
    type: "post",
    status: "publish",
    title: `Folding ${WIDE} paper`,
    slug: "g\u1ea5p-gi\u1ea5y",
    body: `<!-- wp:paragraph -->\n<p>An export holds <code></item><item></code> and ends CDATA with <code>]]></code>, twice: ]]></item>${WIDE}</p>\n<!-- /wp:paragraph -->`,
    excerpt: "Short & sweet",
    date: Date.UTC(2020, 0, 31, 9, 5),
    link: "https://lanterns.example/blog/folding/",
    hasPassword: false,
    parent: 0,
    terms: [
      { domain: "category", slug: "how-to", name: "How & why" },
      { domain: "post_tag", slug: "gi\u1ea5y", name: `gi${WIDE}y` },
    ],
    thumbnailId: 13,
    attachmentUrl: null,
    alt: "",
    footnotes: '[{"content":"A note","id":"n1"}]',
    menuOrder: 4,
    sticky: true,
    creator: "mira",
    comments: 2,
    commentsOpen: true,
    customFields: 1,
  });
  assert.ok(!JSON.stringify(got).includes("mail.example"), "nothing of a comment is kept but the count");
  assert.deepEqual(
    [page.title, page.type, page.status, page.slug, page.date, page.hasPassword, page.parent, page.thumbnailId, page.terms],
    ["Draft & locked", "page", "draft", "100%-paper", null, true, 11, null, []],
  );
  assert.ok(!JSON.stringify(page).includes("lamp"), "the password is not kept");
  // 30 February is no date.
  assert.deepEqual([page.sticky, page.commentsOpen, page.comments, page.footnotes, picture.alt], [false, false, 0, "", "A lit lantern"]);
  assert.deepEqual([picture.type, picture.date, picture.parent], ["attachment", null, 11]);
  assert.equal(picture.attachmentUrl, "https://lanterns.example/blog/wp-content/uploads/2020/01/lantern.jpg");
  // An item can be read again from its range alone.
  const again = await readItem(fileOf(sample), got[1].range, got[0].header);
  assert.deepEqual(again, { ok: true, item: post });
});

test("one bad item among good ones is named, the rest arrive", async (t) => {
  useDom(t);
  for (const [name, from, to, code] of [
    ["mismatched tag", "<title>Draft &amp; locked</title>", "<title>Draft</titel>", "item_malformed"],
    ["no id", "<wp:post_id>12</wp:post_id>", "", "item_malformed"],
    ["no status", "<wp:status><![CDATA[draft]]></wp:status>", "", "item_malformed"],
    ["undeclared prefix", "<title>Draft", "<shop:price>1</shop:price><title>Draft", "item_malformed"],
    ["lost end tag", "</item >", "", "item_broken"],
  ]) {
    assert.ok(sample.includes(from), name);
    const got = await read(sample.replace(from, to));
    assert.deepEqual(codes(got), ["header", "item", code, "item", "end"], name);
    assert.deepEqual([got[1].item.id, got[2].index, got[3].item.id], [11, 1, 13], name);
  }
  const bytes = new TextEncoder().encode(sample.replace("Draft &amp;", "Draft ~"));
  bytes[bytes.indexOf(0x7e)] = 0xe9; // Latin-1
  assert.deepEqual(codes(await read(fileOf(bytes))), ["header", "item", "item_encoding", "item", "end"]);
});

test("a file with no usable header gives one reason", async (t) => {
  useDom(t);
  const feed = "<rss version=\"2.0\"><channel><title>A feed</title><item><title>x</title></item></channel></rss>";
  assert.deepEqual(codes(await read(feed)), ["not_wxr"]);
  assert.deepEqual(codes(await read("<urlset><url/></urlset>")), ["not_wxr"]);
  assert.deepEqual(codes(await read("just text")), ["not_xml"]);
  assert.deepEqual(codes(await read(sample.replace("</language>", "</lang>"))), ["header_malformed"]);
  const empty = sample.slice(0, sample.indexOf("<item\n") - 1).replace(/\t<item>[\s\S]*/, "") + "</channel></rss>";
  assert.deepEqual(codes(await read(empty)), ["header", "empty"]);
});

test("truncated, unreadable and cancelled reads keep what came before", async (t) => {
  useDom(t);
  const cut = await read(sample.slice(0, sample.indexOf("lantern.jpg")));
  assert.deepEqual(codes(cut), ["header", "item", "item", "truncated"]);

  const file = fileOf(sample);
  let slices = 0;
  const gone = { arrayBuffer: () => Promise.reject(new Error("moved")) };
  const got = await read({ ...file, slice: (a, b) => (++slices > 2 ? gone : file.slice(a, b)) });
  assert.deepEqual(codes(got), ["header", "item", "unreadable"]);
  assert.equal(got[2].detail, "Error: moved");

  // Cancelled while an item is being read: that item is not handed out.
  const stop = new AbortController();
  const slow = fileOf(sample);
  let n = 0;
  const events = await read({ ...slow, slice: (a, b) => (++n === 3 && stop.abort(), slow.slice(a, b)) }, { signal: stop.signal });
  assert.deepEqual(codes(events), ["header", "item", "cancelled"]);
});

test("only one item is read at a time, and one over the limit never is", async (t) => {
  useDom(t);
  const file = fileOf(sample.replace("Draft &amp;", "x".repeat(5000)));
  const slices = [];
  const watched = { ...file, slice: (a, b) => (slices.push(b - a), file.slice(a, b)) };
  const kinds = [];
  for await (const e of readExport(watched, { maxItemBytes: 4000 })) kinds.push([e.code ?? e.kind, slices.length]);
  assert.deepEqual(kinds, [["header", 1], ["item", 2], ["item_too_large", 2], ["item", 3], ["end", 3]]);
  assert.ok(Math.max(...slices) <= 4000);
});

test("two posts joined by an unclosed CDATA section never come out as one", async (t) => {
  useDom(t);
  const secret = it(2, { status: "private", body: "<![CDATA[secret" });
  // With the body first, everything else in the joined slice is the published post's.
  const bodyFirst = (s) => s.replace(/<item>(.*)(<content:encoded>[\s\S]*)<\/item>/, "<item>$2$1</item>");
  for (const text of [wxr(it(1) + secret + it(3) + it(4)), wxr(it(1) + bodyFirst(secret) + bodyFirst(it(3)) + it(4))]) {
    const got = await read(text);
    assert.deepEqual(codes(got), ["header", "item", "item_merged", "item", "end"]);
    assert.deepEqual([got[2].covers, got[2].ids], [2, [2, 3]]);
    assert.ok(!JSON.stringify(got).includes("secret"));
    assert.deepEqual((await read(text, { maxItemBytes: 330 })).find((e) => e.code === "item_merged").ids, [], "too large to read");
  }
  // The end tag is damaged by the very section that hides the next item: not a plain item_malformed.
  const [lost] = (await read(wxr(it(2).replace("</item>", "</ite<![CDATA[m>") + it(3) + it(4)))).slice(1);
  assert.deepEqual([lost.code, lost.covers, lost.ids], ["item_merged", 2, [2, 3]]);
  // A post quoting one feed item parses, so it imports.
  const feed = "<item><title><![CDATA[x";
  assert.equal((await read(wxr(it(1, { body: C(feed) }))))[1].item.body, feed);
  const quoting = await read(wxr(it(1, { body: C("</item><item>") })));
  assert.equal(quoting[1].item.body, "</item><item>");
  // This one is honest, but looks the same: reported.
  const both = await read(wxr(it(1, { body: C("</item><item><![CDATA[") }) + it(2)));
  assert.deepEqual(codes(both), ["header", "item_merged", "item", "end"]);
});

test("control characters are dropped, not the post", async (t) => {
  useDom(t);
  const tag = `<wp:tag><wp:tag_slug>a</wp:tag_slug><wp:tag_name>${C("a\x0bb")}</wp:tag_name></wp:tag>`;
  const body = C("a\x08b\tc\nd &#8; \uffff]]\x08></item>");
  const got = await read(wxr(it(1, { title: "x&#8;&#x8;&#xD800;&#xFFFF;\x01y&#9;&#65;&#x1F3EE;", body }) + it(2), tag));
  assert.deepEqual(codes(got), ["header", "item", "item", "end"]);
  assert.equal(got[0].header.tags[0].name, "ab");
  assert.equal(got[1].item.title, "xy\tA\u{1f3ee}");
  assert.equal(got[1].item.body, "ab\tc\nd &#8; ]]></item>");
  // A comment opening quoted by an instruction opens nothing, so the body is still seen as CDATA.
  const [, quoted] = await read(wxr(it(1, { extra: "<?x <!-- ?>", body: C("&#8;") })));
  assert.equal(quoted.item.body, "&#8;");
});

test("an item without its password or type field is refused; nested fields are not the item's", async (t) => {
  useDom(t);
  const field = "<wp:post_password></wp:post_password>";
  const type = "<wp:post_type>post</wp:post_type>";
  for (const broken of [it(1).replace(field, ""), it(1).replace(field, "<wp:post_pasword>lamp</wp:post_pasword>"), it(1).replace(type, ""), "<item/>"])
    assert.deepEqual(codes(await read(wxr(broken + it(2)))), ["header", "item_malformed", "item", "end"], broken);
  const nested = it(1).replace("<item>", "<item><box><title>no</title><wp:status>draft</wp:status><wp:post_password>x</wp:post_password></box>");
  const [, { item }] = await read(wxr(nested));
  assert.deepEqual([item.title, item.status, item.hasPassword], ["t1", "publish", false]);
  // Taking the control character out makes a second item, which must not vanish.
  assert.deepEqual(codes(await read(wxr(it(1).trimEnd().replace("</item>", "<\x08/item><\x08item></item>")))), ["header", "item_malformed", "end"]);
});

test("two items whose shared boundary is gone are not one post", async (t) => {
  useDom(t);
  const boundary = "</item>\n<item>";
  const joined = await read(wxr((it(1) + it(2, { status: "private" })).replace(boundary, "") + it(3)));
  assert.deepEqual(codes(joined), ["header", "item_merged", "item", "end"]);
  assert.deepEqual([joined[1].covers, joined[1].ids], [2, [1, 2]]);
  // One repeated field is enough, whichever it is.
  for (const field of ["<wp:post_id>2</wp:post_id>", "<wp:status>x</wp:status>", "<wp:post_type>x</wp:post_type>", "<wp:post_password>x</wp:post_password>", "<content:encoded>x</content:encoded>"])
    assert.deepEqual(codes(await read(wxr(it(1, { extra: field })))), ["header", "item_merged", "end"], field);
  // Quoted in the body, or inside another element, they are not the item's own.
  const quote = it(2).trimEnd().replace(boundary, "");
  const fine = await read(wxr(it(1, { body: C(quote.replaceAll("]]>", "]]]]><![CDATA[>").replace("<item>", "")), extra: "<box><wp:post_id>9</wp:post_id></box>" })));
  assert.deepEqual(codes(fine), ["header", "item", "end"]);
});

/** How much longer `work(8 n)` takes than `work(n)`: about 8 when linear, 64 when quadratic. */
async function growth(work, n) {
  const best = async (size) => {
    let ms = Infinity;
    for (let i = 0; i < 5; i++) {
      const started = performance.now();
      await work(size);
      ms = Math.min(ms, performance.now() - started);
    }
    return ms;
  };
  await work(n);
  const small = await best(n);
  return (await best(8 * n)) / small;
}

test("cleaning and id search grow with the size, not its square", async (t) => {
  useDom(t);
  const [{ header }] = await read(sample);
  const dom = globalThis.DOMParser;
  // Only our own work is timed: the parser is stood in for by one that refuses everything.
  const refuse = class {
    parseFromString = () => ({ getElementsByTagName: () => [{ textContent: "no" }] });
  };
  const clean = async (text) => {
    globalThis.DOMParser = refuse;
    const file = fileOf(text);
    assert.equal((await readItem(file, { start: 0, end: file.size }, header)).code, "item_malformed");
    globalThis.DOMParser = dom;
  };
  const merged = async (n) => {
    const open = `<![CDATA[</item><item><![CDATA[<wp:post_id>${" ".repeat(n)}]]>`;
    assert.deepEqual((await read(wxr(it(1, { body: open }))))[1].ids, [1]);
  };
  for (const [name, work, n] of [
    ["comment openings in an instruction", (n) => clean(`&#8;<?x ${"<!--".repeat(n)} ?>`), 4000],
    ["CDATA openings", (n) => clean(`&#8;${"<![CDATA[".repeat(n)}`), 4000],
    ["instruction openings", (n) => clean(`&#8;${"<?x ".repeat(n)}`), 4000],
    ["blanks after post_id", merged, 8000],
  ]) {
    const ratio = await growth(work, n);
    t.diagnostic(`${name}: ${ratio.toFixed(1)}`);
    assert.ok(ratio < 28, `${name}: ${ratio.toFixed(1)} times longer for 8 times the size`);
  }
});
