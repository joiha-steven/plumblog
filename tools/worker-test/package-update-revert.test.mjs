// A theme update that cannot render the site switches back by itself (docs/decisions/2026-12-10-update-auto-revert.md),
// through the real Worker: POST /api/v1/packages/update installs the update and makes it active, renders the site's
// own pages with it (home and the newest post), and when one fails makes the
// version it replaced active again, logs `theme.update_reverted` and answers `reverted`. A healthy update stays.
// The guard that never undoes an owner's switch made in between is in packages-js.test.mjs (update_revert).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { createServer } from "node:http";
import { after, before, test } from "node:test";

import { startWorkers } from "./harness.mjs";
import { themeDoc } from "./package-theme.mjs";
import { minisignKey, packageZip } from "./package-zip.mjs";
import { contentVersion } from "./r2.mjs";
import { DAILY, cron, subrequests } from "./subreq.mjs";

const DAY = 86_400_000;
const T = Date.now();
const INDEX = "https://themes.example.com/paper/index.json";
const sha = (b) => createHash("sha256").update(b).digest("hex");
const OWNER = randomBytes(32).toString("base64url");
const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(OWNER)}', 1, ${T}, ${T + DAY});`,
  "INSERT INTO series (id, slug, title, description) VALUES (1, 'trip', 'The Trip', 'Told in order.');",
  "INSERT INTO tags (id, slug, name) VALUES (1, 'travel', 'Travel');",
  `INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at, series_id, series_position)
    VALUES ('post', 0, 'en', 'real-post', 'published', ${T - 1000}, 1, 'Real post', 'x', '<p>x</p>', ${T}, ${T}, 1, 1);`,
  "UPDATE posts SET translation_group = id WHERE slug = 'real-post';",
  "INSERT INTO post_tags (post_id, tag_id) SELECT id, 1 FROM posts WHERE slug = 'real-post';",
].join("\n");

const K = minisignKey();
/** The `test/paper` zip at `version`, signed; `alter(files)` changes its templates. */
const zip = (version, alter) => packageZip(Buffer.from(JSON.stringify(themeDoc(version, { updateUrl: INDEX, alter }))), [], K);
/** A post page template that fails on a real post only: the home page and the load never touch it. */
const brokenPost = (f) => {
  const was = f["templates/post.html"];
  f["templates/post.html"] = was.replace("<h1>{{ post.title }}</h1>", "<h1>{{ post.nope.deeper }}</h1>");
  assert.notEqual(f["templates/post.html"], was, "the post title line is still in spring's post.html");
};
const offer = (version, bytes) => ({ version, url: `https://themes.example.com/paper/${version}.zip`, sha256: sha(bytes), size: bytes.length, api: { min: 1, max: 9 }, changelog: "" });

async function call(w, method, path, body) {
  const headers = { origin: w.url, cookie: `__Host-plumblog_session=${OWNER}` };
  if (body !== undefined) headers["content-type"] = Buffer.isBuffer(body) ? "application/zip" : "application/json";
  const res = await fetch(`${w.url}/api/v1${path}`, { method, headers, body: Buffer.isBuffer(body) ? body : body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}

let w, pub, day = 0, runs = 0;
const routes = {};
before(async () => {
  pub = createServer((req, res) => (routes[req.url.split("?")[0]] ?? ((_q, r) => r.writeHead(404).end("no")))(req, res));
  await new Promise((ok) => pub.listen(0, "127.0.0.1", ok));
  [w] = await startWorkers([{ seedSql, vars: { PLUMBLOG_TEST_PACKAGE_BASE: `http://127.0.0.1:${pub.address().port}` } }]);
  const made = await call(w, "POST", "/packages/zip", zip("1.0.0"));
  assert.equal(made.status, 201, made.text);
  const on = await call(w, "PUT", "/packages/themes/active", { id: "test/paper", version: "1.0.0" });
  assert.equal(on.status, 200, on.text);
});
after(async () => {
  await w?.stop();
  await new Promise((done) => (pub.closeAllConnections(), pub.close(done)));
});

/** Serves `bytes` as `version`'s zip, publishes it and runs the next day's check, so the cache offers it. */
async function publish(version, bytes) {
  routes[`/paper/${version}.zip`] = (_req, res) => res.writeHead(200, { "content-type": "application/zip", "content-length": bytes.length }).end(bytes);
  routes["/paper/index.json"] = (_req, res) => res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({ id: "test/paper", versions: [offer(version, bytes)] }));
  await cron(w, DAILY + ++day * DAY);
  await subrequests(w, ++runs);
}
const statuses = (packages) => Object.fromEntries(packages.map((p) => [p.version, p.status]));
/** Binding calls (D1, R2, fetch) of the last update request, smoke and switch back included. */
const updateCalls = () => {
  const start = Number([...w.log().matchAll(/package\.update_calls start=(\d+)/g)].at(-1)[1]);
  const end = Number([...w.log().matchAll(/package\.update_calls end=(\d+)/g)].at(-1)[1]);
  return end - start;
};
const smokeLines = () => w.log().split("\n").filter((l) => l.includes("theme.update_smoke"));

test("an update that fails on the newest post is switched back: 200 with reverted, the old version active, logged", async () => {
  const bad = zip("1.1.0", brokenPost);
  await publish("1.1.0", bad);
  const before = contentVersion(w);
  const r = await call(w, "POST", "/packages/update", { kind: "theme", id: "test/paper" });
  assert.equal(r.status, 200, r.text);
  assert.equal(r.json.reverted.version, "1.0.0");
  assert.equal(r.json.reverted.from, "1.1.0");
  assert.match(r.json.reverted.reason, /^\/real-post: /);
  assert.deepEqual(Object.keys(r.json).sort(), ["packages", "reverted", "theme_api"]);
  // Nothing was in the rollback slot before the update: the broken one is plain `installed`, not a Roll back target.
  assert.deepEqual(statuses(r.json.packages), { "1.0.0": "active", "1.1.0": "installed" });
  // The revert path is held to the same subrequest budget as the passing one.
  console.log(`reverted update request binding calls: ${updateCalls()}`);
  assert.ok(updateCalls() <= 45, `${updateCalls()} calls on the revert path`);
  const site = w.query("SELECT theme_package FROM site WHERE id = 1")[0].theme_package;
  assert.match(site, /^test\/paper@1\.0\.0#/);
  assert.equal(contentVersion(w), before + 2, "the update and the switch back each roll pages over");
  const logs = w.query("SELECT kind, detail, error_code FROM system_log WHERE kind IN ('theme.changed', 'theme.update_reverted') ORDER BY id DESC LIMIT 2");
  assert.equal(logs[0].kind, "theme.update_reverted");
  assert.equal(logs[0].error_code, null);
  assert.match(String(logs[0].detail), /^test\/paper@1\.1\.0#[0-9a-f]{16}\n(?:.*\n)*version\t1\.0\.0\nfrom\t1\.1\.0\npath\t\/real-post\ndetail\t.*post\.html/);
  assert.equal(logs[1].kind, "theme.changed");
  assert.match(String(logs[1].detail), /update/);
  assert.match(smokeLines().at(-1), /broken path=\/real-post/);
  // Readers get the version that was there before, on the page the update broke and on the home page.
  for (const path of ["/", "/real-post"]) {
    const res = await fetch(`${w.url}${path}`);
    const html = await res.text();
    assert.equal(res.status, 200, html);
    assert.ok(res.headers.get("x-plumblog-package"), `${path} renders with an installed theme`);
    assert.match(site, new RegExp(`#${res.headers.get("x-plumblog-package")}$`), `${path} renders with 1.0.0`);
  }
  assert.doesNotMatch(w.log(), /theme\.pushed_render_failed/, "no reader page fell back");
});

test("a healthy update stays: no reverted, every page tried, its time logged", async () => {
  const bytes = zip("1.2.0");
  await publish("1.2.0", bytes);
  const t0 = Date.now();
  const r = await call(w, "POST", "/packages/update", { kind: "theme", id: "test/paper" });
  const wall = Date.now() - t0;
  assert.equal(r.status, 200, r.text);
  assert.equal(r.json.reverted, undefined);
  assert.deepEqual(Object.keys(r.json).sort(), ["packages", "theme_api"]);
  assert.equal(statuses(r.json.packages)["1.2.0"], "active");
  assert.equal(statuses(r.json.packages)["1.0.0"], "previous");
  assert.match(w.query("SELECT theme_package FROM site WHERE id = 1")[0].theme_package, /^test\/paper@1\.2\.0#/);
  const line = smokeLines().findLast((l) => !l.includes("update_smoke_times"));
  // Home and the newest post.
  assert.match(line, /fine pages=2 ms=\d+/);
  const times = w.log().split("\n").filter((l) => l.includes("theme.update_smoke_times")).at(-1) ?? "";
  console.log(`smoke cost: ${line.replace(/^.*theme\.update_smoke /, "")}; ${times.replace(/^.*theme\.update_smoke_times /, "")}; whole update ${wall} ms`);
  // Every binding call (D1, R2, fetch) of the whole update request, smoke included: well under the free plan's 50.
  console.log(`update request binding calls: ${updateCalls()}`);
  assert.ok(updateCalls() <= 35, `${updateCalls()} calls`);
  const res = await fetch(`${w.url}/real-post`);
  assert.equal(res.status, 200);
  assert.match(w.query("SELECT theme_package FROM site WHERE id = 1")[0].theme_package, new RegExp(`#${res.headers.get("x-plumblog-package")}$`));
});

test("a failed update after a good one: the rollback slot goes back to what it held, the broken one is removable", async () => {
  // After the healthy 1.2.0 above: 1.2.0 active, 1.0.0 previous (the Roll back target).
  assert.deepEqual(Object.entries(statuses((await call(w, "GET", "/packages")).json.packages)).filter(([, st]) => st !== "installed").sort(), [["1.0.0", "previous"], ["1.2.0", "active"]]);
  const bad = zip("1.3.0", brokenPost);
  await publish("1.3.0", bad);
  const r = await call(w, "POST", "/packages/update", { kind: "theme", id: "test/paper" });
  assert.equal(r.status, 200, r.text);
  assert.equal(r.json.reverted.version, "1.2.0");
  const st = statuses(r.json.packages);
  assert.equal(st["1.2.0"], "active");
  assert.equal(st["1.0.0"], "previous", "Roll back still leads to the version it did before the update");
  assert.equal(st["1.3.0"], "installed", "the broken version is not anyone's rollback target");
  assert.ok(updateCalls() <= 45, `${updateCalls()} calls on the revert path`);
  const rm = await call(w, "DELETE", "/packages/themes/test/paper/1.3.0");
  assert.equal(rm.status, 200, rm.text);
});

test("another switch landed first and the broken update is still in use: nothing is half-switched, 500 package.revert_failed, logged", async () => {
  const bad = zip("1.4.0", brokenPost);
  await publish("1.4.0", bad);
  // A change between the update's activation and the switch back, fired by the activation's own `theme.changed` line:
  // the rollback slot (1.2.0's, the replaced version) is freed, as a second switch would have done.
  w.exec("CREATE TRIGGER race AFTER INSERT ON system_log WHEN NEW.kind = 'theme.changed' AND NEW.detail LIKE '%1.4.0%' BEGIN UPDATE packages SET status = 'installed' WHERE kind = 'theme' AND status = 'previous'; END;");
  const r = await call(w, "POST", "/packages/update", { kind: "theme", id: "test/paper" });
  w.exec("DROP TRIGGER IF EXISTS race;");
  assert.equal(r.status, 500, r.text);
  assert.equal(r.json.error, "package.revert_failed", r.text);
  assert.equal(statuses((await call(w, "GET", "/packages")).json.packages)["1.4.0"], "active", "the packages say what is in use");
  assert.match(w.query("SELECT theme_package FROM site WHERE id = 1")[0].theme_package, /^test\/paper@1\.4\.0#/, "the site names it too");
  const log = w.query("SELECT error_code, detail FROM system_log WHERE kind = 'theme.update_reverted' ORDER BY id DESC LIMIT 1");
  assert.equal(log[0].error_code, "package.revert_failed");
  assert.match(String(log[0].detail), /changed while it was tried/);
});
