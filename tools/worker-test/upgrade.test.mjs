// A real owner's site survives an upgrade item by item (#649). For each released version in
// fixtures/upgrade/releases.json:
//   1. the release's own `blog setup` makes the site (D1 with its migrations, secrets, settings,
//      setup code) against the CLI tests' fake Cloudflare API, whose D1 is the local file;
//   2. the release's Worker serves it, and the sample blog (fixtures/upgrade/site.json) is built
//      through its HTTP API as an owner and a reader would; snapshot;
//   3. this tree's `blog deploy` upgrades it: export, migrations, the post-migration syncs,
//      generated keys, plan and markers, as on Cloudflare; the R2 objects it wrote are copied
//      into the local bucket;
//   4. this tree's Worker serves the same D1 and R2 with the secrets setup put; snapshot.
// golden-check.mjs compares the two per object and field. What differs from Cloudflare: the
// Worker the deploy uploads goes to the fake (the local one is the same build), the site is
// served on a local origin (the stored custom-domain origin is checked around the deploy), and
// the passkey is written by SQL.
import assert from "node:assert/strict";
import { cpSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { after, before, describe, test } from "node:test";

import { diff, packagesAppeared, r2BlobPath, r2Media, report, snapshot, tableDiff, tableDigests } from "./golden-check.mjs";
import { BACKFILLED, RELEASES, TOKEN, UPGRADE_ADDS, assertOnlyPluginsAdded, buildHeadCli, deploy, fakeCloudflare, mirrorR2, released, setUpSite, startRelease, turnedOn } from "./golden-release.mjs";
import { SITE, buildSite, client, signIn, siteVars, turnstileStub } from "./golden-site.mjs";
import { d1Exec, d1Query, makeStateDir, startWorker } from "./harness.mjs";

const setOrigin = (url) => `UPDATE settings SET value_json = '${JSON.stringify(url)}' WHERE key = 'origin';`;
const siteIdOf = (dir) => JSON.parse(d1Query(dir, "SELECT value_json FROM settings WHERE key = 'site_id'")[0].value_json);
const hasPackages = (dir) => d1Query(dir, "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'packages'").length > 0;
const storedOrigin = (dir) => d1Query(dir, "SELECT value_json FROM settings WHERE key = 'origin'")[0]?.value_json;
// A passkey needs a real authenticator to register, so the one in the sample is written as
// the Worker stores it (crates/worker passkey.rs), before the first snapshot.
const PASSKEY = "INSERT INTO passkeys (id, user_id, credential_id, public_key, sign_count, name, created_at, last_used_at) VALUES (1, 1, 'Z29sZGVuLWNyZWRlbnRpYWw', 'pQECAyYgASFYIGdvbGRlbi1wdWJsaWMta2V5LXgtY29vcmRpbmF0ZS0wMQ', 3, 'Laptop', 1764000000000, 1764100000000)";
const CRON = `/cdn-cgi/local/scheduled?cron=${encodeURIComponent("*/10 * * * *")}`;
const head = buildHeadCli();

/** Starts this tree's Worker on a copy of `state` with one change made by `mutate(copyDir)`; returns its snapshot. */
async function mutated(state, vars, mutate) {
  const copy = makeStateDir();
  try {
    cpSync(state, copy.dir, { recursive: true });
    mutate(copy.dir);
    const w = await startWorker({ state: copy.dir, vars, seedSql: setOrigin });
    try {
      return await snapshot({ state: copy.dir, url: w.url });
    } finally {
      await w.stop();
    }
  } finally {
    copy.remove();
  }
}

// The tables an upgrade changes on purpose (old columns compared; added ones are the golden
// diff's), with why; each is asserted to exactly that. New tables must start empty.
const UPGRADE_TABLES = {
  d1_migrations: "this tree's migrations are recorded; every row from before is kept",
  plugins: "0051 and 0055 turn embeds and lightbox on: their rows added, every other row as it was",
  settings: "row by row in the golden diff (UPGRADE_ADDS names what may appear)",
  site: "content_version and version_mark move on the deploy; every other old column equal",
  system_log: "the deploy's own rows are added; every row from before is kept",
};

for (const release of RELEASES) {
  describe(`upgrade from v${release.version}`, () => {
    let stub, rel, stateDir, fake, site, worker, built, secrets, beforeSnap, afterSnap, deployOut, originAfterDeploy, tablesBefore, tablesAfter, rowsBefore, idsBefore, pluginsBefore;
    const workers = [];

    before(async () => {
      stub = await turnstileStub();
      rel = await released(release);
      stateDir = makeStateDir();
      fake = await fakeCloudflare(head.fake, stateDir.dir, rel.bundle);
      site = setUpSite(rel, fake, SITE.domain);
      secrets = (await fake.dump()).secrets.plumblog;
      // The site's own origin, as setup stored it; each local Worker serves on its own URL in between.
      const origin = storedOrigin(stateDir.dir);
      assert.equal(origin, JSON.stringify(`https://${SITE.domain}`), "setup stored the custom domain as the origin");
      const old = await startRelease(rel, stateDir.dir, siteVars(secrets, stub), setOrigin);
      workers.push(old);
      const siteId = siteIdOf(stateDir.dir);
      built = { siteId, ...(await buildSite(old, { code: site.code, siteId, packages: hasPackages(stateDir.dir) })) };
      d1Exec(stateDir.dir, PASSKEY);
      beforeSnap = await snapshot({ state: stateDir.dir, url: old.url });
      await old.stop({ keepState: true });
      d1Exec(stateDir.dir, `UPDATE settings SET value_json = '${origin}' WHERE key = 'origin'`);
      tablesBefore = tableDigests(stateDir.dir);
      pluginsBefore = d1Query(stateDir.dir, "SELECT * FROM plugins");
      idsBefore = Object.fromEntries(Object.entries(BACKFILLED).map(([t, b]) => [t, d1Query(stateDir.dir, b.from).map((r) => r.k)]));
      rowsBefore = Object.fromEntries(["d1_migrations", "system_log", "site"].map((t) => [t, d1Query(stateDir.dir, `SELECT * FROM ${t}`).map((r) => JSON.stringify(r))]));

      deployOut = deploy(head, site, fake);
      originAfterDeploy = storedOrigin(stateDir.dir);
      const deployed = await fake.dump();
      // The deploy stores the one token it ran with (#908), and only that: every secret setup put stays as it was.
      // v0.1.2's setup stored none; v0.1.3's already stores it (the same token), so a release either has no one token or the one the deploy ran with.
      assert.ok([undefined, TOKEN].includes(secrets.CLOUDFLARE_TOKEN), "the release's setup stored no one token, or the one the deploy runs with");
      assert.deepEqual(deployed.secrets.plumblog, { ...secrets, CLOUDFLARE_TOKEN: TOKEN }, "the deploy keeps the secrets setup put and adds the one token");
      mirrorR2(deployed.objects, stateDir.dir);
      worker = await startWorker({ state: stateDir.dir, vars: siteVars(secrets, stub), seedSql: setOrigin });
      workers.push(worker);
      afterSnap = await snapshot({ state: stateDir.dir, url: worker.url });
      // The columns each table had before: what a migration adds is the golden diff's to judge.
      tablesAfter = tableDigests(stateDir.dir, Object.fromEntries(Object.entries(tablesBefore).map(([n, t]) => [n, t.columns])));
      // Both snapshots and the CLIs' output as JSON, for a person reading what was compared.
      if (process.env.GOLDEN_DUMP) writeFileSync(process.env.GOLDEN_DUMP, JSON.stringify({ beforeSnap, afterSnap, setup: site.out, deploy: deployOut, r2: Object.keys(deployed.objects) }, null, 1));
    });
    after(async () => {
      await Promise.all(workers.map((w) => w.stop()));
      fake?.close();
      stateDir?.remove();
      rel?.remove();
      if (site) rmSync(site.dir, { recursive: true, force: true });
      stub?.close();
    });

    const postOf = (ref) => afterSnap[`post ${built.posts[ref].id}`];

    test("every object and field comes through unchanged", () => {
      assert.equal(originAfterDeploy, JSON.stringify(`https://${SITE.domain}`), "the deploy keeps the custom-domain origin");
      const lines = diff(beforeSnap, afterSnap, UPGRADE_ADDS);
      console.log(report(`v${release.version} -> this tree`, beforeSnap, lines));
      assert.deepEqual(lines, []);
      const applied = d1Query(stateDir.dir, "SELECT name FROM d1_migrations ORDER BY id").map((r) => r.name);
      const shipped = readdirSync(rel.bundle.migrations).filter((f) => f.endsWith(".sql")).sort();
      const mine = readdirSync(new URL("../../migrations", import.meta.url)).filter((f) => f.endsWith(".sql")).sort();
      assert.deepEqual(applied, mine, "setup ran the release's migrations, deploy ran this tree's on top");
      assert.deepEqual(applied.slice(0, shipped.length), shipped);
    });

    test("every table of the database: equal, except those the upgrade changes", () => {
      const lines = tableDiff(tablesBefore, tablesAfter);
      console.log(`# tables: ${Object.keys(tablesBefore).length} before, ${Object.keys(tablesAfter).length} after; differ:\n${lines.map((l) => `#   ${l}`).join("\n")}`);
      const added = Object.keys(tablesAfter).filter((n) => !(n in tablesBefore));
      for (const n of added.filter((n) => !(n in BACKFILLED))) assert.equal(tablesAfter[n].rows, 0, `${n}, new in this tree's schema, starts empty`);
      for (const [n, b] of Object.entries(BACKFILLED)) {
        // A release that already has the table (v0.1.2 has comment_events_seen) has nothing to backfill.
        if (n in tablesBefore) continue;
        assert.ok(added.includes(n), `${n} is new in this tree's schema`);
        assert.ok(idsBefore[n].length > 0, `${n}: the release's site has rows to backfill from, or the check proves nothing`);
        assert.deepEqual(d1Query(stateDir.dir, b.rows).map((r) => r.k), idsBefore[n], `${n}: ${b.why}, exactly those`);
      }
      const changed = lines.map((l) => l.split(":")[0]).filter((n) => !added.includes(n));
      // d1_migrations only differs when this tree has migrations the release does not (none right after a release).
      const newer = readdirSync(new URL("../../migrations", import.meta.url)).filter((f) => f.endsWith(".sql")).length > readdirSync(rel.bundle.migrations).filter((f) => f.endsWith(".sql")).length;
      const pluginsOn = turnedOn(rel.bundle.migrations);
      const expected = Object.keys(UPGRADE_TABLES).filter((n) => (n !== "d1_migrations" || newer) && (n !== "plugins" || pluginsOn.length > 0)).sort();
      assert.deepEqual(changed, expected, "exactly the tables an upgrade changes differ");
      const rows = (t) => d1Query(stateDir.dir, `SELECT * FROM ${t}`).map((r) => JSON.stringify(r));
      if (pluginsOn.length) assertOnlyPluginsAdded(pluginsBefore, d1Query(stateDir.dir, "SELECT * FROM plugins"), pluginsOn);
      for (const t of ["d1_migrations", "system_log"]) {
        const now = new Set(rows(t));
        assert.deepEqual(rowsBefore[t].filter((r) => !now.has(r)), [], `every ${t} row from before is kept`);
      }
      const [siteA, siteB] = [JSON.parse(rowsBefore.site[0]), d1Query(stateDir.dir, "SELECT * FROM site")[0]];
      for (const [k, v] of Object.entries(siteA)) if (!["content_version", "version_mark"].includes(k)) assert.deepEqual(siteB[k], v, `site.${k}`);
    });

    test("the draft stays private after the upgrade", async () => {
      const draft = postOf("draft");
      assert.equal(draft.status, "draft");
      assert.equal(draft.reader_status, 404, "the draft's URL");
      for (const [key, feed] of Object.entries(afterSnap).filter(([k]) => k.startsWith("feed "))) {
        assert.equal(feed.reader_status, 200, key);
        assert.ok(!feed.links.some((l) => l.includes(draft.slug)), `${key} lists the draft`);
      }
      const home = await (await fetch(worker.url + "/")).text();
      assert.ok(!home.includes(draft.title), "the home page shows the draft's title");
      const anon = await client(worker).call("GET", `/api/v1/posts/${built.posts.draft.id}`);
      assert.ok([401, 403, 404].includes(anon.status), `the API gives the draft to anyone: ${anon.status}`);
    });

    test("the owner signs in with the password set under the old version", async () => {
      const cookie = await signIn(worker, built.siteId);
      const me = await client(worker, cookie).ok("GET", "/api/auth/me");
      assert.equal(me.json.login ?? me.json.user?.login, SITE.owner.login);
    });

    test("readers get the same pages: text, images, language links, comment, redirect, feeds", () => {
      const pho = postOf("pho");
      const en = postOf("pho-en");
      const photo = Object.entries(r2Media(stateDir.dir)).find(([k]) => k.endsWith("/bat-pho.jpg"));
      assert.ok(photo, "the photo is in R2");
      for (const p of [pho, en]) {
        assert.equal(p.reader_status, 200, p.url);
        assert.match(p.article_text_sha256, /^[0-9a-f]{64}$/, `${p.url}: the article text is read`);
        const shown = Object.entries(p).find(([field]) => field.startsWith("image /media/") && field.endsWith("/bat-pho.jpg"));
        assert.ok(shown, `${p.url} shows the photo`);
        assert.equal(shown[1], photo[1].sha256, `${p.url}: the photo's bytes are the stored ones`);
      }
      assert.equal(pho.alternates.en, en.url, "vi -> en link");
      assert.equal(en.alternates.vi, pho.url, "en -> vi link");
      const comment = Object.values(built.comments)[0];
      assert.ok(pho.comments_shown.includes(comment), "the approved comment shows on the post");
      const moved = afterSnap["redirect /vi/pho-ha-noi-cu"];
      assert.equal(moved?.reader["/pho-ha-noi-cu"], "301 /pho-ha-noi", "the old slug redirects to the new one");
      const tag = SITE.tags[0];
      assert.equal(afterSnap[`tag ${built.tags.street.id}`].name, tag.name, "the tag keeps its display name");
      assert.ok(afterSnap[`list /tag/${tag.slug}`].heading.includes(tag.name), "the tag page shows its display name");
      const series = afterSnap[`list /series/${SITE.series[0].slug}`];
      assert.deepEqual(series.links, [pho.url, postOf("bun").url], "the series lists its two posts in order");
      assert.equal(postOf("about").kind, "page");
      assert.equal(postOf("about").reader_status, 200, "the page");
      assert.ok(afterSnap["list /"].links.includes(pho.url), "the home page lists the post");
      assert.deepEqual(afterSnap["option theme/spring/list_images"].value, true, "the theme option");
      // One revision per post made, and one per later edit of its title or text.
      const revisions = SITE.posts.length + SITE.posts.filter((p) => p.edit_markdown).length;
      assert.equal(Object.keys(afterSnap).filter((k) => k.startsWith("revision ")).length, revisions, "revisions");
      assert.equal(afterSnap[`plugin ${SITE.plugins[0]}`]?.enabled, 1, "the plugin stays enabled");
      assert.equal(afterSnap["webhook 1"]?.url, SITE.webhooks[0].url, "the webhook");
      assert.deepEqual(packagesAppeared(beforeSnap, afterSnap), [], "no package appears");
      assert.ok(afterSnap["passkey 1"], "the passkey");
      const feeds = Object.entries(afterSnap).filter(([k]) => /^feed \/(\w\w\/)?feed\./.test(k));
      for (const p of [pho, en]) {
        const listed = feeds.flatMap(([, f]) => f.links).filter((l) => l === p.url);
        assert.equal(listed.length, 2, `${p.url} is in its language's feed.xml and feed.json once each`);
        for (const [key, f] of feeds.filter(([, f]) => f.links.includes(p.url))) assert.ok(f[`item ${p.url}`]?.startsWith(`${p.title} | `), `${key}: ${f[`item ${p.url}`]}`);
      }
    });

    test("the scheduled post publishes exactly once, by the new Worker's cron", async () => {
      const id = built.posts.later.id;
      assert.equal(postOf("later").status, "scheduled");
      assert.equal(postOf("later").reader_status, 404, "not readable before its time");
      // workerd has no fake clock: the post's time moves to just now instead of the clock to
      // its time. An UPDATE, so the triggers that track the next due time see it. No page is
      // viewed until the cron has run, so the cron is what publishes it.
      d1Exec(stateDir.dir, `UPDATE posts SET published_at = ${Date.now() - 1000} WHERE id = ${id}`);
      const { version } = d1Query(stateDir.dir, `SELECT version FROM posts WHERE id = ${id}`)[0];
      const row = () => ({ ...d1Query(stateDir.dir, `SELECT status, version FROM posts WHERE id = ${id}`)[0] });
      const cron = async () => {
        const res = await fetch(`${worker.url}${CRON}&time=${Date.now()}`);
        await res.arrayBuffer();
        return res.status;
      };
      assert.deepEqual(await Promise.all([cron(), cron()]), [200, 200], "both cron runs answer 200");
      assert.deepEqual(row(), { status: "published", version: version + 1 }, "published by one write");
      assert.equal(await cron(), 200);
      assert.equal(row().version, version + 1, "a later cron run publishes nothing again");
      const later = SITE.posts.find((p) => p.ref === "later");
      assert.equal((await fetch(`${worker.url}/en/${later.slug}`)).status, 200);
      const feed = await (await fetch(`${worker.url}/en/feed.json`)).json();
      assert.equal(feed.items.filter((i) => i.url.endsWith(`/${later.slug}`)).length, 1, "in the feed once");
    });

    test("the checker names exactly what a same-size image swap, a blanked post and a deleted revision change", async () => {
      const vars = siteVars(secrets, stub);
      const clean = await snapshot({ state: stateDir.dir, url: worker.url });
      // One stored image's bytes replaced by others of its size.
      const [key, stored] = Object.entries(r2Media(stateDir.dir)).find(([k]) => k.endsWith("/bat-pho.jpg"));
      const swapped = await mutated(stateDir.dir, vars, (dir) => {
        const blob = r2BlobPath(dir, key);
        assert.ok(blob, `no stored bytes for ${key}`);
        writeFileSync(blob, Buffer.from(readFileSync(blob).map((b) => b ^ 0xff)));
      });
      const swapLines = diff(clean, swapped);
      console.log(report("swapped image", clean, swapLines));
      assert.ok(Object.keys(r2Media(stateDir.dir)).length >= 3, "the site holds other images that must not be named");
      const changed = swapped[`r2 ${key}`].sha256;
      assert.equal(swapped[`r2 ${key}`].size, stored.size, "same size");
      assert.notEqual(changed, stored.sha256);
      const src = `/media/${built.media.photo.id}/bat-pho.jpg`;
      assert.deepEqual(swapLines, [
        `r2 ${key}: sha256 ${stored.sha256} -> ${changed}`,
        `post ${built.posts.pho.id} (${postOf("pho").url}): image ${src} ${stored.sha256} -> ${changed}`,
        `post ${built.posts["pho-en"].id} (${postOf("pho-en").url}): image ${src} ${stored.sha256} -> ${changed}`,
      ]);
      // One post's stored HTML blanked.
      const pid = built.posts["pho-en"].id;
      const blanked = await mutated(stateDir.dir, vars, (dir) => d1Exec(dir, `UPDATE posts SET html = '' WHERE id = ${pid}`));
      const blankLines = diff(clean, blanked);
      console.log(report("blanked post html", clean, blankLines));
      const url = postOf("pho-en").url;
      assert.ok(blankLines.some((l) => l.startsWith(`post ${pid} (${url}): html_sha256 `)), "the stored HTML is named");
      for (const l of blankLines) assert.ok(l.startsWith(`post ${pid} (`) || l.includes(`item ${url} `), `a line about something else: ${l}`);
      // One revision row deleted.
      const rev = d1Query(stateDir.dir, "SELECT id, post_id FROM revisions ORDER BY id LIMIT 1")[0];
      const pruned = await mutated(stateDir.dir, vars, (dir) => d1Exec(dir, `DELETE FROM revisions WHERE id = ${rev.id}`));
      const revLines = diff(clean, pruned);
      console.log(report("deleted revision", clean, revLines));
      assert.deepEqual(revLines, [`revision ${rev.id} (post ${rev.post_id}): missing after`]);
    });
  });
}

// The sample's theme package is installed only where the release's schema has packages, which
// v0.1.1 does not: this runs the builder on this tree's schema (its own setup and Worker), so
// the branch a newer pinned release takes is known to work.
describe("the sample blog on this tree's schema", () => {
  test("gets its theme package installed and active", async () => {
    const stub = await turnstileStub();
    const state = makeStateDir();
    let fake, site, w;
    try {
      fake = await fakeCloudflare(head.fake, state.dir);
      site = setUpSite({ blog: head.blog }, fake, SITE.domain);
      const secrets = (await fake.dump()).secrets.plumblog;
      w = await startWorker({ state: state.dir, vars: siteVars(secrets, stub), seedSql: setOrigin });
      assert.ok(hasPackages(state.dir), "this tree's schema has packages");
      await buildSite(w, { code: site.code, siteId: siteIdOf(state.dir), packages: true, folders: true });
      const snap = await snapshot({ state: state.dir, url: w.url });
      const key = `package theme/test/paper/${SITE.theme_package.version}`;
      assert.equal(snap[key]?.status, "active", `${key}: ${JSON.stringify(snap[key])}`);
      assert.ok(snap["site packages"]?.theme_package, `the site runs the package: ${JSON.stringify(snap["site packages"])}`);
      assert.equal(snap[`post 1`].reader_status, 200, "the post reads under the package theme");
      const folder = snap["folder-redirect /category/"];
      assert.deepEqual([folder?.to_path, folder?.reader], ["/tag/*", `301 /tag/${SITE.tags[0].slug}`], JSON.stringify(folder));
    } finally {
      await w?.stop();
      fake?.close();
      state.remove();
      if (site) rmSync(site.dir, { recursive: true, force: true });
      stub.close();
    }
  });
});
