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

test("an exact row and a folder rule that send a visitor round are refused, either order (#502)", async () => {
  const refused = async (body) => {
    const r = await api("PUT", "/redirects", body);
    assert.deepEqual([r.status, r.json?.error, r.json?.field], [400, "redirect.loop", "to"], JSON.stringify(body));
  };
  // Exact row first: /c -> /a/x, then /a/* -> /c would send /c round.
  await put({ from: "/c", to: "/a/x" });
  await refused({ from: "/a/*", to: "/c" });
  await put({ from: "/a/*", to: "/d" });
  assert.deepEqual(await answer("/a/x"), [301, "/d"]);
  await del("/a/*");
  await del("/c");
  // Folder rule first, then the exact row that closes the loop, directly or through another row.
  await put({ from: "/a/*", to: "/c" });
  await refused({ from: "/c", to: "/a/x" });
  await put({ from: "/c", to: "/e" });
  await refused({ from: "/e", to: "/a/y" });
  assert.deepEqual(await answer("/c"), [301, "/e"]);
  await del("/c");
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

const get = (path) => fetch(`${worker.url}${path}`, { redirect: "manual" });
/** Every 301 hop from `path` (path and query, origin dropped) until an answer that is no 301. */
const hops = async (path) => {
  const seen = [];
  for (let at = path; seen.length < 4; ) {
    const res = await get(at);
    const loc = res.headers.get("location");
    await res.arrayBuffer();
    if (res.status !== 301) return seen;
    const u = new URL(loc);
    at = u.pathname + u.search;
    seen.push(at);
  }
  return seen;
};

test("a folder 301 keeps the query string and is kept an hour by browsers, never by the edge, like an exact row", async () => {
  await put({ from: "/qf/*", to: "/tag/*" });
  await put({ from: "/qx", to: "/tag/x" });
  for (const [path, want] of [
    ["/qf/a?utm=1", "/tag/a?utm=1"],
    ["/qx?utm=1", "/tag/x?utm=1"],
  ]) {
    for (let i = 0; i < 2; i++) {
      const res = await get(path);
      const loc = new URL(res.headers.get("location"));
      assert.deepEqual([res.status, loc.pathname + loc.search], [301, want], path);
      assert.equal(res.headers.get("cache-control"), "public, max-age=3600", path);
      assert.notEqual(res.headers.get("x-plumblog-cache"), "hit", `${path}: read each time`);
      assert.equal(res.headers.get("x-plumblog-entry"), null, `${path}: wasm answered`);
      await res.arrayBuffer();
      await new Promise((r) => setTimeout(r, 200));
    }
  }
  // A trailing slash is first the one canonical-URL 301 every path gets; the query rides both.
  assert.deepEqual(await hops("/qf/a/?utm=1&b=2"), ["/qf/a?utm=1&b=2", "/tag/a?utm=1&b=2"]);
  await del("/qf/*");
  await del("/qx");
});

test("a trailing slash and any encoding of a path match a folder rule as they match an exact row", async () => {
  await put({ from: "/category/*", to: "/tag/*" });
  await put({ from: "/chuy\u00ean-m\u1ee5c/*", to: "/tag/*" });
  await put({ from: "/one/T\u00e2m-l\u00fd", to: "/tag/one" });
  const enc = "T%C3%A2m-l%C3%BD";
  const lower = enc.replace(/%[0-9A-F]{2}/g, (h) => h.toLowerCase());
  // Another spelling may first get the one canonical-URL 301 every path gets (no trailing
  // slash), as it does for an exact row; then the rule answers. Same hops for both kinds.
  const rest = (list, folder) => list.slice(0, -1).map((h) => h.replace(folder, "/"));
  for (const spelling of [enc, `${enc}/`, lower, `${lower}/`]) {
    const f = await hops(`/category/${spelling}`);
    const e = await hops(`/one/${spelling}`);
    assert.deepEqual([f.at(-1), e.at(-1)], [`/tag/${enc}`, "/tag/one"], spelling);
    assert.deepEqual(rest(f, "/category/"), rest(e, "/one/"), `same hops: ${spelling}`);
    assert.ok(f.length <= 2, `${spelling}: ${f}`);
  }
  const folder = "/chuy%C3%AAn-m%E1%BB%A5c";
  for (const path of [`${folder}/abc`, `${folder}/abc/`, `${folder.toLowerCase()}/abc/`]) {
    const f = await hops(path);
    assert.equal(f.at(-1), "/tag/abc", path);
    assert.ok(f.length <= 2, `${path}: ${f}`);
  }
  assert.deepEqual(await folders(), [["/category/*", "/tag/*"], [`${folder}/*`, "/tag/*"]]);
  await del("/category/*");
  await del("/chuy\u00ean-m\u1ee5c/*");
  await del("/one/T\u00e2m-l\u00fd");
});

test("adding or deleting a folder rule moves the content version, as an exact row does", async () => {
  const r = await api("POST", "/posts", { markdown: "Words.", status: "published", published_at: T - 86_400_000, lang: "en", slug: "fv-live", title: "V" });
  assert.equal(r.status, 201, r.raw);
  const cached = async () => {
    for (let i = 0; i < 20; i++) {
      const res = await get("/en/fv-live");
      await res.arrayBuffer();
      if (res.headers.get("x-plumblog-cache") === "hit") return true;
      await new Promise((x) => setTimeout(x, 100));
    }
    return false;
  };
  const next = async () => {
    const res = await get("/en/fv-live");
    await res.arrayBuffer();
    return res.headers.get("x-plumblog-cache");
  };
  assert.ok(await cached(), "never came from the cache");
  await put({ from: "/fv/*", to: "/tag/*" });
  assert.equal(await next(), "miss", "a new rule moved the version");
  assert.ok(await cached());
  await del("/fv/*");
  assert.equal(await next(), "miss", "a deleted rule moved the version");
});
