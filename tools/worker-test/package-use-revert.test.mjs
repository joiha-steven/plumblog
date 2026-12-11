// A theme version switched to by hand (Use, Roll back) that cannot render the site is not kept
// (docs/decisions/2026-12-11-use-auto-revert.md), through the real Worker: PUT /api/v1/packages/themes/active
// makes it active, renders home and the newest post with it, and when one fails puts back what it replaced,
// logs `theme.use_reverted` and answers `reverted`. A healthy Use and `{default: true}` work as before.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { startWorkers } from "./harness.mjs";
import { themeDoc } from "./package-theme.mjs";
import { minisignKey, packageZip } from "./package-zip.mjs";

const DAY = 86_400_000;
const T = Date.now();
const sha = (b) => createHash("sha256").update(b).digest("hex");
const OWNER = randomBytes(32).toString("base64url");
const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(OWNER)}', 1, ${T}, ${T + DAY});`,
  `INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
    VALUES ('post', 0, 'en', 'real-post', 'published', ${T - 1000}, 1, 'Real post', 'x', '<p>x</p>', ${T}, ${T});`,
  "UPDATE posts SET translation_group = id WHERE slug = 'real-post';",
].join("\n");

const K = minisignKey();
const zip = (version, alter) => packageZip(Buffer.from(JSON.stringify(themeDoc(version, { alter }))), [], K);
/** A post page template that fails on a real post only: the home page and the load never touch it. */
const brokenPost = (f) => {
  const was = f["templates/post.html"];
  f["templates/post.html"] = was.replace("<h1>{{ post.title }}</h1>", "<h1>{{ post.nope.deeper }}</h1>");
  assert.notEqual(f["templates/post.html"], was, "the post title line is still in spring's post.html");
};

async function call(w, method, path, body) {
  const headers = { origin: w.url, cookie: `__Host-plumblog_session=${OWNER}` };
  if (body !== undefined) headers["content-type"] = Buffer.isBuffer(body) ? "application/zip" : "application/json";
  const res = await fetch(`${w.url}/api/v1${path}`, { method, headers, body: Buffer.isBuffer(body) ? body : body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}

let w;
const use = (version) => call(w, "PUT", "/packages/themes/active", { id: "test/paper", version });
const statuses = (packages) => Object.fromEntries(packages.map((p) => [p.version, p.status]));
const site = () => w.query("SELECT theme_package FROM site WHERE id = 1")[0].theme_package;
/** Binding calls (D1, R2, fetch) of the last Use request, smoke and switch back included. */
const useCalls = () => {
  const num = (what) => Number([...w.log().matchAll(new RegExp(`package\\.use_calls ${what}=(\\d+)`, "g"))].at(-1)[1]);
  return num("end") - num("start");
};
const home = async () => {
  const res = await fetch(`${w.url}/`);
  assert.equal(res.status, 200, await res.text());
  return res.headers.get("x-plumblog-package");
};
const fields = (detail) => Object.fromEntries(String(detail).split("\n").filter((l) => l.includes("\t")).map((l) => l.split("\t")));

before(async () => {
  [w] = await startWorkers([{ seedSql }]);
  for (const [v, alter] of [["1.0.0"], ["1.1.0", brokenPost], ["1.2.0"]]) {
    const made = await call(w, "POST", "/packages/zip", zip(v, alter));
    assert.equal(made.status, 201, made.text);
  }
});
after(() => w?.stop());

test("the bundled theme was in use: a failing Use leaves it in use and the rollback slot as it was", async () => {
  assert.equal((await use("1.0.0")).status, 200);
  const off = await call(w, "PUT", "/packages/themes/active", { default: true });
  assert.deepEqual(statuses(off.json.packages), { "1.0.0": "previous", "1.1.0": "installed", "1.2.0": "installed" });
  const r = await use("1.1.0");
  assert.equal(r.status, 200, r.text);
  assert.equal(r.json.reverted.id, "test/paper");
  assert.equal(r.json.reverted.version, "1.1.0");
  assert.equal(r.json.reverted.back_id, "");
  assert.equal(r.json.reverted.back_version, "");
  assert.match(r.json.reverted.reason, /^\/real-post: /);
  assert.deepEqual(statuses(r.json.packages), { "1.0.0": "previous", "1.1.0": "installed", "1.2.0": "installed" });
  assert.equal(site(), null);
  assert.equal(await home(), null, "the bundled theme serves");
  const log = w.query("SELECT detail, error_code FROM system_log WHERE kind = 'theme.use_reverted'");
  assert.equal(log.length, 1);
  const f = fields(log[0].detail);
  assert.deepEqual([f.id, f.version, f.back_id ?? "", f.back_version ?? "", f.path], ["test/paper", "1.1.0", "", "", "/real-post"]);
});

test("a healthy Use is unchanged: active, the old one in the rollback slot, no reverted", async () => {
  const r = await use("1.2.0");
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(Object.keys(r.json), ["packages"]);
  assert.equal(statuses(r.json.packages)["1.2.0"], "active");
  assert.match(site(), /^test\/paper@1\.2\.0#/);
  assert.ok(useCalls() <= 35, `${useCalls()} calls on the healthy path`);
  assert.equal((await use("1.2.0")).status, 200, "using the active version again is a no-op");
});

test("a failing Use keeps the active theme and its rollback slot, and readers still get the active theme", async () => {
  assert.equal((await use("1.0.0")).status, 200);
  assert.deepEqual(statuses((await call(w, "GET", "/packages")).json.packages), { "1.0.0": "active", "1.1.0": "installed", "1.2.0": "previous" });
  const r = await use("1.1.0");
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(r.json.reverted.back_version, "1.0.0");
  assert.equal(r.json.reverted.back_id, "test/paper");
  assert.deepEqual(statuses(r.json.packages), { "1.0.0": "active", "1.1.0": "installed", "1.2.0": "previous" });
  console.log(`reverted Use request binding calls: ${useCalls()}`);
  assert.ok(useCalls() <= 45, `${useCalls()} calls on the revert path`);
  assert.match(site(), /^test\/paper@1\.0\.0#/);
  assert.match(site(), new RegExp(`#${await home()}$`));
  const log = w.query("SELECT kind, detail FROM system_log WHERE kind IN ('theme.changed', 'theme.use_reverted') ORDER BY id DESC LIMIT 2");
  assert.equal(log[0].kind, "theme.use_reverted");
  assert.deepEqual(
    (({ id, version, back_id, back_version }) => [id, version, back_id, back_version])(fields(log[0].detail)),
    ["test/paper", "1.1.0", "test/paper", "1.0.0"],
  );
  assert.equal(log[1].kind, "theme.changed", "the activation's own line comes first");
});

test("Roll back to a version that no longer renders is guarded too", async () => {
  // 1.0.0 active, 1.1.0 (broken) in the rollback slot, as if a theme file had gone bad since.
  await w.exec("UPDATE packages SET status = 'installed' WHERE status = 'previous'; UPDATE packages SET status = 'previous' WHERE version = '1.1.0';");
  const r = await use("1.1.0");
  assert.equal(r.status, 200, r.text);
  assert.equal(r.json.reverted.version, "1.1.0");
  assert.deepEqual(statuses(r.json.packages), { "1.0.0": "active", "1.1.0": "previous", "1.2.0": "installed" });
  assert.match(site(), /^test\/paper@1\.0\.0#/);
});

test("back to the bundled theme is not tried and works as before", async () => {
  const r = await call(w, "PUT", "/packages/themes/active", { default: true });
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(Object.keys(r.json), ["packages"]);
  assert.equal(statuses(r.json.packages)["1.0.0"], "previous");
  assert.equal(site(), null);
});
