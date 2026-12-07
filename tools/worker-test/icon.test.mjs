// Site icon, web app manifest, favicon and the default social card image, through the real
// Worker and local D1: the plumblog mark, `site_icon` / `site_image` settings, invalid values
// falling back (and logged), HEAD, and no image tags on a site with no origin.
import { readFileSync } from "node:fs";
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
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T}), ('site_title', '"\u0110\u00E0 L\u1EA1t"', ${T});`,
  });
});
after(async () => {
  await worker?.stop();
});

const get = (path, method = "GET") => fetch(`${worker.url}${path}`, { method, redirect: "manual" });
async function put(key, value) {
  const res = await fetch(`${worker.url}/api/v1/settings/${key}`, {
    method: "PUT",
    headers: { authorization: `Bearer ${TOKEN}`, origin: worker.url, "content-type": "application/json" },
    body: JSON.stringify({ value }),
  });
  assert.equal(res.status, 204, await res.text());
}
/** An empty value is no longer a PUT: unset is a DELETE. */
async function clear(key) {
  const res = await fetch(`${worker.url}/api/v1/settings/${key}`, { method: "DELETE", headers: { authorization: `Bearer ${TOKEN}`, origin: worker.url } });
  assert.equal(res.status, 204, await res.text());
}
/** Plants a value the API now refuses (as an older or hand-edited site may hold), then bumps the content version. */
async function plant(key, value) {
  worker.exec(`INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('${key}', '${JSON.stringify(value).replaceAll("'", "''")}', ${Date.now()});`);
  await put("site_footer", `bump ${Math.random()}`);
}
function putRaw(key, value) {
  return fetch(`${worker.url}/api/v1/settings/${key}`, {
    method: "PUT",
    headers: { authorization: `Bearer ${TOKEN}`, origin: worker.url, "content-type": "application/json" },
    body: JSON.stringify({ value }),
  });
}
async function post(slug, body = {}) {
  const res = await fetch(`${worker.url}/api/v1/posts`, {
    method: "POST",
    headers: { authorization: `Bearer ${TOKEN}`, origin: worker.url, "content-type": "application/json" },
    body: JSON.stringify({ markdown: "Some words here.", status: "published", published_at: T - 1000, slug, title: slug, lang: "en", ...body }),
  });
  assert.equal(res.status, 201, await res.text());
}

test("the default icon is the plum mark, a cached SVG", async () => {
  const res = await get("/icon.svg");
  assert.equal(res.status, 200);
  assert.equal(res.headers.get("content-type"), "image/svg+xml");
  assert.equal(res.headers.get("cache-control"), "public, max-age=300, s-maxage=31536000");
  assert.ok(res.headers.get("etag"));
  const svg = await res.text();
  assert.match(svg, /<rect width="512" height="512" rx="96" fill="#fbf9f8"\/>/, "a rounded light plate, visible on a dark tab");
  assert.match(svg, /fill="#742d5e" fill-rule="evenodd"/, "the plum");
  assert.match(svg, /fill="#608b5d"/, "the leaf");
  assert.doesNotMatch(svg, /<text/, "no letter");
  const mask = await get("/icon-maskable.svg");
  assert.equal(mask.status, 200);
  assert.equal(mask.headers.get("content-type"), "image/svg+xml");
  assert.equal(mask.headers.get("cache-control"), "public, max-age=300, s-maxage=31536000");
  assert.match(await mask.text(), /<rect width="512" height="512" fill="#fbf9f8"\/><g transform="translate\(93 74\) scale\(3\.6\)">/);
  assert.equal((await get("/icon-maskable.svg", "HEAD")).status, 200);
  const head = await get("/icon.svg", "HEAD");
  assert.equal(head.status, 200);
  assert.equal(head.headers.get("content-type"), "image/svg+xml");
  assert.equal(await head.text(), "");
});

test("the manifest is what an installable app needs", async () => {
  const res = await get("/manifest.webmanifest");
  assert.equal(res.status, 200);
  assert.equal(res.headers.get("content-type"), "application/manifest+json");
  const m = await res.json();
  assert.equal(m.name, "\u0110\u00E0 L\u1EA1t");
  assert.equal(m.short_name, "\u0110\u00E0 L\u1EA1t");
  assert.equal(m.start_url, "/");
  assert.equal(m.scope, "/");
  assert.equal(m.display, "standalone");
  assert.equal(m.lang, "en");
  assert.equal(m.dir, "ltr");
  assert.match(m.theme_color, /^#[0-9a-f]{6}$/);
  assert.deepEqual(m.icons, [
    { src: "/icon.svg", sizes: "any", type: "image/svg+xml", purpose: "any" },
    { src: "/icon-maskable.svg", sizes: "any", type: "image/svg+xml", purpose: "maskable" },
    { src: "/icon-192.png", sizes: "192x192", type: "image/png", purpose: "any" },
    { src: "/icon-512.png", sizes: "512x512", type: "image/png", purpose: "any" },
  ]);
  assert.equal(res.headers.get("cache-control"), "public, max-age=300, s-maxage=31536000");
  assert.ok(res.headers.get("etag"), "versioned ETag kept");
  const head = await get("/manifest.webmanifest", "HEAD");
  assert.equal(head.status, 200);
  assert.equal(head.headers.get("content-type"), "application/manifest+json");
  const home = await (await get("/")).text();
  assert.match(home, /<link rel="icon" href="\/icon\.svg">/);
  assert.match(home, /<link rel="manifest" href="\/manifest\.webmanifest">/);
});

test("the default PNG icons come with the deploy, linked on a new site", async () => {
  for (const [path, size] of [["/apple-touch-icon.png", 180], ["/icon-192.png", 192], ["/icon-512.png", 512]]) {
    const res = await get(path);
    assert.equal(res.status, 200, path);
    assert.equal(res.headers.get("content-type"), "image/png");
    assert.equal(res.headers.get("cache-control"), "public, max-age=300, s-maxage=31536000");
    const bytes = Buffer.from(await res.arrayBuffer());
    assert.deepEqual(bytes, readFileSync(new URL(`../../web/icons/site-${size}.png`, import.meta.url)), path);
    assert.equal((await get(path, "HEAD")).status, 200, path);
  }
  assert.match(await (await get("/")).text(), /<link rel="apple-touch-icon" href="\/apple-touch-icon\.png">/);
});

test("a long title is cut for short_name only", async () => {
  await put("site_title", "M\u1ED9t cu\u1ED1n s\u1ED5 tay r\u1EA5t d\u00E0i v\u1EC1 nh\u1EEFng chuy\u1EC7n nh\u1ECF");
  const m = await (await get("/manifest.webmanifest")).json();
  assert.equal(m.name, "M\u1ED9t cu\u1ED1n s\u1ED5 tay r\u1EA5t d\u00E0i v\u1EC1 nh\u1EEFng chuy\u1EC7n nh\u1ECF");
  assert.equal(m.short_name, "M\u1ED9t cu\u1ED1n s\u1ED5");
  await put("site_title", "\u0110\u00E0 L\u1EA1t");
});

test("/favicon.ico redirects to the icon (302, cached for an hour)", async () => {
  const res = await get("/favicon.ico");
  assert.equal(res.status, 302);
  assert.equal(res.headers.get("cache-control"), "public, max-age=3600");
  assert.equal(res.headers.get("location"), `${worker.url}/icon.svg`);
});

// The 302 is kept under the versioned page key, so repeats are answered by entry.mjs (no wasm).
test("/favicon.ico is cached at the edge by content version", async () => {
  await put("site_title", "Favicon Cache"); // new content version: the next request is a miss
  const first = await get("/favicon.ico");
  assert.equal(first.status, 302);
  assert.equal(first.headers.get("x-plumblog-cache"), "miss");
  assert.equal(first.headers.get("x-plumblog-entry"), null, "a miss runs wasm");
  let hit;
  for (let i = 0; i < 40 && !hit; i++) {
    const r = await get("/favicon.ico");
    if (r.headers.get("x-plumblog-cache") === "hit") hit = r;
    else await new Promise((ok) => setTimeout(ok, 100));
  }
  assert.ok(hit, "never served from cache");
  assert.equal(hit.status, 302);
  assert.equal(hit.headers.get("x-plumblog-entry"), "js", "a hit loads no wasm");
  assert.equal(hit.headers.get("location"), `${worker.url}/icon.svg`);
  assert.equal(hit.headers.get("cache-control"), "public, max-age=3600");
  assert.equal(hit.headers.get("x-content-type-options"), "nosniff", "security headers on a cached redirect");
  // A content-version bump (a new site_icon) misses and shows the new target.
  await put("site_icon", "/media/4/fav.png");
  const after = await get("/favicon.ico");
  assert.equal(after.headers.get("x-plumblog-cache"), "miss");
  assert.equal(after.headers.get("location"), `${worker.url}/media/4/fav.png`);
  await clear("site_icon");
  await put("site_title", "\u0110\u00E0 L\u1EA1t");
});

test("site_icon replaces the mark in the page, the manifest and the favicon redirect", async () => {
  await put("site_icon", "/media/3/icon.png");
  assert.match(await (await get("/")).text(), /<link rel="icon" href="\/media\/3\/icon\.png">/);
  const m = await (await get("/manifest.webmanifest")).json();
  assert.equal(m.icons[0].src, "/media/3/icon.png");
  assert.deepEqual(m.icons.map((i) => i.purpose), ["any"]);
  assert.equal((await get("/favicon.ico")).headers.get("location"), `${worker.url}/media/3/icon.png`);
});

test("an off-site site_icon wins on /favicon.ico too", async () => {
  await put("site_icon", "https://cdn.example/\u1EA3nh.png");
  const res = await get("/favicon.ico");
  assert.equal(res.status, 302);
  assert.equal(res.headers.get("location"), "https://cdn.example/%E1%BA%A3nh.png");
  await clear("site_icon");
});

test("an invalid site_icon falls back to the mark and is logged", async () => {
  await plant("site_icon", "javascript:alert(1)");
  assert.match(await (await get("/")).text(), /<link rel="icon" href="\/icon\.svg">/);
  const warned = /settings\.bad_value key=site_icon/;
  for (const end = Date.now() + 5000; !warned.test(worker.log()) && Date.now() < end; ) await new Promise((r) => setTimeout(r, 50));
  assert.match(worker.log(), warned);
  await clear("site_icon");
});

test("PUT refuses a site_icon or site_image the reader would ignore, and stores nothing", async () => {
  const bad = ["http://x.test/i.png", "//host/x", "data:image/png;base64,AAAA", "javascript:alert(1)", "/media/%2e%2e/x", "/media/../x", "/media/a b", 'https://x.test/"', "/other/x", `https://x.test/${"a".repeat(2034)}`, "", 7, null];
  for (const key of ["site_icon", "site_image"]) {
    for (const value of bad) {
      const res = await putRaw(key, value);
      assert.equal(res.status, 400, `${key} ${JSON.stringify(value).slice(0, 40)}`);
      assert.deepEqual(await res.json(), { error: "input.invalid", field: "value" });
    }
    const list = await (await fetch(`${worker.url}/api/v1/settings`, { headers: { authorization: `Bearer ${TOKEN}` } })).json();
    assert.equal(list.settings[key], undefined, `${key} stays unset`);
  }
  assert.equal((await putRaw("site_icon", "https://x.test/i.png")).status, 204);
  assert.equal((await putRaw("site_icon", "/media/a.png")).status, 204);
  const del = await fetch(`${worker.url}/api/v1/settings/site_icon`, { method: "DELETE", headers: { authorization: `Bearer ${TOKEN}`, origin: worker.url } });
  assert.equal(del.status, 204);
});

test("site_image is the social card of pages without a cover; a cover still wins", async () => {
  await put("site_image", "/media/9/card.png");
  const home = await (await get("/")).text();
  assert.match(home, /<meta property="og:image" content="https:\/\/blog\.test\/media\/9\/card\.png">/);
  assert.match(home, /<meta name="twitter:image" content="https:\/\/blog\.test\/media\/9\/card\.png">/);
  await post("plain");
  assert.match(await (await get("/plain")).text(), /og:image" content="https:\/\/blog\.test\/media\/9\/card\.png"/);
  await plant("site_image", "ftp://nope/c.png");
  assert.doesNotMatch(await (await get("/")).text(), /og:image/);
});

test("no origin means no image tags", async () => {
  const bare = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('site_image', '"/media/9/card.png"', ${T});`,
  });
  try {
    const home = await (await fetch(`${bare.url}/`)).text();
    assert.doesNotMatch(home, /og:image|twitter:image/);
  } finally {
    await bare.stop();
  }
});
