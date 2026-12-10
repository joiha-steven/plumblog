// The update window (#684): from `migrate` until the new version takes over (and after a
// rollback) the previous release's Worker serves this tree's schema. For each release pinned in
// fixtures/upgrade/releases.json: its own `blog setup` makes the site against the CLI tests' fake
// Cloudflare API, its Worker gets the golden sample (fixtures/upgrade/site.json); snapshot. Then
// this tree's real migrations are applied to that D1 (what `blog deploy` and the admin updater
// run first) and the release's Worker serves it again: readers must get the same site item for
// item and never a 5xx, and the owner and a reader must still write through it. A migration
// that drops, renames or tightens what the release reads fails here even when
// scripts/check-migrations-additive is told it is fine.
import assert from "node:assert/strict";
import { readdirSync, rmSync } from "node:fs";
import { after, before, describe, test } from "node:test";

import { diff, report, snapshot } from "./golden-check.mjs";
import { RELEASES, UPGRADE_ADDS, buildHeadCli, fakeCloudflare, released, setUpSite, startRelease } from "./golden-release.mjs";
import { SITE, buildSite, client, signIn, siteVars, turnstileStub } from "./golden-site.mjs";
import { d1Query, makeStateDir, wrangler } from "./harness.mjs";

const setOrigin = (url) => `UPDATE settings SET value_json = '${JSON.stringify(url)}' WHERE key = 'origin';`;
const siteIdOf = (dir) => JSON.parse(d1Query(dir, "SELECT value_json FROM settings WHERE key = 'site_id'")[0].value_json);
const hasPackages = (dir) => d1Query(dir, "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'packages'").length > 0;
// What in the Worker's own output means the schema broke under it.
const SCHEMA_TROUBLE = /no such (column|table)|SQLITE_(ERROR|CONSTRAINT)|D1_ERROR|constraint failed|panicked/i;
const head = buildHeadCli();

for (const release of RELEASES) {
  describe(`v${release.version}'s Worker on this tree's migrations`, () => {
    let stub, rel, stateDir, fake, site, old, built, beforeSnap, windowSnap, siteId, applied;

    before(async () => {
      stub = await turnstileStub();
      rel = await released(release);
      stateDir = makeStateDir();
      fake = await fakeCloudflare(head.fake, stateDir.dir, rel.bundle);
      site = setUpSite(rel, fake, SITE.domain);
      const vars = siteVars((await fake.dump()).secrets.plumblog, stub);
      const first = await startRelease(rel, stateDir.dir, vars, setOrigin);
      siteId = siteIdOf(stateDir.dir);
      built = { siteId, ...(await buildSite(first, { code: site.code, siteId, packages: hasPackages(stateDir.dir) })) };
      beforeSnap = await snapshot({ state: stateDir.dir, url: first.url });
      await first.stop({ keepState: true });
      // This tree's migrations on the release's D1, as the update's `migrate` step runs them.
      wrangler(["d1", "migrations", "apply", "DB", "--local", "--persist-to", stateDir.dir]);
      applied = d1Query(stateDir.dir, "SELECT name FROM d1_migrations ORDER BY id").map((r) => r.name);
      old = await startRelease(rel, stateDir.dir, vars, setOrigin);
      windowSnap = await snapshot({ state: stateDir.dir, url: old.url });
    });
    after(async () => {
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

    test("readers get the release's site item for item, never a 5xx", () => {
      const lines = diff(beforeSnap, windowSnap, UPGRADE_ADDS);
      console.log(report(`v${release.version}'s Worker, before -> on this tree's schema`, beforeSnap, lines));
      assert.deepEqual(lines, []);
      const statuses = Object.values(windowSnap).filter((o) => "reader_status" in o).map((o) => o.reader_status);
      console.log(`# reader statuses: ${[...new Set(statuses)].join(", ")} over ${statuses.length} pages and feeds`);
      assert.ok(statuses.length > 0 && statuses.every((s) => s < 500), JSON.stringify(statuses));
    });

    test("the owner and a reader still write through the release's Worker", async () => {
      const api = client(old, await signIn(old, siteId));
      const lang = SITE.settings.site_lang;
      const post = (await api.ok("POST", "/api/v1/posts", { body: { kind: "post", lang, slug: "mid-update", title: "Mid-update", markdown: "Written while the update runs.", status: "published", comments_enabled: true, client_id: crypto.randomUUID() } })).json;
      const page = await fetch(`${old.url}/mid-update`);
      assert.equal(page.status, 200, "the new post reads");
      const edited = await api.call("PATCH", `/api/v1/posts/${post.id}`, { body: { expected_version: post.version, markdown: "Written while the update runs, then edited." } });
      assert.equal(edited.status, 200, edited.text.slice(0, 200));
      const r = await client(old).call("POST", "/mid-update/comments", { form: { name: "Minh", body: "Nice one!", "cf-turnstile-response": "pass" } });
      assert.equal(r.status, 303, r.text.slice(0, 200));
      assert.match(r.location ?? "", /comment=(pending|posted)/, `the comment is taken: ${r.location}`);
      const queue = (await api.ok("GET", "/api/v1/comments/queue?status=pending")).json;
      const row = queue.comments.find((q) => q.author_name === "Minh");
      assert.ok(row, "the comment waits for moderation");
      await api.ok("PUT", `/api/v1/comments/${row.id}/status`, { body: { status: "approved" } });
    });

    test("the release's Worker logged no schema error", () => {
      const trouble = old.log().split("\n").filter((l) => SCHEMA_TROUBLE.test(l));
      assert.deepEqual(trouble, []);
    });
  });
}
