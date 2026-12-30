// The scanner of WordPress exports (web/admin/src/import/scan.ts): ranges, limits, bad files, cancel.
import assert from "node:assert/strict";
import { test } from "node:test";
import { setFlagsFromString } from "node:v8";
import { runInNewContext } from "node:vm";
import { scan } from "../../web/admin/src/import/scan.ts";
import { C, all, fileOf, it, sample, wxr } from "./import-help.mjs";

const bytes = new TextEncoder().encode(sample);
const cut = (range) => new TextDecoder("utf-8", { fatal: true }).decode(bytes.subarray(range.start, range.end));
const rss = (inner) => `<?xml version="1.0"?>\n<rss version="2.0"><channel><title>T</title>${inner}</channel></rss>`;
const codes = (events) => events.map((e) => e.code ?? e.kind);
const run = (text, opts, size) => all(scan(fileOf(text, size), opts));

test("the same ranges whatever the chunk size", async () => {
  const want = await run(sample, {}, 65536);
  assert.deepEqual(want.map((e) => e.kind), ["header", "item", "item", "item", "end"]);
  assert.equal(want.at(-1).code, null);
  const [header, ...items] = want.slice(0, -1).map((e) => cut(e.range));
  assert.ok(header.startsWith("\n<?xml") && header.trimEnd().endsWith("</items-note>"));
  for (const item of items) assert.match(item, /^<item[\s>][\s\S]*<\/item ?>$/);
  assert.deepEqual(items.map((s) => /<wp:post_id>(\d+)/.exec(s)[1]), ["11", "12", "13"]);
  for (const size of [1, 2, 3, 7]) assert.deepEqual(await run(sample, {}, size), want, `chunks of ${size}`);
});

test("a real Blob works, and a byte order mark is fine", async () => {
  const events = await all(scan(new Blob(["\ufeff", sample.trimStart()])));
  assert.deepEqual(codes(events), ["header", "item", "item", "item", "end"]);
});

test("files that are not an export say why", async () => {
  for (const [name, text, want] of [
    ["empty file", "", ["not_xml"]],
    ["text", "hello <item></item>", ["not_xml"]],
    ["zip", new Uint8Array([0x50, 0x4b, 3, 4, 0x3c]), ["not_xml"]],
    ["UTF-16", new Uint8Array([0xff, 0xfe, 0x3c, 0, 0x72, 0]), ["not_xml"]],
    ["web page", "<!doctype html><html><item></item></html>", ["not_wxr"]],
    ["empty export", rss(""), ["header", "empty"]],
    ["a DOCTYPE before the root", rss("").replace("\n", "<!DOCTYPE rss [ <!ELEMENT item ANY> ]>"), ["header", "empty"]],
    ["cut in the header", rss("").slice(0, 60), ["truncated"]],
  ]) {
    for (const size of [1, 65536]) assert.deepEqual(codes(await run(text, {}, size)), want, name);
  }
});

test("a file cut at any byte keeps the items already read and says truncated", async () => {
  const full = await run(sample);
  const lastClose = sample.lastIndexOf("</rss>");
  const end = new TextEncoder().encode(sample.slice(0, lastClose)).length + "</rss>".length;
  const from = new TextEncoder().encode(sample.slice(0, sample.indexOf("<channel>"))).length;
  for (let at = from; at < end; at++) {
    const got = await run(bytes.slice(0, at));
    assert.equal(got.at(-1).code, "truncated", `cut at ${at}`);
    const whole = full.filter((e) => e.kind === "item" && e.range.end <= at);
    assert.deepEqual(got.filter((e) => e.kind === "item" || e.kind === "issue"), whole, `cut at ${at}`);
  }
});

test("an item that lost a tag is reported, the good ones around it stay", async () => {
  const good = "<item><a>1</a></item>";
  for (const [name, broken] of [
    ["no end tag", "<item><a>2</a>"],
    ["damaged start tag", "<itm><a>2</a></item>"],
    ["missing quote", "<item><a b=\"2></a>"],
    ["stray signs", "<item>1 < 2, it's <3"],
  ]) {
    const text = rss(good + broken + good);
    for (const size of [1, 65536]) {
      const got = await run(text, {}, size);
      assert.deepEqual(codes(got).slice(0, 4), ["header", "item", "item_broken", "item"], name);
      assert.deepEqual(got.slice(1, 4).map((e) => e.index), [0, 1, 2], name);
      assert.equal(got.at(-1).code, null, name);
      assert.equal(text.slice(got[2].range.start, got[2].range.end), broken, name);
    }
  }
});

test("over the size limits: the item is skipped, a header stops the read", async () => {
  const big = `<item>${"x".repeat(200)}</item>`;
  const got = await run(rss(`<item>a</item>${big}<item>b</item>`), { maxItemBytes: 100 }, 7);
  assert.deepEqual(codes(got), ["header", "item", "item_too_large", "item", "end"]);
  assert.equal(got[2].range.end - got[2].range.start, big.length);
  assert.deepEqual(codes(await run(rss("x".repeat(500)), { maxHeaderBytes: 100 }, 7)), ["header_too_large"]);
  assert.deepEqual(codes(await run(rss("x".repeat(500) + big), { maxHeaderBytes: 100 })), ["header_too_large"]);
});

test("cancel between items and between chunks; progress counts bytes", async () => {
  const seen = [];
  await run(sample, { onProgress: (read, total) => seen.push([read, total]) }, 1000);
  assert.deepEqual(seen[0], [1000, bytes.length]);
  assert.deepEqual(seen.at(-1), [bytes.length, bytes.length]);
  assert.ok(seen.every(([read], i) => i === 0 || read >= seen[i - 1][0]));

  const items = new AbortController();
  const got = [];
  for await (const e of scan(fileOf(sample), { signal: items.signal })) {
    got.push(e);
    if (e.kind === "item") items.abort();
  }
  assert.deepEqual(codes(got), ["header", "item", "cancelled"]);

  const chunks = new AbortController();
  let last = 0;
  const onProgress = (read) => ((last = read), chunks.abort());
  assert.deepEqual(codes(await run(sample, { signal: chunks.signal, onProgress }, 10)), ["cancelled"]);
  assert.equal(last, 10);
});

test("a file that cannot be read says so, and stopping early lets go of it", async () => {
  const failing = { size: 9, slice: () => new Blob([]), stream: () => new ReadableStream({ pull: () => Promise.reject(new Error("gone")) }) };
  const [end] = await all(scan(failing));
  assert.deepEqual([end.code, end.detail], ["unreadable", "Error: gone"]);

  let cancelled = false;
  const file = { ...fileOf(sample), stream: () => new ReadableStream({ pull: (c) => c.enqueue(bytes.slice()), cancel: () => void (cancelled = true) }) };
  for await (const e of scan(file)) if (e.kind === "item") break;
  assert.ok(cancelled);
});

test("100 MB: the scanner keeps no more than the chunk being read", async (t) => {
  setFlagsFromString("--expose-gc");
  const gc = runInNewContext("gc");
  const MB = 1024 * 1024;
  const encode = (s) => new TextEncoder().encode(s);
  const open = encode("<item><content:encoded><![CDATA[");
  const close = encode("]]></content:encoded></item>");
  // 60 items of 1 MB, then one of 40 MB, which is over the limit.
  const plan = [encode(rss("").split("</channel>")[0])];
  for (const size of [...Array(60).fill(1), 40]) plan.push(open, ...Array(size * 16).fill(null), close);
  plan.push(encode("</channel></rss>"));
  const filler = encode("<p>]] > </item> --></p>\n".repeat(2731)).subarray(0, 65536);
  let live = [];
  let peak = 0;
  let total = 0;
  let next = 0;
  const stream = () =>
    new ReadableStream(
      {
        async pull(c) {
          if (next === plan.length) return c.close();
          const chunk = (plan[next++] ?? filler).slice();
          total += chunk.length;
          live.push(new WeakRef(chunk));
          c.enqueue(chunk);
          if (next % 50 === 0) {
            // A new turn: a WeakRef holds its target until the current one ends.
            await new Promise((r) => setImmediate(r));
            gc();
            live = live.filter((ref) => ref.deref());
            peak = Math.max(peak, live.length);
          }
        },
      },
      { highWaterMark: 0 },
    );
  const started = performance.now();
  const got = await all(scan({ size: 0, slice: () => new Blob([]), stream }));
  t.diagnostic(`${(total / MB).toFixed(0)} MB in ${Math.round(performance.now() - started)} ms, ${peak} chunks alive at most`);
  assert.ok(total > 100 * MB);
  assert.equal(got.filter((e) => e.kind === "item").length, 60);
  assert.deepEqual(codes(got.slice(-2)), ["item_too_large", "end"]);
  assert.equal(got.at(-1).code, null);
  // The one just handed over, the one before it, and one the engine may not have let go of yet.
  assert.ok(peak > 0 && peak <= 3, `${peak} chunks alive`);
});

/** Items as their post ids, issues as their codes, the same for every chunk size. */
async function outline(text) {
  const tell = async (size) =>
    (await run(text, {}, size)).slice(1).map((e) => (e.kind === "item" ? Number(/<wp:post_id>(\d+)/.exec(text.slice(e.range.start, e.range.end))?.[1]) : e.code));
  const want = await tell(65536);
  for (const size of [1, 2, 3, 7, 100]) assert.deepEqual(await tell(size), want, `chunks of ${size}`);
  return want;
}

test("a stray sign or an unclosed comment costs its own item only", async () => {
  const around = (item) => wxr(it(1) + item + it(3) + it(4));
  const php = around(it(2, { title: "a <?php b" }));
  for (const [name, text, want] of [
    ["<!", around(it(2, { title: "a <! b" })), [1, 2, 3, 4, null]],
    ["<!-", around(it(2, { title: "a <!- b" })), [1, 2, 3, 4, null]],
    ["<?", around(it(2, { title: "a <? b" })), [1, 2, 3, 4, null]],
    ["<?php, never closed", php, [1, "item_broken", 3, 4, null]],
    ["<?php, closed in a later post", php.replace("b4", "<p>x</p><?php y ?> z"), [1, "item_broken", 3, 4, null]],
    ["<!--, no other comment", around(it(2, { title: "a <!-- b" })), [1, "item_broken", 3, 4, null]],
    ["<!--, then a post with block comments", around(it(2, { title: "a <!-- b" })).replace("b4", "<!-- wp:p --><p>"), [1, "item_broken", 3, 4, null]],
    ["<!--, then a post with only -->", around(it(2, { title: "a <!-- b" })).replace("b4", "x --> y"), [1, "item_broken", 3, 4, null]],
    ["<!-- between items", wxr(`${it(1)}<!-- a ${it(3, { body: C("<!-- wp:p --><p>") })}${it(4)}`), [1, "item_broken", 3, 4, null]],
    ["<!-- between items, at the end", wxr(`${it(1)}<!-- a ${it(3)}`), [1, "item_broken", 3, null]],
    // The next item's start is hidden by the damage to this one's end tag.
    ["<!-- in the end tag", around(it(2).replace("</item>", "</i<!--tem>")).replace("b4", "x --> y"), [1, "item_broken", 3, 4, null]],
    ["<!-- in the last item", wxr(it(1) + it(2, { title: "a <!-- b" })), [1, "item_broken", null]],
    ["many of each", wxr(Array.from({ length: 9 }, (_, i) => it(i, { title: ["<?a", "<!-- a", "<! a"][i % 3] })).join("") + it(9, { body: C("?>") })),
      ["item_broken", "item_broken", 2, "item_broken", "item_broken", 5, "item_broken", "item_broken", 8, 9, null]],
  ])
    assert.deepEqual(await outline(text), want, name);
});

test("an unclosed comment or instruction between items loses none of the posts after it", async () => {
  for (const [open, body] of [["<!-- a ", "x --> <b>y</b>"], ["<?php a ", "x ?> <b>y</b>"], ["<?php a ", "?></item>"]]) {
    const rest = it(2) + it(3) + it(4, { body: C(body) }) + it(5);
    assert.deepEqual(await outline(wxr(it(1) + open + rest)), [1, "item_broken", 2, 3, 4, 5, null], open + body);
    // Straight after the header, whose own content stays whole.
    const text = wxr(open + rest, "<wp:tag><wp:tag_slug>a</wp:tag_slug></wp:tag>");
    assert.deepEqual(await outline(text), ["item_broken", 2, 3, 4, 5, null], open + body);
    const [header] = await run(text);
    assert.ok(text.slice(0, header.range.end).endsWith("</wp:tag>"), open + body);
  }
});

test("a file cut inside a good comment does not turn what it quotes into items", async () => {
  const text = wxr(`${it(1)}<!-- ${it(9)} -->`);
  assert.deepEqual(await outline(text.slice(0, text.indexOf(" -->"))), [1, "truncated"]);
});

test("in a well-formed export, comments and instructions hide what they quote", async () => {
  const quote = "</item> <item><wp:post_id>9</wp:post_id></item> <![CDATA[ </channel></rss>";
  for (const hidden of [`<!-- ${quote} -->`, `<!-- - -> ${quote} -->`, `<?x ${quote} ?>`]) {
    assert.deepEqual(await outline(wxr(it(1) + hidden + it(2) + hidden, hidden)), [1, 2, null], hidden);
    assert.deepEqual(await outline(wxr(`${it(1)}${hidden}<x>words</x>${it(2)}`)), [1, "item_broken", 2, null], hidden);
    // Inside an item it cannot be told from an unclosed one that ran on: reported, not dropped.
    assert.deepEqual(await outline(wxr(it(1) + it(2, { extra: hidden }) + it(3))), [1, "item_merged", 3, null], hidden);
  }
});

test("a CDATA section ends at ]]> only, however many brackets come before", async () => {
  for (const body of [C("x]"), C("x]]"), C("a]></item><item>"), C("a]]></item>".replace("]]>", "] ]>"))])
    assert.deepEqual(await outline(wxr(it(1, { body }) + it(2))), [1, 2, null], body);
});

test("an unclosed CDATA section that reaches the next item is reported with its item count", async () => {
  const open = "<![CDATA[secret";
  for (const [name, text, codes, covers] of [
    ["one post", wxr(it(1) + it(2, { body: open }) + it(3) + it(4)), [1, "item_merged", 4, null], 2],
    ["over posts without CDATA", wxr(it(2, { body: open }) + it(3, { body: "x" }) + it(4) + it(5)), ["item_merged", 5, null], 3],
    ["to the end of the file", wxr(it(1) + it(2, { body: open }) + it(3, { body: "x" })), [1, "item_merged", "truncated"], 2],
  ]) {
    assert.deepEqual(await outline(text), codes, name);
    const merged = (await run(text)).find((e) => e.code === "item_merged");
    assert.equal(merged.covers, covers, name);
  }
  const text = wxr(it(2, { body: open }) + it(3));
  assert.deepEqual(codes(await run(text, { maxItemBytes: 50 })), ["header", "item_merged", "end"], "not lost under item_too_large");
});

test("a damaged first item costs that item only", async () => {
  const first = it(1);
  for (const [name, broken] of [
    ["misspelled start", first.replace("<item>", "<itm>")],
    ["both misspelled", first.replace("<item>", "<itm>").replace("</item>", "</itm>")],
    ["start gone", first.replace("<item>", "")],
    ["no <", first.replace("<item>", "item>")],
    ["no >", first.replace("<item>", "<item")],
    ["a space", first.replace("<item>", "< item>")],
    ["and a stray sign", first.replace("<item>", "<itm>").replace("t1", "1 < 2")],
  ]) {
    const text = wxr(broken + it(2) + it(3), "<wp:tag><wp:tag_slug>a</wp:tag_slug></wp:tag>");
    assert.deepEqual(await outline(text), ["item_broken", 2, 3, null], name);
    const [header, issue] = await run(text);
    const kept = text.slice(0, header.range.end);
    assert.ok(kept.includes("</wp:tag>") && !kept.includes("post_id") && !/<\s*ite?m/.test(kept), name);
    assert.equal(issue.range.start, header.range.end, name);
  }
});

test("anything else between items is an issue; blanks and comments are not", async () => {
  const bothGone = it(2).replace("<item>", "<itm>").replace("</item>", "</itm>");
  for (const junk of ["words", "<x/>", C("words"), bothGone, "< "]) {
    assert.deepEqual(await outline(wxr(it(1) + junk + it(3))), [1, "item_broken", 3, null], junk);
    assert.deepEqual(await outline(wxr(it(1) + junk)), [1, "item_broken", null], junk);
  }
  for (const junk of ["words", C("words"), bothGone]) assert.deepEqual(await outline(wxr(junk + it(3))), ["item_broken", 3, null], junk);
  assert.deepEqual(await outline(wxr(`${it(1)}\n\t<!-- fine -->\n${it(2)}`)), [1, 2, null]);
});

test("the last item without its end tag, and an empty one", async () => {
  assert.deepEqual(await outline(wxr(it(1) + it(2).replace("</item>", ""))), [1, "item_broken", null]);
  const text = wxr(`${it(1)}<item/>${it(2)}`);
  const got = await run(text);
  assert.deepEqual(codes(got), ["header", "item", "item", "item", "end"]);
  assert.equal(text.slice(got[2].range.start, got[2].range.end), "<item/>");
});

test("going back stays linear with thousands of unclosed parts", async () => {
  for (const [title, last] of [["<?php", "?>"], ["<?php", "x"], ["<!-- a", "x"], ["<!-- a", "<!-- b -->"], ["<!-- a", "-->"]]) {
    const text = wxr(Array.from({ length: 5000 }, (_, i) => it(i, { title })).join("") + it(5000, { body: C(last) }));
    const file = fileOf(text, 4096);
    let bytesRead = 0;
    const counted = (f) => ({ ...f, stream: () => f.stream().pipeThrough(new TransformStream({ transform: (c, out) => ((bytesRead += c.length), out.enqueue(c)) })) });
    const got = await all(scan({ ...counted(file), slice: (a) => counted(fileOf(text.slice(a), 4096)) }));
    assert.deepEqual([got.length, got.filter((e) => e.code === "item_broken").length, got.at(-1).code], [5003, 5000, null], title);
    // Going back to a nearby item reads a chunk again, so the bound is in passes over the file.
    assert.ok(bytesRead < 4 * text.length, `${title}: ${bytesRead} of ${text.length}`);
  }
});
