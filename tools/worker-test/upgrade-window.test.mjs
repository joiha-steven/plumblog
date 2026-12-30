// The update window (#684): from `migrate` until the new version takes over (and after a
// rollback) the previous release's Worker serves this tree's schema. For each release pinned in
// fixtures/upgrade/releases.json: its own `blog setup` makes the site against the CLI tests' fake
// Cloudflare API, its Worker gets the golden sample (fixtures/upgrade/site.json); snapshot. Then
// this tree's real migrations are applied to that D1 (what `blog deploy` and the admin updater
// run first) and the release's Worker serves it again: readers must get the same site item for
// item and never a 5xx, and the owner and a reader must still write through it: a post, a
// setting, media on the post, a tag, a redirect, a comment, and a delete. A migration
// that drops, renames or tightens what the release reads fails here even when
// scripts/check-migrations-additive is told it is fine.
import assert from "node:assert/strict";
import { readdirSync, rmSync } from "node:fs";
import { after, before, describe, test } from "node:test";

import { diff, packagesAppeared, report, snapshot, tableDiff, tableDigests } from "./golden-check.mjs";
import { BACKFILLED, RELEASES, UPGRADE_ADDS, assertOnlyPluginsAdded, buildHeadCli, fakeCloudflare, released, setUpSite, startRelease, turnedOn } from "./golden-release.mjs";
import { SITE, buildSite, client, signIn, siteVars, turnstileStub, uploadMedia } from "./golden-site.mjs";
import { d1Query, makeStateDir, wrangler } from "./harness.mjs";

const setOrigin = (url) => `UPDATE settings SET value_json = '${JSON.stringify(url)}' WHERE key = 'origin';`;
const siteIdOf = (dir) => JSON.parse(d1Query(dir, "SELECT value_json FROM settings WHERE key = 'site_id'")[0].value_json);
const hasPackages = (dir) => d1Query(dir, "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'packages'").length > 0;
// What in the Worker's own output means the schema broke under it.
const SCHEMA_TROUBLE = /no such (column|table)|SQLITE_(ERROR|CONSTRAINT)|D1_ERROR|constraint failed|panicked/i;
const head = buildHeadCli();
const rows = (dir, sql) => d1Query(dir, sql).length;
// What `migrate` alone may change in the release's tables (filled from a run; each says why).
// `plugins` and `site` join them for a release without a default-on migration (DEFAULT_ON).
const WINDOW_TABLES = {
  d1_migrations: "this tree's migrations are recorded",
};

for (const release of RELEASES) {
  describe(`v${release.version}'s Worker on this tree's migrations`, () => {
    let stub, rel, stateDir, fake, site, first, old, built, beforeSnap, windowSnap, siteId, applied, api, post, media, tag, tablesBefore, tablesAfter, idsBefore, pluginsBefore, siteBefore;

    before(async () => {
      stub = await turnstileStub();
      rel = await released(release);
      stateDir = makeStateDir();
      fake = await fakeCloudflare(head.fake, stateDir.dir, rel.bundle);
      site = setUpSite(rel, fake, SITE.domain);
      const vars = siteVars((await fake.dump()).secrets.plumblog, stub);
      first = await startRelease(rel, stateDir.dir, vars, setOrigin);
      siteId = siteIdOf(stateDir.dir);
      built = { siteId, ...(await buildSite(first, { code: site.code, siteId, packages: hasPackages(stateDir.dir) })) };
      beforeSnap = await snapshot({ state: stateDir.dir, url: first.url });
      await first.stop({ keepState: true });
      first = null;
      tablesBefore = tableDigests(stateDir.dir);
      pluginsBefore = d1Query(stateDir.dir, "SELECT * FROM plugins");
      siteBefore = d1Query(stateDir.dir, "SELECT * FROM site")[0];
      idsBefore = Object.fromEntries(Object.entries(BACKFILLED).map(([t, b]) => [t, d1Query(stateDir.dir, b.from).map((r) => r.k)]));
      // This tree's migrations on the release's D1, as the update's `migrate` step runs them.
      wrangler(["d1", "migrations", "apply", "DB", "--local", "--persist-to", stateDir.dir]);
      // Over the release's columns: one gone or renamed fails that test alone, not the rest.
      try {
        tablesAfter = tableDigests(stateDir.dir, Object.fromEntries(Object.entries(tablesBefore).map(([n, t]) => [n, t.columns])));
      } catch (err) {
        tablesAfter = err;
      }
      applied = d1Query(stateDir.dir, "SELECT name FROM d1_migrations ORDER BY id").map((r) => r.name);
      old = await startRelease(rel, stateDir.dir, vars, setOrigin);
      windowSnap = await snapshot({ state: stateDir.dir, url: old.url });
    });
    after(async () => {
      await first?.stop();
      await old?.stop();
      fake?.close();
      stateDir?.remove();
      rel?.remove();
      if (site) rmSync(site.dir, { recursive: true, force: true });
      stub?.close();
    });

    test("this tree's migrations all ran on the release's database", () => {
      const mine = readdirSync(new URL("../../migrations", import.meta.url)).filter((f) => f.endsWith(".sql")).sort();
      assert.deepEqual(applied, mine);
    });

    test("the migrations change only the tables they say, and new tables start empty", () => {
      assert.ok(!(tablesAfter instanceof Error), `a column the release had is gone: ${tablesAfter.message}`);
      const changed = tableDiff(tablesBefore, tablesAfter).filter((l) => !/^\w+: \(none\) -> 0 rows$/.test(l) && !(l.split(":")[0] in BACKFILLED));
      for (const [n, b] of Object.entries(BACKFILLED)) {
        if (n in tablesBefore) continue; // the release already has the table: nothing to backfill
        assert.ok(idsBefore[n].length > 0, `${n}: the release's site has rows to backfill from, or the check proves nothing`);
        assert.deepEqual(d1Query(stateDir.dir, b.rows).map((r) => r.k), idsBefore[n], `${n}: ${b.why}, exactly those`);
      }
      console.log(`# tables changed by migrate: ${changed.join("; ") || "none"}`);
      // Right after a release the tree has no migrations the release lacks: nothing changes.
      const newer = readdirSync(new URL("../../migrations", import.meta.url)).filter((f) => f.endsWith(".sql")).length > readdirSync(rel.bundle.migrations).filter((f) => f.endsWith(".sql")).length;
      const pluginsOn = turnedOn(rel.bundle.migrations);
      const expected = [...Object.keys(WINDOW_TABLES), ...(pluginsOn.length ? ["plugins", "site"] : [])];
      assert.deepEqual(changed.map((l) => l.split(":")[0]).sort(), newer ? expected.sort() : []);
      if (!pluginsOn.length) return;
      assertOnlyPluginsAdded(pluginsBefore, d1Query(stateDir.dir, "SELECT * FROM plugins"), pluginsOn);
      const siteAfter = d1Query(stateDir.dir, "SELECT * FROM site")[0];
      for (const [k, v] of Object.entries(siteBefore)) if (!["content_version", "version_mark"].includes(k)) assert.deepEqual(siteAfter[k], v, `site.${k}`);
    });

    test("readers get the release's site item for item, never a 5xx", () => {
      const lines = diff(beforeSnap, windowSnap, UPGRADE_ADDS);
      console.log(report(`v${release.version}'s Worker, before -> on this tree's schema`, beforeSnap, lines));
      assert.deepEqual(lines, []);
      assert.deepEqual(packagesAppeared(beforeSnap, windowSnap), [], "no package appears");
      const statuses = Object.values(windowSnap).filter((o) => "reader_status" in o).map((o) => o.reader_status);
      console.log(`# reader statuses: ${[...new Set(statuses)].join(", ")} over ${statuses.length} pages and feeds`);
      assert.ok(statuses.length > 0 && statuses.every((s) => s < 500), JSON.stringify(statuses));
    });

    // Writes through the release's Worker, one test per kind of table 0039's triggers watch (and
    // the posts and comments delete triggers), in order: each builds on the one before.
    test("the owner publishes and edits a post", async () => {
      api = client(old, await signIn(old, siteId));
      const lang = SITE.settings.site_lang;
      post = (await api.ok("POST", "/api/v1/posts", { body: { kind: "post", lang, slug: "mid-update", title: "Mid-update", markdown: "Written while the update runs.", status: "published", comments_enabled: true, client_id: crypto.randomUUID() } })).json;
      assert.equal((await fetch(`${old.url}/mid-update`)).status, 200, "the new post reads");
      post = (await api.ok("PATCH", `/api/v1/posts/${post.id}`, { body: { expected_version: post.version, markdown: "Written while the update runs, then edited." } })).json;
    });

    test("the owner saves a setting", async () => {
      await api.ok("PUT", "/api/v1/settings/site_title", { body: { value: "Mid-update title" } });
      assert.match(await (await fetch(`${old.url}/`)).text(), /Mid-update title/);
    });

    test("the owner uploads media and attaches it to the post", async () => {
      media = await uploadMedia(api, { jpeg_header: true, name: "window.jpg", mime: "image/jpeg", width: 1024, height: 768, alt: "A window" });
      post = (await api.ok("PATCH", `/api/v1/posts/${post.id}`, { body: { expected_version: post.version, cover_media_id: media.id, markdown: `With a photo.\n\n![A window](${media.src})` } })).json;
      assert.equal(rows(stateDir.dir, `SELECT 1 FROM post_media WHERE post_id = ${post.id} AND media_id = ${media.id}`), 1, "post_media links them");
      await api.ok("PATCH", `/api/v1/media/${media.id}`, { body: { alt: "An open window" } });
      assert.equal(d1Query(stateDir.dir, `SELECT alt FROM media WHERE id = ${media.id}`)[0].alt, "An open window");
    });

    test("the owner tags the post", async () => {
      tag = (await api.ok("POST", "/api/v1/tags", { body: { slug: "mid-update", name: "Mid-update" } })).json;
      post = (await api.ok("PATCH", `/api/v1/posts/${post.id}`, { body: { expected_version: post.version, tags: [tag.id] } })).json;
      assert.equal(rows(stateDir.dir, `SELECT 1 FROM post_tags WHERE post_id = ${post.id} AND tag_id = ${tag.id}`), 1);
      assert.equal((await fetch(`${old.url}/tag/mid-update`)).status, 200, "the tag page reads");
      tag = (await api.ok("PATCH", `/api/v1/tags/${tag.id}`, { body: { name: "Mid-update, renamed" } })).json;
      assert.equal(d1Query(stateDir.dir, `SELECT name FROM tags WHERE id = ${tag.id}`)[0].name, "Mid-update, renamed");
    });

    test("the owner makes a series, renames it and puts the post in it", async () => {
      const series = (await api.ok("POST", "/api/v1/series", { body: { slug: "mid-update-series", title: "Mid-update series" } })).json;
      await api.ok("PATCH", `/api/v1/series/${series.id}`, { body: { title: "Mid-update series, renamed" } });
      post = (await api.ok("PATCH", `/api/v1/posts/${post.id}`, { body: { expected_version: post.version, series_id: series.id, series_position: 1 } })).json;
      assert.equal(d1Query(stateDir.dir, `SELECT series_id FROM posts WHERE id = ${post.id}`)[0].series_id, series.id);
    });

    test("the owner turns a plugin off and on, and saves a theme option", async () => {
      const [name] = SITE.plugins;
      await api.ok("PUT", `/api/v1/plugins/${name}`, { body: { enabled: false } });
      await api.ok("PUT", `/api/v1/plugins/${name}`, { body: { enabled: true } });
      assert.equal(d1Query(stateDir.dir, `SELECT enabled FROM plugins WHERE id = '${name}'`)[0].enabled, 1);
      await api.ok("PUT", "/api/v1/themes/spring/options/list_images", { body: { value: false } });
      await api.ok("PUT", "/api/v1/themes/spring/options/list_images", { body: { value: true } });
    });

    test("the owner edits their profile", async () => {
      await api.ok("PATCH", "/api/auth/me", { body: { bio: "Writing through an update." } });
      assert.equal(d1Query(stateDir.dir, "SELECT bio FROM users WHERE id = 1")[0].bio, "Writing through an update.");
    });

    test("the owner saves a redirect", async () => {
      await api.ok("PUT", "/api/v1/redirects", { body: { from: "/old-mid-update", to: "/mid-update" } });
      const r = await fetch(`${old.url}/old-mid-update`, { redirect: "manual" });
      assert.equal(r.status, 301);
      assert.equal(new URL(r.headers.get("location"), old.url).pathname, "/mid-update");
    });

    // v0.1.1 has no folder redirects (redirect_prefixes is 0034's): it takes `/old-folder/*` as
    // one plain path, its own meaning, and writes no prefix row. Never a 5xx.
    test("a folder redirect saved through the release is one plain path, no prefix row", async () => {
      const r = await api.call("PUT", "/api/v1/redirects", { body: { from: "/old-folder/*", to: "/tag/*" } });
      console.log(`# folder redirect through v${release.version}: HTTP ${r.status}`);
      assert.ok(r.status < 500, `HTTP ${r.status} ${r.text.slice(0, 200)}`);
      if ("redirect_prefixes" in tablesBefore) {
        // A release with folder redirects (0.1.2 on) saves it as one.
        assert.equal(r.status, 204, r.text.slice(0, 200));
        assert.equal(rows(stateDir.dir, "SELECT 1 FROM redirect_prefixes"), 1, "one prefix row");
        return;
      }
      assert.equal(rows(stateDir.dir, "SELECT 1 FROM redirect_prefixes"), 0, "no prefix row");
      assert.equal(rows(stateDir.dir, "SELECT 1 FROM redirects WHERE from_path = '/old-folder/*'"), r.status === 204 ? 1 : 0, "a plain path row, if taken");
    });

    test("a reader comments and the owner approves it", async () => {
      const r = await client(old).call("POST", "/mid-update/comments", { form: { name: "Minh", body: "Nice one!", "cf-turnstile-response": "pass" } });
      assert.equal(r.status, 303, r.text.slice(0, 200));
      assert.match(r.location ?? "", /comment=(pending|posted)/, `the comment is taken: ${r.location}`);
      const queue = (await api.ok("GET", "/api/v1/comments/queue?status=pending")).json;
      const row = queue.comments.find((q) => q.author_name === "Minh");
      assert.ok(row, "the comment waits for moderation");
      await api.ok("PUT", `/api/v1/comments/${row.id}/status`, { body: { status: "approved" } });
    });

    test("the owner trashes the post, then deletes it for good", async () => {
      await api.ok("POST", `/api/v1/posts/${post.id}/trash`);
      assert.equal((await fetch(`${old.url}/mid-update`)).status, 404, "a trashed post is gone for readers");
      const del = await api.call("DELETE", `/api/v1/posts/${post.id}`);
      assert.equal(del.status, 204, del.text.slice(0, 200));
      assert.equal(rows(stateDir.dir, `SELECT 1 FROM posts WHERE id = ${post.id}`), 0, "the row is gone");
      assert.equal(rows(stateDir.dir, `SELECT 1 FROM comments WHERE post_id = ${post.id}`), 0, "its comments went with it");
    });

    test("the owner deletes the media and the tag", async () => {
      const m = await api.call("DELETE", `/api/v1/media/${media.id}`);
      assert.ok([200, 204].includes(m.status), `media delete: HTTP ${m.status} ${m.text.slice(0, 200)}`);
      assert.equal(rows(stateDir.dir, `SELECT 1 FROM media WHERE id = ${media.id}`), 0, "the media row is gone");
      const t = await api.call("DELETE", `/api/v1/tags/${tag.id}`);
      assert.ok([200, 204].includes(t.status), `tag delete: HTTP ${t.status} ${t.text.slice(0, 200)}`);
      assert.equal(rows(stateDir.dir, `SELECT 1 FROM tags WHERE id = ${tag.id}`), 0, "the tag row is gone");
    });

    test("the release's Worker logged no schema error", () => {
      const trouble = old.log().split("\n").filter((l) => SCHEMA_TROUBLE.test(l));
      assert.deepEqual(trouble, []);
    });
  });
}
