// The specimen post: one post with every element the reader draws, in six languages, seeded
// only on request (`/__seed?specimen=1`), with its pictures served by test builds. Screenshots
// and parity checks read it; this file keeps it honest (every element is really in the page).
import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { seedSample, startWorker } from "./harness.mjs";

let worker;
before(async () => {
  worker = await startWorker();
});
after(async () => {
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
      ["highlight and underline", /<mark[ >][\s\S]*<u>/],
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
