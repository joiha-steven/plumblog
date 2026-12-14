// The weekly backup plugin's dump (crates/worker/js/backup-*.mjs; decision 2026-12-10-weekly-backup):
// what one finished backup holds. Each restores into a fresh SQLite (keys checked at commit, as
// D1 import does) and is compared table by table with the site's D1. Small parts and runs, so the
// sample site takes many cron runs and the edits below land mid-dump.
import assert from "node:assert/strict";
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { after, describe, test } from "node:test";

import { compare, done, enable, finished, keys, PREFIX, runUntil, SMALL, START, state } from "./backup-lib.mjs";
import { r2Body, r2Row } from "./r2.mjs";
import { seedSample, startWorker } from "./harness.mjs";

describe("weekly backup: the dump", () => {
  const workers = [];
  after(async () => {
    for (const w of workers) await w.stop();
  });
  const site = async (seed = true) => {
    const w = await startWorker({ vars: SMALL });
    workers.push(w);
    if (seed) await seedSample(w);
    enable(w);
    return w;
  };

  test("an empty site: a backup that restores to the same tables", async () => {
    const w = await site(false);
    await runUntil(w, START, done);
    const b = finished(w);
    assert.match(b.text, /^-- plumblog database dump, format 1\n-- source: weekly-backup plugin\n/);
    assert.ok(b.text.endsWith("-- end of plumblog dump\n"));
    const { tables, got, want } = compare(w, b);
    for (const t of tables) assert.deepEqual(got[t], want[t], t);
    assert.equal(b.manifest.format, 1);
    assert.deepEqual(Object.keys(b.manifest).sort(), ["bytes", "finished_at", "format", "keep_applied", "parts", "rows", "run", "sequences", "site_id", "started_at", "verified"]);
    assert.equal(b.manifest.keep_applied, 4);
    assert.deepEqual(b.manifest.verified.ok, true);
  });

  test("the sample site with a huge post: several parts, rows split under 100,000 bytes, same data back", async () => {
    const w = await site();
    // Quotes, a NUL, multi-byte text and a 300 KB body: one row far over D1's statement limit.
    const body = "It's \"here\" \u00e9 \u6f22\u5b57 \u{1f642} ".repeat(15000);
    w.exec(
      `INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) ` +
        `SELECT 'post', 900, 'en', 'huge', 'draft', NULL, id, 'Huge' || char(0) || 'nul', '${body.replaceAll("'", "''")}', '<p>x</p>', 1, 1 FROM users LIMIT 1`,
    );
    await runUntil(w, START, done);
    const st = state(w);
    // A part closes once a page takes it over 6,000 bytes here: the sample's tables fit a page or two.
    assert.ok(st.last_ok.parts >= 3, `several parts: ${st.last_ok.parts}`);
    const b = finished(w);
    assert.equal(b.manifest.parts.length, st.last_ok.parts);
    assert.equal(b.manifest.bytes, b.manifest.parts.reduce((a, p) => a + p.bytes, 0));
    for (const s of b.text.split(";\n")) assert.ok(Buffer.byteLength(s) < 100_000, `a statement of ${Buffer.byteLength(s)} bytes`);
    assert.match(b.text, /^UPDATE "posts" SET "markdown" = "markdown" \|\| '/m, "the huge body goes in by UPDATE");
    const { tables, got, want } = compare(w, b);
    assert.ok(tables.includes("posts") && tables.includes("posts_fts"), tables.join());
    for (const t of tables) assert.deepEqual(got[t], want[t], t);
    for (const t of ["sessions", "login_failures", "generated_keys", "two_step_challenges"]) assert.equal(b.manifest.rows[t] ?? 0, 0, `${t} rows never travel`);
    assert.deepEqual(keys(w).filter((k) => k.endsWith("manifest.json")).length, 1);
  });

  test("a row edited and a post added mid-dump: the copy restores, the late post's links reconciled away", async () => {
    const w = await site();
    const posts = Number(w.query("SELECT count(*) n FROM posts")[0].n);
    const links = Number(w.query("SELECT count(*) n FROM post_tags")[0].n);
    assert.ok(links > 0, "the sample has tagged posts");
    // Posts are read; their tags are not yet all read.
    let t = await runUntil(w, START, (s) => s?.rows?.posts === posts);
    assert.ok((state(w).rows.post_tags ?? 0) < links, "post_tags not read yet");
    w.exec(
      "UPDATE posts SET title = 'Edited mid-dump' WHERE id = (SELECT min(id) FROM posts);" +
        "INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) " +
        "SELECT 'post', 901, 'en', 'late', 'published', 5, id, 'Late', 'late', '<p>late</p>', 5, 5 FROM users LIMIT 1;" +
        "INSERT INTO post_tags (post_id, tag_id) SELECT (SELECT id FROM posts WHERE slug = 'late'), min(id) FROM tags;",
    );
    t = await runUntil(w, t, done);
    const b = finished(w);
    assert.match(b.text, /^DELETE FROM "post_tags" WHERE "post_id" IS NOT NULL AND "post_id" NOT IN \(SELECT "id" FROM "posts"\);$/m);
    assert.ok(b.text.indexOf("-- reconcile") < b.text.indexOf("CREATE TRIGGER"), "reconcile runs before any trigger exists");
    const { copy } = compare(w, b);
    const late = Number(w.query("SELECT id FROM posts WHERE slug = 'late'")[0].id);
    assert.equal(copy.prepare("SELECT count(*) n FROM posts WHERE slug = 'late'").get().n, 0, "the late post was not read");
    assert.equal(copy.prepare(`SELECT count(*) n FROM post_tags WHERE post_id = ${late}`).get().n, 0, "its tag link was reconciled away");
    assert.equal(copy.prepare("SELECT count(*) n FROM post_tags").get().n, links, "every other link kept");
    assert.ok(b.manifest.rows.post_tags === links + 1, "the late link is counted as written, the restore warns about it");
    assert.equal(copy.prepare("PRAGMA foreign_key_check").all().length, 0);
    // crates/cli/tests/restore/site_backup.rs restores this very copy through `blog restore
    // --from-site-backup`; `BLESS=1` writes it there (fixtures/site-backup/, the run's objects).
    if (process.env.BLESS) bless(w, b.manifest);
  });
});

function bless(w, manifest) {
  const dir = new URL("./fixtures/site-backup/", import.meta.url);
  rmSync(dir, { recursive: true, force: true });
  // Flat: repo paths are lowercase, run ids are not; the manifest names the run.
  mkdirSync(dir, { recursive: true });
  for (const p of manifest.parts) writeFileSync(new URL(p.name, dir), r2Body(w, r2Row(w, `${PREFIX}${manifest.run}/${p.name}`)));
  writeFileSync(new URL("manifest.json", dir), JSON.stringify(manifest, null, 1) + "\n");
}
