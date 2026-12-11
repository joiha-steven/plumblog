// A post with more than 100 approved comments: its page shows the newest 100 and links to the older
// ones at /<slug>/comments/N, server-rendered (no script) and cacheable like any page. Real Worker
// over HTTP, local D1: the OFFSET of the store query is D1's, which the in-memory test cannot prove.
import assert from "node:assert/strict";
import { after, before, describe, test } from "node:test";

import { seedSample, startWorker } from "./harness.mjs";

describe("comment pages", () => {
  let w;
  let slug;

  /** The numbers n of the comment bodies "<p>c{n}x</p>" on a page, in page order. */
  const shown = (html) => [...html.matchAll(/<p>c(\d+)x<\/p>/g)].map((m) => Number(m[1]));
  const page = async (path) => {
    const res = await fetch(`${w.url}${path}`, { redirect: "manual" });
    return { status: res.status, html: await res.text(), location: res.headers.get("location") };
  };

  before(async () => {
    w = await startWorker();
    await seedSample(w);
    const post = w.query("SELECT id, slug FROM posts WHERE status = 'published' AND lang = (SELECT value_json FROM settings WHERE key = 'site_lang') ORDER BY id LIMIT 1")[0] ?? w.query("SELECT id, slug FROM posts WHERE status = 'published' ORDER BY id LIMIT 1")[0];
    slug = post.slug;
    const rows = [];
    for (let i = 1; i <= 250; i++) rows.push(`(${post.id}, 'A', 'c${i}', '<p>c${i}x</p>', 'approved', ${1_700_000_000_000 + i})`);
    w.exec(`INSERT INTO comments (post_id, author_name, body, body_html, status, created_at) VALUES ${rows.join(",")}`);
    // Pages are cached by content version: a direct insert does not bump it, so ask for a fresh one.
    w.exec("UPDATE site SET content_version = content_version + 1");
  });
  after(async () => {
    await w?.stop();
  });

  test("the post's page holds the newest 100 and links to the older ones", async () => {
    const { status, html } = await page(`/${slug}`);
    assert.equal(status, 200);
    assert.deepEqual(shown(html), Array.from({ length: 100 }, (_, i) => 151 + i));
    assert.match(html, new RegExp(`<a rel="next" href="/${slug}/comments/2">`));
    assert.doesNotMatch(html, />Newer comments</);
  });

  test("the next pages go back 100 at a time, every comment once, and the last has no older link", async () => {
    const seen = [];
    for (const [n, count] of [[2, 100], [3, 50]]) {
      const { status, html } = await page(`/${slug}/comments/${n}`);
      assert.equal(status, 200, `page ${n}`);
      const got = shown(html);
      assert.equal(got.length, count, `page ${n}`);
      assert.match(html, />Newer comments</, `newer link on page ${n}`);
      assert.match(html, new RegExp(`rel="canonical" href="[^"]*/${slug}"`), `page ${n} names the post as its canonical`);
      assert.equal(/>Older comments</.test(html), n === 2, `older link on page ${n}`);
      seen.unshift(...got);
    }
    assert.deepEqual(seen, Array.from({ length: 150 }, (_, i) => 1 + i), "comments 1..150 once each");
  });

  test("the sitemap lists the post, never its comment pages", async () => {
    const { html } = await page("/sitemap.xml");
    assert.match(html, new RegExp(`/${slug}</loc>`));
    assert.doesNotMatch(html, /\/comments\//);
  });

  test("page 1 is the post, and a page past the last or an empty one is a 404", async () => {
    const one = await page(`/${slug}/comments/1`);
    assert.equal(one.status, 301);
    assert.equal(new URL(one.location, w.url).pathname, `/${slug}`);
    assert.equal((await page(`/${slug}/comments/4`)).status, 404);
    assert.equal((await page(`/${slug}/comments/0`)).status, 404);
  });
});
