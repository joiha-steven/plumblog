// The specimen post: one post with every element the reader draws, in six languages, seeded
// only on request (`/__seed?specimen=1`), with its pictures served by test builds. Screenshots
// and parity checks read it; this file keeps it honest (every element is really in the page).
import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";
import { quietRoutes, seedSample, startWorker } from "./harness.mjs";

let worker, browser;
before(async () => {
  worker = await startWorker();
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await worker?.stop();
});

const LANGS = [
  ["en", "/specimen"],
  ["vi", "/vi/specimen-vi"],
  ["ja", "/ja/specimen-ja"],
  ["zh-hans", "/zh-hans/specimen-zh"],
  ["ru", "/ru/specimen-ru"],
  ["el", "/el/specimen-el"],
];

test("a plain seed has no specimen", async () => {
  await seedSample(worker);
  assert.equal((await fetch(`${worker.url}/specimen`)).status, 404);
});

test("every language has every element, and its pictures load", async () => {
  await seedSample(worker, { specimen: true });
  for (const [lang, path] of LANGS) {
    const res = await fetch(`${worker.url}${path}`);
    assert.equal(res.status, 200, path);
    const html = await res.text();
    assert.match(html, new RegExp(`<html lang="${lang}"`), path);
    for (const [what, re] of [
      ["h1 to h4", /<h1[ >][\s\S]*<h2[ >][\s\S]*<h3[ >][\s\S]*<h4[ >]/],
      ["highlight and underline", /<mark[ >][\s\S]*<u[ >]/],
      ["strike", /<del>/],
      ["quote", /<blockquote>/],
      ["task list", /type="checkbox"/],
      ["nested list", /<li>[^]*?<ul>[^]*?<ul>/],
      ["wide table", /<div class="table">/],
      ["code with and without a language", /<div class="code">[\s\S]*<div class="code wide" data-lang="rust"/],
      ["inline math", /<math[^>]*>[\s\S]*<\/math>/],
      ["display math", /<span class="math-scroll"><math display="block"/],
      ["footnotes", /<section class="footnotes"/],
      ["figure with a caption", /<figure><img src="\/specimen\/figure\.svg"[^>]*><figcaption>/],
      ["wide figure", /<figure class="wide">/],
      ["full figure", /<figure class="full">/],
      ["embed", /<div class="embed" data-provider="youtube"/],
    ]) assert.match(html, re, `${path}: ${what}`);
    for (const kind of ["note", "tip", "important", "warning", "caution"]) {
      assert.ok(html.includes(`data-kind="${kind}"`), `${path}: callout ${kind}`);
    }
  }
  for (const name of ["figure", "wide", "full"]) {
    const pic = await fetch(`${worker.url}/specimen/${name}.svg`);
    assert.equal(pic.status, 200, name);
    assert.equal(pic.headers.get("content-type"), "image/svg+xml");
  }
  assert.equal((await fetch(`${worker.url}/specimen/nope.svg`)).status, 404);
});

// A wide table, picture or code block reaches past the column, where Spring draws a sidenote at
// 76rem and up. Their boxes must never intersect (the specimen has a note right before its table).
test("a breakout never runs under a sidenote", async () => {
  await seedSample(worker, { specimen: true });
  for (const [lang, path] of LANGS) {
    for (const width of [1280, 1440]) {
      const ctx = await browser.newContext({ viewport: { width, height: 900 } });
      const page = await ctx.newPage();
      try {
        await page.goto(worker.url + path, { waitUntil: "load" });
        await page.waitForSelector(".sidenote");
        const r = await page.evaluate(() => {
          const box = (e) => e.getBoundingClientRect();
          const notes = [...document.querySelectorAll(".sidenote")].filter((e) => box(e).width > 0);
          const wide = [...document.querySelectorAll(".prose > :is(figure.wide, figure.full, .table, .code.wide)")];
          const hits = [];
          for (const n of notes) for (const w of wide) {
            const a = box(n), b = box(w);
            if (a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top) hits.push(w.className || w.tagName);
          }
          // A table that fits the column stays beside a long note: no gap under its paragraph.
          const small = document.querySelector(".prose > .table:not(.wide)");
          const gap = box(small).top - box(small.previousElementSibling).bottom;
          // "Term + long definition" wraps, so it is not wide and stays inside the column.
          const plain = [...document.querySelectorAll(".prose > .table:not(.wide)")];
          const col = box(document.querySelector(".prose"));
          const inside = plain.every((t) => box(t).right <= col.right + 1);
          return { notes: notes.length, wide: wide.length, hits, gap, plain: plain.length, inside };
        });
        assert.ok(r.notes >= 2 && r.wide >= 4, `${lang} ${width}: notes ${r.notes}, breakouts ${r.wide}`);
        assert.deepEqual(r.hits, [], `${lang} at ${width}px: ${r.hits} under a sidenote`);
        assert.equal(r.plain, 2, `${lang} at ${width}px: the two short tables are not wide`);
        assert.ok(r.inside, `${lang} at ${width}px: a plain table leaves the column`);
        assert.ok(r.gap < 60, `${lang} at ${width}px: ${r.gap}px of empty column above the small table`);
      } finally {
        await ctx.close();
      }
    }
  }
});
