// A real owner's site survives an upgrade item by item (#649). For each released version in
// fixtures/upgrade/releases.json: the signed release bundle builds the sample blog
// (fixtures/upgrade/site.json) through its own API; then the upgrade `blog deploy` makes, on
// the same local D1 and R2: this tree's migrations recorded in d1_migrations, then this tree's
// Worker with the site's same secrets. golden-check.mjs compares before and after per object and
// field. A deploy also moves keys from `generated_keys` into secrets; a `blog setup` site (this
// one) has its secrets already and no such row, so both Workers get the same WEBHOOK_KEY and
// LIMIT_KEY, as the deploy keeps them.
import assert from "node:assert/strict";
import { cpSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { after, before, describe, test } from "node:test";

import { diff, r2BlobPath, r2Media, report, snapshot } from "./golden-check.mjs";
import { RELEASES, SITE, buildSite, client, releaseBundle, signIn, siteSecrets, siteVars, startRelease, turnstileStub } from "./golden-site.mjs";
import { d1Exec, d1Query, makeStateDir, startWorker, wrangler } from "./harness.mjs";

const setOrigin = (url) => `UPDATE settings SET value_json = '${JSON.stringify(url)}' WHERE key = 'origin';`;

for (const release of RELEASES) {
  describe(`upgrade from v${release.version}`, () => {
    let stub, bundle, stateDir, head, site, beforeSnap, afterSnap;
    const vars = () => siteVars(secrets, stub);
    const secrets = siteSecrets();
    const workers = [];

    before(async () => {
      stub = await turnstileStub();
      bundle = await releaseBundle(release);
      stateDir = makeStateDir();
      const old = await startRelease(bundle, stateDir.dir, vars());
      workers.push(old);
      site = await buildSite(old);
      beforeSnap = await snapshot({ state: stateDir.dir, url: old.url });
      await old.stop({ keepState: true });
      // The upgrade: this tree's migrations (the ones the release lacks), then this tree's Worker.
      wrangler(["d1", "migrations", "apply", "DB", "--local", "--persist-to", stateDir.dir]);
      // A restarted local Worker gets another port; the site's origin moves with it (snapshots
      // compare links relative to the origin, so this is no difference).
      head = await startWorker({ state: stateDir.dir, vars: vars(), seedSql: setOrigin });
      workers.push(head);
      afterSnap = await snapshot({ state: stateDir.dir, url: head.url });
      // Both snapshots as JSON, for a person reading what was compared.
      if (process.env.GOLDEN_DUMP) writeFileSync(process.env.GOLDEN_DUMP, JSON.stringify({ beforeSnap, afterSnap }, null, 1));
    });
    after(async () => {
      await Promise.all(workers.map((w) => w.stop()));
      stateDir?.remove();
      bundle?.remove();
      stub?.close();
    });

    const postOf = (ref) => afterSnap[`post ${site.posts[ref].id}`];

    test("every object and field comes through unchanged", () => {
      const lines = diff(beforeSnap, afterSnap);
      console.log(report(`v${release.version} -> this tree`, beforeSnap, lines));
      assert.deepEqual(lines, []);
      const applied = d1Query(stateDir.dir, "SELECT name FROM d1_migrations ORDER BY id").map((r) => r.name);
      const shipped = readdirSync(bundle.migrations).filter((f) => f.endsWith(".sql"));
      assert.deepEqual(applied.slice(0, shipped.length), shipped.sort(), "the release's migrations come first");
      assert.ok(applied.length > shipped.length, "this tree's migrations ran on top");
    });

    test("the draft stays private after the upgrade", async () => {
      const draft = postOf("draft");
      assert.equal(draft.status, "draft");
      assert.equal(draft.reader_status, 404, "the draft's URL");
      for (const [key, feed] of Object.entries(afterSnap).filter(([k]) => k.startsWith("feed "))) {
        assert.equal(feed.reader_status, 200, key);
        assert.ok(!feed.links.some((l) => l.includes(draft.slug)), `${key} lists the draft`);
      }
      const home = await (await fetch(head.url + "/")).text();
      assert.ok(!home.includes(draft.title), "the home page shows the draft's title");
      const anon = await client(head).call("GET", `/api/v1/posts/${site.posts.draft.id}`);
      assert.ok([401, 403, 404].includes(anon.status), `the API gives the draft to anyone: ${anon.status}`);
    });

    test("the owner signs in with the password set under the old version", async () => {
      const cookie = await signIn(head);
      const me = await client(head, cookie).ok("GET", "/api/auth/me");
      assert.equal(me.json.login ?? me.json.user?.login, SITE.owner.login);
    });

    test("readers get the same pages: images, language links, comment, redirect, feeds", () => {
      const pho = postOf("pho");
      const en = postOf("pho-en");
      const photo = Object.entries(r2Media(stateDir.dir)).find(([k]) => k.endsWith("/bat-pho.jpg"));
      assert.ok(photo, "the photo is in R2");
      for (const p of [pho, en]) {
        assert.equal(p.reader_status, 200, p.url);
        const shown = Object.entries(p).find(([field]) => field.startsWith("image /media/") && field.endsWith("/bat-pho.jpg"));
        assert.ok(shown, `${p.url} shows the photo`);
        assert.equal(shown[1], photo[1].sha256, `${p.url}: the photo's bytes are the stored ones`);
      }
      assert.deepEqual(pho.alternates.en, en.url, "vi -> en link");
      assert.deepEqual(en.alternates.vi, pho.url, "en -> vi link");
      const comment = Object.values(site.comments)[0];
      assert.ok(pho.comments_shown.includes(comment), "the approved comment shows on the post");
      const moved = afterSnap["redirect /vi/pho-ha-noi-cu"];
      assert.equal(moved?.reader["/pho-ha-noi-cu"], "301 /pho-ha-noi", "the old slug redirects to the new one");
      const published = ["pho", "pho-en"].map(postOf);
      const feeds = Object.entries(afterSnap).filter(([k]) => /feed \/(\w\w\/)?feed\./.test(k));
      for (const p of published) {
        const listed = feeds.flatMap(([, f]) => f.links).filter((l) => l === p.url);
        assert.equal(listed.length, 2, `${p.url} is in its language's feed.xml and feed.json once each`);
      }
    });

    test("the scheduled post publishes exactly once under the new Worker", async () => {
      const id = site.posts.later.id;
      assert.equal(postOf("later").status, "scheduled");
      assert.equal(postOf("later").reader_status, 404, "not readable before its time");
      // workerd has no fake clock: the post's time moves to just now instead of the clock to
      // its time. An UPDATE, so the triggers that track the next due time see it.
      d1Exec(stateDir.dir, `UPDATE posts SET published_at = ${Date.now() - 1000} WHERE id = ${id}`);
      const { version } = d1Query(stateDir.dir, `SELECT version FROM posts WHERE id = ${id}`)[0];
      const cron = `/cdn-cgi/local/scheduled?cron=${encodeURIComponent("*/10 * * * *")}&time=${Date.now()}`;
      await Promise.all([fetch(head.url + cron), fetch(head.url + "/en/"), fetch(head.url + cron), fetch(head.url + "/")].map(async (r) => (await r).arrayBuffer()));
      const row = () => d1Query(stateDir.dir, `SELECT status, version FROM posts WHERE id = ${id}`)[0];
      assert.deepEqual({ ...row() }, { status: "published", version: version + 1 }, "published by one write");
      await (await fetch(head.url + cron)).arrayBuffer();
      assert.equal(row().version, version + 1, "a later cron run publishes nothing again");
      const page = await fetch(`${head.url}/en/${SITE.posts.find((p) => p.ref === "later").slug}`);
      assert.equal(page.status, 200);
      const feed = await (await fetch(`${head.url}/en/feed.json`)).json();
      assert.equal(feed.items.filter((i) => i.url.endsWith("/next-week")).length, 1, "in the feed once");
    });

    test("the checker flags a swapped image of the same size, and only that image", async () => {
      // A copy of the upgraded site, one stored image's bytes replaced by others of its size.
      const copy = makeStateDir();
      cpSync(stateDir.dir, copy.dir, { recursive: true });
      const [key] = Object.entries(r2Media(copy.dir)).find(([k]) => k.endsWith("/bat-pho.jpg"));
      const blob = r2BlobPath(copy.dir, key);
      assert.ok(blob, `no stored bytes for ${key}`);
      const bytes = readFileSync(blob);
      writeFileSync(blob, Buffer.from(bytes.map((b) => b ^ 0xff)));
      const w = await startWorker({ state: copy.dir, vars: vars(), seedSql: setOrigin });
      workers.push(w);
      const clean = await snapshot({ state: stateDir.dir, url: head.url });
      const swapped = await snapshot({ state: copy.dir, url: w.url });
      const lines = diff(clean, swapped);
      console.log(report("swapped image", clean, lines));
      assert.ok(lines.length > 0, "the swap is found");
      assert.ok(lines.some((l) => l.startsWith(`r2 ${key}: sha256 `)), "the R2 object is named with its sha256");
      for (const l of lines) assert.ok(l.includes(key.split("/").pop()), `a line about something else: ${l}`);
      await w.stop();
      copy.remove();
    });
  });
}
