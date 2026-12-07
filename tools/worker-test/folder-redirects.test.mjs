// Folder redirects (#450) through the real Worker and local D1: `/category/*` -> `/tag/*` keeps
// the rest of the path, a rule can take a whole folder to one page, a live page or an exact row
// comes first, rules that would chain are refused, at most 50, and edits may swap an exact row
// and a folder rule. The lookup's plan and the cap's SQL: crates/worker/src/d1/folder_redirects.rs.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { startWorker } from "./harness.mjs";

const T = Date.now();
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const hash = createHash("sha256").update(TOKEN).digest("hex");

let worker;
before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T});`,
  });
});
after(async () => {
  await worker?.stop();
});

async function api(method, path, body) {
  const res = await fetch(`${worker.url}/api/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${TOKEN}`, origin: worker.url, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const raw = await res.text();
  return { status: res.status, raw, json: raw ? JSON.parse(raw) : null };
}
const put = async (body) => {
  const r = await api("PUT", "/redirects", body);
  assert.equal(r.status, 204, r.raw);
};
const del = async (from) => {
  const r = await api("DELETE", `/redirects?from=${encodeURIComponent(from)}`);
  assert.equal(r.status, 204, r.raw);
};
/** The answer's status and the path it points at (origin dropped). */
const answer = async (path) => {
  const res = await fetch(`${worker.url}${path}`, { redirect: "manual" });
  const loc = res.headers.get("location");
  await res.arrayBuffer();
  return [res.status, loc && new URL(loc).pathname];
};
const folders = async () => {
  const r = await api("GET", "/redirects");
  assert.equal(r.status, 200, r.raw);
  return r.json.folders.map((f) => [f.from, f.to]);
};

test("a folder rule keeps the rest of the path, or takes the whole folder to one page", async () => {
  await put({ from: "/category/*", to: "/tag/*" });
  await put({ from: "/shop/*", to: "/" });
  assert.deepEqual(await answer("/category/news"), [301, "/tag/news"]);
  assert.deepEqual(await answer("/category/a/b"), [301, "/tag/a/b"]);
  assert.deepEqual(await answer("/shop/cart/1"), [301, "/"]);
  assert.deepEqual(await answer("/category"), [404, null]);
  assert.deepEqual(await folders(), [["/category/*", "/tag/*"], ["/shop/*", "/"]]);
  await del("/shop/*");
  assert.deepEqual(await answer("/shop/cart/1"), [404, null]);
  await del("/category/*");
  assert.deepEqual(await folders(), []);
});

test("a published page and an exact row come before a folder rule", async () => {
  const r = await api("POST", "/posts", { lang: "en", slug: "kept", title: "Kept", markdown: "Words.", status: "published", published_at: T - 1000 });
  assert.equal(r.status, 201, r.raw);
  await put({ from: "/old/*", to: "/" });
  await put({ from: "/old/one", to: "/kept" });
  assert.deepEqual(await answer("/old/one"), [301, "/kept"]);
  assert.deepEqual(await answer("/old/two"), [301, "/"]);
  await del("/old/*");
  await del("/old/one");
  // An old image URL takes an exact row each (guides/import.md): media paths carry ids.
  await put({ from: "/wp-content/uploads/2024/05/a.jpg", to: "/media/1/a.jpg" });
  assert.deepEqual(await answer("/wp-content/uploads/2024/05/a.jpg"), [301, "/media/1/a.jpg"]);
  await del("/wp-content/uploads/2024/05/a.jpg");
});

test("a bad folder rule or one that sends every visitor into another rule is a clear 400", async () => {
  for (const [body, error, field] of [
    [{ from: "/*", to: "/" }, "input.invalid", "from"],
    [{ from: "/a*/*", to: "/" }, "input.invalid", "from"],
    [{ from: "/a/*", to: "/x*" }, "input.invalid", "to"],
    [{ from: "/a/*", to: "/a/b/*" }, "redirect.loop", "to"],
  ]) {
    const r = await api("PUT", "/redirects", body);
    assert.equal(r.status, 400, `${JSON.stringify(body)} ${r.raw}`);
    assert.deepEqual([r.json.error, r.json.field], [error, field], JSON.stringify(body));
  }
  await put({ from: "/a/*", to: "/b/*" });
  const r = await api("PUT", "/redirects", { from: "/b/*", to: "/c/*" });
  assert.deepEqual([r.status, r.json.error, r.json.field], [400, "redirect.loop", "to"]);
  await del("/a/*");
  assert.deepEqual(await folders(), []);
});

test("an edit swaps an exact row and a folder rule, and a folder rule moves", async () => {
  await put({ from: "/x/one", to: "/" });
  await put({ from: "/x/*", to: "/tag/*", replaces: "/x/one" });
  assert.deepEqual(await answer("/x/one"), [301, "/tag/one"]);
  await put({ from: "/y/*", to: "/tag/*", replaces: "/x/*" });
  assert.deepEqual(await folders(), [["/y/*", "/tag/*"]]);
  assert.deepEqual(await answer("/x/one"), [404, null]);
  await put({ from: "/y/two", to: "/", replaces: "/y/*" });
  assert.deepEqual(await folders(), []);
  assert.deepEqual(await answer("/y/two"), [301, "/"]);
  const exact = (await api("GET", "/redirects")).json.redirects.map((r) => r.from);
  assert.deepEqual(exact, ["/y/two"]);
  await del("/y/two");
});

test("at most 50 folder rules: one more is 409 redirect.limit_reached, an edit still fits", async () => {
  for (let i = 0; i < 50; i++) await put({ from: `/f${i}/*`, to: "/" });
  const over = await api("PUT", "/redirects", { from: "/over/*", to: "/" });
  assert.deepEqual([over.status, over.json.error], [409, "redirect.limit_reached"], over.raw);
  await put({ from: "/g0/*", to: "/", replaces: "/f0/*" });
  assert.equal((await folders()).length, 50);
  for (const [from] of await folders()) await del(from);
});
