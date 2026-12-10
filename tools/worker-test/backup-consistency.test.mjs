// What a weekly backup made while writers work restores to (decision 2026-12-10-weekly-backup,
// "What a restore gives"): posts, tags, tag links and comments are edited, deleted and added
// between the cron runs that copy them. The copy must import with every foreign key holding
// (D1 import checks them at the end, so one orphan fails all of it) and serve its pages.
import assert from "node:assert/strict";
import { copyFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { after, describe, test } from "node:test";

import { compare, done, enable, finished, runUntil, SMALL, START, state } from "./backup-lib.mjs";
import { d1File, seedSample, startWorker } from "./harness.mjs";

const POST = (slug, group) =>
  "INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) " +
  `SELECT 'post', ${group}, 'en', '${slug}', 'published', 5, id, '${slug}', '${slug}', '<p>${slug}</p>', 5, 5 FROM users ORDER BY id LIMIT 1;`;
const COMMENT = (slug, name) =>
  `INSERT INTO comments (post_id, author_name, body, status, created_at) SELECT id, '${name}', 'hi', 'approved', 7 FROM posts WHERE slug = '${slug}';`;
const LINK = (slug) => `INSERT INTO post_tags (post_id, tag_id) SELECT (SELECT id FROM posts WHERE slug = '${slug}'), max(id) FROM tags;`;

describe("weekly backup: a copy made while the site changes", () => {
  const workers = [];
  after(async () => {
    for (const w of workers) await w.stop();
  });

  test("edits, deletes and additions between cron runs: the copy imports with every key holding and serves its pages", async () => {
    const w = await startWorker({ vars: SMALL });
    workers.push(w);
    await seedSample(w);
    w.exec(POST("early", 801) + LINK("early") + COMMENT("early", "a") + POST("doomed", 802) + LINK("doomed") + COMMENT("doomed", "b"));
    enable(w);
    const posts = Number(w.query("SELECT count(*) n FROM posts")[0].n);
    // While the first tables are read: a tag added, a post edited.
    let t = await runUntil(w, START, (s) => s?.part_no >= 1);
    w.exec("INSERT INTO tags (slug, name) VALUES ('late-tag', 'Late tag'); UPDATE posts SET title = 'Edited early' WHERE slug = 'early';");
    // Posts read, their links and comments not yet: delete one post (its links and comments
    // cascade), add another with a link and a comment, edit and delete tags, add a comment.
    t = await runUntil(w, t, (s) => s?.rows?.posts >= posts);
    w.exec(
      "DELETE FROM posts WHERE slug = 'doomed';" +
        POST("late", 803) +
        LINK("late") +
        COMMENT("late", "c") +
        COMMENT("early", "d") +
        "UPDATE tags SET name = 'Renamed' WHERE slug = 'late-tag';" +
        "DELETE FROM tags WHERE id = (SELECT min(id) FROM tags);",
    );
    t = await runUntil(w, t, done);
    const b = finished(w);
    const { copy } = compare(w, b);
    assert.deepEqual(copy.prepare("PRAGMA foreign_key_check").all(), [], "no orphan row");
    const one = (sql) => copy.prepare(sql).get()?.n;
    assert.equal(one("SELECT count(*) n FROM posts WHERE slug = 'late'"), 0, "added after posts were read: missing");
    assert.equal(one("SELECT count(*) n FROM posts WHERE slug = 'doomed'"), 1, "deleted after it was read: back");
    assert.equal(one("SELECT count(*) n FROM comments WHERE author_name IN ('b', 'c')"), 0, "the comments of both are gone");
    assert.equal(one("SELECT count(*) n FROM comments WHERE author_name = 'd'"), 1, "a comment on a copied post stays");
    assert.equal(one("SELECT count(*) n FROM posts WHERE title = 'Edited early'"), 1);
    assert.equal(one("SELECT count(*) n FROM settings WHERE key = 'weekly_backup'"), 0, "the job's own state never travels");

    // Serve the restored database: a new site's D1 file replaced by the copy.
    const file = join(w.state, "restored.sqlite");
    copy.exec(`VACUUM INTO '${file}'`);
    const blank = await startWorker();
    await blank.stop({ keepState: true });
    const target = d1File(blank.state);
    for (const x of ["-wal", "-shm"]) rmSync(target + x, { force: true });
    copyFileSync(file, target);
    const r = await startWorker({ state: blank.state });
    workers.push(r);
    const home = await fetch(`${r.url}/`);
    const html = await home.text();
    assert.equal(home.status, 200);
    const links = [...new Set([...html.matchAll(/href="(\/[^"#?]*)"/g)].map((m) => m[1]))].filter((p) => !p.startsWith("/admin")).slice(0, 20);
    assert.ok(links.length > 3, links.join());
    for (const p of [...links, "/feed.xml", "/sitemap.xml", "/en/doomed", "/en/early"]) {
      const res = await fetch(`${r.url}${p}`);
      await res.arrayBuffer();
      assert.ok(res.status < 500, `${p}: ${res.status}`);
    }
  });
});
