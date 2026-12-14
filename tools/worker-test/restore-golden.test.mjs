// A site restored into an empty one comes back item by item (#650). Site A is the golden sample
// (fixtures/upgrade/site.json, with a PDF and an mp4) built on this tree: real `blog setup`, its
// Worker, the sample through the HTTP API. `blog backup` copies it, and site B follows
// guides/move.md word for word against the CLI tests' fake Cloudflare API: setup, deploy, restore
// --allow-other-site, setup --change-origin, restore --media, deploy. golden-check.mjs compares A
// and B; what the restore must change (ARCHITECTURE, `blog restore`) is asserted to its value.
import assert from "node:assert/strict";
import { cpSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, describe, test } from "node:test";

import { diff, r2Objects, report, snapshot, tableDiff, tableDigests } from "./golden-check.mjs";
import { blog, buildHeadCli, deploy, fakeCloudflare, headBundle, mirrorR2, setUpSite } from "./golden-release.mjs";
import { SITE, buildSite, client, signIn, siteVars, stretched, turnstileStub } from "./golden-site.mjs";
import { d1Exec, d1Query, makeStateDir, startWorker } from "./harness.mjs";

const setOrigin = (url) => `UPDATE settings SET value_json = '${JSON.stringify(url)}' WHERE key = 'origin';`;
const setting = (dir, key) => d1Query(dir, `SELECT value_json FROM settings WHERE key = '${key}'`)[0]?.value_json;
const bucketOf = (site) => /\[r2\][^[]*?bucket\s*=\s*"([^"]+)"/.exec(readFileSync(join(site.dir, "site.local.toml"), "utf8"))?.[1] ?? "plumblog-media";
const head = buildHeadCli();

/** A fresh site by `blog setup --domain <domain>` on this tree: { state, fake, site, secrets }. */
async function newSite(domain, cleanup, otherWidgets = 0) {
  const state = makeStateDir();
  cleanup.push(() => state.remove());
  const fake = await fakeCloudflare(head.fake, state.dir, null, { otherWidgets });
  cleanup.push(() => fake.close());
  const site = setUpSite({ blog: head.blog }, fake, domain);
  cleanup.push(() => rmSync(site.dir, { recursive: true, force: true }));
  return { state, fake, site, secrets: (await fake.dump()).secrets.plumblog };
}

// The tables a restore leaves different on purpose, with why; each is asserted to exactly that.
const FTS = "FTS5's own segments: the import builds the index in fewer; posts_fts (the indexed text) is equal";
const RESET = {
  api_tokens: "revoked, rows kept (restore.rs CREDENTIAL_RESET)",
  login_failures: "a dump carries none: no hash of a caller's address in a backup (dump.rs NO_ROWS)",
  posts_fts_data: FTS,
  posts_fts_idx: FTS,
  sessions: "a dump carries none, and the restore ends every session",
  settings: "row by row in the golden diff: the four lines the move changes",
  site: "content_version and version_mark move past every value used before; every other column equal",
  system_log: "B's own setup, deploy and restore rows are added; every row of A's is kept",
};

describe("restore into an empty site", () => {
  const cleanup = [];
  let stub, a, b, built, beforeSnap, afterSnap, wB, tokenA, sql, bKey, bSiteId, stored, tablesA, tablesB, rowsA;
  const out = {};

  before(async () => {
    stub = await turnstileStub();
    a = await newSite("a.example.org", cleanup);
    // The local Worker serves on its own URL; the backup carries the address setup stored.
    const originA = setting(a.state.dir, "origin");
    const wA = await startWorker({ state: a.state.dir, vars: siteVars(a.secrets, stub), seedSql: setOrigin });
    cleanup.push(() => wA.stop());
    const siteId = JSON.parse(setting(a.state.dir, "site_id"));
    built = { siteId, ...(await buildSite(wA, { code: a.site.code, siteId, packages: true, folders: true })) };
    const made = await client(wA, built.cookie).ok("POST", "/api/auth/tokens", { body: { name: "golden", scope: "read", current_password: await stretched(siteId) } });
    tokenA = made.json.token;
    assert.equal((await fetch(`${wA.url}/api/v1/posts`, { headers: { authorization: `Bearer ${tokenA}` } })).status, 200, "the token works on A");
    beforeSnap = await snapshot({ state: a.state.dir, url: wA.url });
    await wA.stop({ keepState: true });
    d1Exec(a.state.dir, `UPDATE settings SET value_json = '${originA}' WHERE key = 'origin';`);
    tablesA = tableDigests(a.state.dir);
    rowsA = Object.fromEntries(["site", "system_log", "api_tokens"].map((t) => [t, d1Query(a.state.dir, `SELECT * FROM ${t}`)]));

    // What the Worker wrote to R2 is in the local bucket; Cloudflare's copy is what backup reads.
    const bucket = bucketOf(a.site);
    for (const o of r2Objects(a.state.dir, "")) await a.fake.put(`${bucket}/${o.key}`, o.path);
    out.backup = blog(head.blog, a.site.dir, a.fake.base, ["backup"]);
    sql = readdirSync(join(a.site.dir, "backups")).find((f) => f.endsWith(".sql"));
    assert.ok(sql, `no .sql in backups/: ${out.backup}`);

    // guides/move.md, in its order. B's account holds another Turnstile widget, so B's key
    // differs from A's, as two Cloudflare accounts' would.
    b = await newSite("b.example.org", cleanup, 1);
    bKey = setting(b.state.dir, "turnstile_site_key");
    bSiteId = setting(b.state.dir, "site_id");
    out.deploy1 = deploy(head, b.site, b.fake);
    out.restore = blog(head.blog, b.site.dir, b.fake.base, ["restore", join(a.site.dir, "backups", sql), "--allow-other-site", "--yes", "--bundle", headBundle(b.site)]);
    out.origin = blog(head.blog, b.site.dir, b.fake.base, ["setup", "--change-origin"]);
    out.media = blog(head.blog, b.site.dir, b.fake.base, ["restore", "--media", "--from", join(a.site.dir, "backups"), "--yes"]);
    // The fake's `/` cannot run the Worker: it answers as the installed theme D1 names, as B's does.
    const themePackage = d1Query(b.state.dir, "SELECT theme_package FROM site")[0].theme_package;
    await b.fake.servePackage(themePackage.split("#")[1]);
    out.deploy2 = deploy(head, b.site, b.fake);
    // The stored values the move sets, before a local Worker serves the site on its own URL.
    stored = Object.fromEntries(["origin", "site_id", "turnstile_site_key", "device_key"].map((k) => [k, setting(b.state.dir, k)]));
    mirrorR2((await b.fake.dump()).objects, b.state.dir);
    wB = await startWorker({ state: b.state.dir, vars: siteVars(b.secrets, stub), seedSql: setOrigin });
    cleanup.push(() => wB.stop());
    afterSnap = await snapshot({ state: b.state.dir, url: wB.url });
    tablesB = tableDigests(b.state.dir);
    if (process.env.GOLDEN_DUMP) writeFileSync(process.env.GOLDEN_DUMP, JSON.stringify({ beforeSnap, afterSnap, out }, null, 1));
  });
  after(async () => {
    for (const f of cleanup.reverse()) await f();
    stub?.close();
  });

  test("every object comes back; only what the restore and the move must change differs", () => {
    const lines = diff(beforeSnap, afterSnap);
    console.log(report("A -> B (restored)", beforeSnap, lines));
    // `blog restore --allow-other-site` copies A's site id; `blog setup --change-origin` writes
    // B's address and B's Turnstile key; the restore deletes the device key (restore.rs
    // reset_settings: a known-device cookie would stay valid). B's deploy records the plan it
    // saw in Cloudflare's answer to the upload (#901).
    assert.equal(stored.site_id, JSON.stringify(built.siteId), "A's site id");
    assert.notEqual(stored.site_id, bSiteId);
    assert.equal(stored.origin, JSON.stringify("https://b.example.org"), "B's address");
    assert.equal(stored.turnstile_site_key, bKey, "B's Turnstile key");
    assert.notEqual(bKey, JSON.stringify(beforeSnap["setting turnstile_site_key"].value));
    assert.equal(stored.device_key, undefined, "the device key is gone");
    const expected = (l) => /^setting (origin|turnstile_site_key): (value|updated_at) /.test(l) || l === "setting device_key: missing after" || /^setting cloudflare_plan(_detected)?: new after$/.test(l);
    assert.deepEqual(lines.filter((l) => !expected(l)), [], "nothing else differs");
    assert.equal(lines.length, 6, "the six expected lines, no more");
  });

  test("every table of the database: equal on A and B, except those the restore resets", () => {
    const lines = tableDiff(tablesA, tablesB);
    console.log(`# tables A -> B: ${Object.keys(tablesA).length} on A, ${Object.keys(tablesB).length} on B; differ:\n${lines.map((l) => `#   ${l}`).join("\n")}`);
    assert.deepEqual(lines.map((l) => l.split(":")[0]), Object.keys(RESET).sort(), "exactly the tables the restore resets differ");
    const rowsB = (t) => d1Query(b.state.dir, `SELECT * FROM ${t}`);
    assert.deepEqual([rowsB("sessions").length, rowsB("login_failures").length], [0, 0]);
    const [siteA, siteB] = [rowsA.site[0], rowsB("site")[0]];
    assert.ok(siteB.content_version > siteA.content_version, "the content version moves up");
    assert.notEqual(siteB.version_mark, siteA.version_mark, "and its mark (migration 0039)");
    const cache = { content_version: 0, version_mark: "" };
    assert.deepEqual({ ...siteB, ...cache }, { ...siteA, ...cache }, "every other site column equal");
    const logB = new Set(rowsB("system_log").map((r) => JSON.stringify(r)));
    assert.deepEqual(rowsA.system_log.filter((r) => !logB.has(JSON.stringify(r))), [], "every log row of A is on B");
    assert.deepEqual(rowsB("api_tokens").map((r) => ({ ...r, revoked_at: null })), rowsA.api_tokens, "the token rows are A's, only revoked");
  });

  test("each command of the move succeeds with no warning or error line but the move's own", () => {
    // Warning, error and note lines (a note says something did not happen, e.g. deploy.log_failed).
    // The only ones a move gives: the backup is another site's (what --allow-other-site is
    // for), and the address changed (what --change-origin is for).
    const expected = {
      restore: [/^Warning: .* is a backup of another site \(its site id .*Restoring it anyway \(--allow-other-site\)/],
      origin: [/^Warning: the site address changed from https:\/\/a\.example\.org to https:\/\/b\.example\.org\. /],
      media: [],
      deploy2: [],
    };
    const done = {
      restore: /^Restore from .* finished\.$/m,
      origin: /^Setup is done\. /m,
      media: /^Media restore complete: every file the database lists is in R2\.$/m,
      deploy2: /^Deployed version \S+ to https:\/\/b\.example\.org\.$/m,
    };
    for (const [cmd, allowed] of Object.entries(expected)) {
      const flagged = out[cmd].split("\n").filter((l) => /^(warning|error|note)\b/i.test(l.trim()) || /\berror \[/i.test(l));
      assert.equal(flagged.length, allowed.length, `${cmd}: ${flagged.join(" | ")}`);
      flagged.forEach((l, i) => assert.match(l, allowed[i], cmd));
      assert.match(out[cmd], done[cmd], `${cmd} says it finished`);
    }
    assert.match(out.deploy2, /^Smoke check passed: /m);
  });

  test("the PDF and the video come back byte for byte, as a download and a playable file", () => {
    const post = afterSnap[`post ${built.posts.pho.id}`];
    const files = Object.entries(post).filter(([k]) => k.startsWith("file /media/"));
    assert.equal(files.length, 2, JSON.stringify(files));
    for (const [k, v] of files) assert.equal(v, beforeSnap[`post ${built.posts.pho.id}`][k], k);
    assert.match(files.find(([k]) => k.endsWith(".pdf"))[1], /\| application\/pdf \| attachment; filename="thuc-don.pdf"$/);
    assert.match(files.find(([k]) => k.endsWith(".mp4"))[1], /\| video\/mp4 \| -$/);
  });

  test("the owner signs in with A's password; A's session and API token are refused", async () => {
    await signIn(wB, built.siteId);
    const me = await client(wB, built.cookie).call("GET", "/api/auth/me");
    assert.equal(me.status, 401, `A's session cookie on B: ${me.status}`);
    const api = await fetch(`${wB.url}/api/v1/posts`, { headers: { authorization: `Bearer ${tokenA}` } });
    assert.equal(api.status, 401, `A's API token on B: ${api.status}`);
    const rows = d1Query(b.state.dir, "SELECT revoked_at FROM api_tokens");
    assert.ok(rows.length === 1 && rows[0].revoked_at !== null, `the token row is kept, revoked: ${JSON.stringify(rows)}`);
  });

  test("a trusted commenter's browser stays trusted (the restore resets sign-ins, not commenters)", async () => {
    // restore.rs CREDENTIAL_RESET lists sessions, tokens, invites, challenges and codes; the
    // commenters table (a browser's trust, 0041) is restored as it was.
    const cols = "id, key_hash, name, status, created_at";
    assert.deepEqual(d1Query(b.state.dir, `SELECT ${cols} FROM commenters ORDER BY id`), d1Query(a.state.dir, `SELECT ${cols} FROM commenters ORDER BY id`));
    const lan = built.browsers.Lan;
    assert.ok(lan, "Lan's browser got a commenter cookie on A");
    const post = SITE.posts.find((p) => p.ref === "pho");
    const r = await client(wB).call("POST", `/${post.rename_to}/comments`, { form: { name: "Lan", body: "V\u1eabn ngon!", "cf-turnstile-response": "pass" }, headers: { cookie: lan } });
    assert.equal(r.status, 303, r.text.slice(0, 200));
    assert.match(r.location ?? "", /comment=posted/, "posted at once, without moderation");
    const status = d1Query(b.state.dir, "SELECT status FROM comments ORDER BY id DESC LIMIT 1")[0].status;
    assert.equal(status, "approved");
  });

  test("a missing or changed media file in the backup is refused, never put back", async () => {
    const key = Object.keys(beforeSnap).find((k) => k.startsWith("r2 media/") && k.endsWith("/thuc-don.pdf")).slice(3);
    const bucket = bucketOf(b.site);
    const run = async (tamper) => {
      const copy = mkdtempSync(join(tmpdir(), "plumblog-golden-backup-"));
      try {
        cpSync(join(a.site.dir, "backups"), copy, { recursive: true });
        tamper(join(copy, "media", key));
        await b.fake.remove(`${bucket}/${key}`);
        let text = "";
        try {
          text = blog(head.blog, b.site.dir, b.fake.base, ["restore", "--media", "--from", copy, "--yes"]);
        } catch (e) {
          // The first line is the command with its local paths.
          text = e.message.split("\n").slice(1).join("\n").replaceAll(copy, "<backup copy>");
        }
        const put = (await b.fake.dump()).objects[`${bucket}/${key}`];
        return { text, put: put === undefined ? null : Buffer.from(put, "hex") };
      } finally {
        rmSync(copy, { recursive: true, force: true });
      }
    };
    const missing = await run((file) => rmSync(file));
    console.log(`# missing file:\n${missing.text.trim().split("\n").map((l) => `#   ${l}`).join("\n")}`);
    assert.match(missing.text, new RegExp(`error \\[restore\\.media_missing\\]: ${key}: `), "names the file");
    assert.match(missing.text, /error \[restore\.media_incomplete\]/, "and fails the run");
    assert.equal(missing.put, null, "nothing put back");
    const changed = await run((file) => {
      const bytes = readFileSync(file);
      bytes[bytes.length - 2] ^= 0x01;
      writeFileSync(file, bytes);
    });
    console.log(`# changed byte:\n${changed.text.trim().split("\n").map((l) => `#   ${l}`).join("\n")}`);
    assert.match(changed.text, new RegExp(`error \\[restore\\.media_corrupt\\]: ${key}: .* It was not uploaded\\.`), "names the file");
    assert.match(changed.text, /error \[restore\.media_incomplete\]/, "and fails the run");
    assert.equal(changed.put, null, "the changed bytes are never uploaded");
  });
});
