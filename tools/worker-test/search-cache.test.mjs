// Reader search results in the Cache API, served by the JS entry (crates/worker/js/entry.mjs)
// without loading wasm. The key is the page key plus `?q=<normalised query>`; the query is
// normalised the same way in JS (the key) and in Rust (pages::search::clean, what is rendered
// and echoed as typed, case kept), so variants sharing a key render the same bytes: the tests
// below hold both to that.
import assert from "node:assert/strict";
import { after, before, describe, test } from "node:test";

import { DatabaseSync } from "node:sqlite";

import { cacheFile, seedSample, startWorker } from "./harness.mjs";

// Each request from its own IPv6 /64: the hit polls and variants send more uncached searches a
// minute than the per-address search limit allows (that limit: rate-limits.test.mjs).
let client = 0;
const fetch = (url, init = {}) =>
  globalThis.fetch(url, { ...init, headers: { "cf-connecting-ip": `2001:db8:5c:${(++client).toString(16)}::1`, ...init.headers } });

const MARK = "x-plumblog-entry";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const url = (path, q) => (q === undefined ? path : `${path}?q=${encodeURIComponent(q)}`);
const COOKIE = { headers: { cookie: "plumblog_session=x" } };

async function read(w, path, init = {}) {
  const res = await fetch(`${w.url}${path}`, { redirect: "manual", ...init });
  return { res, body: await res.text() };
}

/** Polls until `path` is a cache hit; the write runs after the response. */
async function hit(w, path) {
  for (let i = 0; i < 30; i++) {
    const r = await read(w, path);
    if (r.res.headers.get("x-plumblog-cache") === "hit") return r;
    await sleep(100);
  }
  assert.fail(`${path} never came from cache`);
}

/** Post links in the result list, in order. */
const hits = (html) => {
  const list = html.split('<ol class="posts">')[1]?.split("</ol>")[0] ?? "";
  return [...list.matchAll(/href="([^"]+)"/g)].map((m) => m[1]).filter((h) => !h.startsWith("/tag/"));
};

/** Cache API keys holding `part`. */
function cacheKeys(w, part) {
  const db = new DatabaseSync(cacheFile(w.state));
  try {
    db.exec("PRAGMA busy_timeout = 5000");
    return db.prepare("SELECT key FROM _mf_entries WHERE key LIKE ?").all(`%${part}%`).map((r) => r.key);
  } finally {
    db.close();
  }
}

async function versionId(w) {
  const res = await fetch(`${w.url}/healthz`);
  await res.text();
  return res.headers.get("x-plumblog-version");
}

describe("search cache", () => {
  let w;
  before(async () => {
    w = await startWorker();
    await seedSample(w);
  });
  after(async () => {
    await w?.stop();
  });

  test("a cacheable search miss comes from wasm with a public Cache-Control and no ETag", async () => {
    const r = await read(w, url("/search", "duong"));
    assert.equal(r.res.status, 200);
    assert.equal(r.res.headers.get(MARK), null);
    assert.equal(r.res.headers.get("x-plumblog-cache"), "miss");
    assert.equal(r.res.headers.get("cache-control"), "public, max-age=0, must-revalidate, s-maxage=86400");
    assert.equal(r.res.headers.get("etag"), null);
    const h = await hit(w, url("/search", "duong"));
    assert.equal(h.res.headers.get(MARK), "js");
    assert.equal(h.body, r.body);
    assert.equal(h.res.headers.get("cache-control"), r.res.headers.get("cache-control"));
    assert.equal(h.res.headers.get("etag"), null);
  });

  test("the key is the page key plus ?q=<normalised query>", async () => {
    await hit(w, url("/search", "  Small\tTOOLS  "));
    const id = await versionId(w);
    const v = w.query("SELECT content_version FROM site WHERE id = 1")[0].content_version;
    assert.deepEqual(cacheKeys(w, "Small"), [`${w.url}/__page/${id}/v${v}/search?q=Small%20TOOLS`]);
  });

  // Every variant is rendered by wasm (a Cookie bypasses the cache) and must equal what the
  // entry serves for it from the one entry they share.
  const SHARED = [
    // Rust's whitespace (Unicode White_Space): U+3000, U+00A0 and U+0085 are spaces.
    ["Da Lat", ["  Da   Lat ", "Da\u3000\u00A0Lat\u0085", "Da\tLat\n"]],
    // The cap counts code points (U+1F600 is two UTF-16 units in JS).
    ["\u{1F600}".repeat(100), ["\u{1F600}".repeat(150)]],
    // The cap lands on a space, which is trimmed after the cut.
    ["a".repeat(99) + " b", [" " + "a".repeat(99) + "   c d"]],
  ];
  for (const [first, others] of SHARED) {
    test(`variants of ${JSON.stringify(first.slice(0, 12))} share one entry with wasm's bytes`, async () => {
      await hit(w, url("/search", first));
      for (const q of [first, ...others]) {
        const wasm = await read(w, url("/search", q), COOKIE);
        assert.equal(wasm.res.headers.get(MARK), null, q);
        const js = await read(w, url("/search", q));
        assert.equal(js.res.headers.get(MARK), "js", `${JSON.stringify(q)} shares the entry`);
        assert.equal(js.res.headers.get("x-plumblog-cache"), "hit", q);
        assert.equal(js.body, wasm.body, `${JSON.stringify(q)}: same bytes as wasm`);
      }
    });
  }

  test("case variants get their own entries, each with wasm's bytes and the same results", async () => {
    const variants = ["Da Lat", "da lat", "DA LAT"];
    const bodies = [];
    for (const q of variants) {
      const r = await hit(w, url("/search", q));
      assert.equal(r.body, (await read(w, url("/search", q), COOKIE)).body, q);
      bodies.push(r.body);
    }
    assert.ok(hits(bodies[0]).includes("/notes-from-da-lat"));
    for (const b of bodies) assert.deepEqual(hits(b), hits(bodies[0]), "search ignores case");
    assert.equal(new Set(bodies).size, variants.length, "each echoes its own case");
    // LIKE ignores ASCII case, so compare the keys exactly.
    const keys = cacheKeys(w, "/search?q=");
    for (const q of variants) assert.equal(keys.filter((k) => k.endsWith(`/search?q=${encodeURIComponent(q)}`)).length, 1, q);
  });

  test("the query is echoed as typed, on the wasm miss and on the JS hit", async () => {
    const q = "\u0110\u00E0 L\u1EA1t"; // Da Lat with d-stroke and marks
    const echoed = (body) => {
      assert.match(body, new RegExp(`value="${q}"`), "search box");
      const status = body.split('class="search-count"')[1]?.split("</p>")[0] ?? "";
      assert.ok(status.includes(q), `status line: ${status}`);
      assert.ok(hits(body).includes("/notes-from-da-lat"));
    };
    const miss = await read(w, url("/search", `  ${q} `));
    assert.equal(miss.res.headers.get(MARK), null);
    assert.equal(miss.res.headers.get("x-plumblog-cache"), "miss");
    echoed(miss.body);
    const h = await hit(w, url("/search", q));
    assert.equal(h.res.headers.get(MARK), "js");
    echoed(h.body);
  });

  test("unknown parameters and a second q do not split the entry; wasm reads the first q", async () => {
    await hit(w, url("/search", "reading"));
    for (const p of ["/search?q=reading&utm_source=x", "/search?q=reading&q=other", "/search?utm=1&q=%20reading"]) {
      const js = await read(w, p);
      assert.equal(js.res.headers.get(MARK), "js", p);
      assert.equal(js.body, (await read(w, p, COOKIE)).body, p);
    }
  });

  test("an empty or blank query shares the form's entry, at /search and at /vi/search?q=", async () => {
    await hit(w, "/search");
    for (const p of ["/search?q=", "/search?q=%20%20", "/search?x=1"]) {
      const js = await read(w, p);
      assert.equal(js.res.headers.get(MARK), "js", p);
      assert.equal(js.body, (await read(w, p, COOKIE)).body, p);
    }
    await hit(w, "/vi/search?q=");
    assert.equal((await read(w, "/vi/search?q=%20")).res.headers.get(MARK), "js");
  });

  // Each group once: first-post has a vi version (which does not say "tools"), so vi never
  // gets it; why-small-tools has none and stands for its group at its own URL.
  test("a language gets another language's post only for a group it has no version of", async () => {
    const en = await hit(w, url("/search", "tools"));
    const vi = await hit(w, url("/vi/search", "tools"));
    assert.ok(hits(en.body).includes("/why-small-tools"));
    assert.deepEqual(hits(vi.body), ["/why-small-tools"]);
    const viCu = await hit(w, url("/vi/search", "cong cu"));
    assert.deepEqual(hits(viCu.body), ["/vi/bai-viet-dau-tien"]);
    const enCu = await hit(w, url("/search", "cong cu"));
    assert.deepEqual(hits(enCu.body), []);
    assert.match(vi.body, /action="\/vi\/search"/);
    assert.doesNotMatch(en.body, /action="\/vi\/search"/);
  });

  test("a content write makes the same query a wasm miss that shows the new post", async () => {
    const q = "zebracrossing";
    const before = await hit(w, url("/search", q));
    assert.deepEqual(hits(before.body), []);
    // An edit as the store writes it: post and search text in one batch, content version bumped.
    const id = w.query("SELECT id FROM posts WHERE slug = 'first-post' AND lang = 'en'")[0].id;
    w.exec(
      `UPDATE posts SET title = 'Zebracrossing notes' WHERE id = ${id}; ` +
        `UPDATE posts_fts SET title = 'Zebracrossing notes' WHERE rowid = ${id}; ` +
        "UPDATE site SET content_version = content_version + 1",
    );
    const after = await read(w, url("/search", q));
    assert.equal(after.res.headers.get(MARK), null, "stale entry served");
    assert.equal(after.res.headers.get("x-plumblog-cache"), "miss");
    assert.deepEqual(hits(after.body), ["/first-post"]);
    assert.deepEqual(hits((await hit(w, url("/search", q))).body), ["/first-post"]);
  });

  for (const [name, headers] of [["Cookie", { cookie: "a=b" }], ["Authorization", { authorization: "Bearer x" }]]) {
    test(`a request with ${name} is never served from or stored to the cache`, async () => {
      await hit(w, url("/search", "plum"));
      const r = await read(w, url("/search", "plum"), { headers });
      assert.equal(r.res.headers.get(MARK), null);
      assert.notEqual(r.res.headers.get("x-plumblog-cache"), "hit");
      const q = `onlywith${name.toLowerCase()}`;
      for (let i = 0; i < 3; i++) {
        assert.equal((await read(w, url("/search", q), { headers })).res.headers.get(MARK), null);
        await sleep(100);
      }
      assert.deepEqual(cacheKeys(w, q), []);
    });
  }

  test("redirects, 404s and non-searches are not cached", async () => {
    const cases = [
      ["/xx/search?q=nocache1", 404], // not a site language
      ["/en/search?q=nocache2", 301], // the default language's search is /search
      ["/search/?q=nocache3", 301],
      ["/vi/search/?q=nocache4", 301],
    ];
    for (const [p, status] of cases) {
      for (let i = 0; i < 3; i++) {
        const r = await read(w, p);
        assert.equal(r.res.status, status, p);
        assert.equal(r.res.headers.get(MARK), null, p);
        await sleep(100);
      }
      assert.deepEqual(cacheKeys(w, p.split("=")[1]), [], p);
    }
  });

  test("HEAD on a cached search is a hit from the entry; POST never is", async () => {
    await hit(w, url("/search", "screens"));
    const head = await fetch(`${w.url}${url("/search", "screens")}`, { method: "HEAD" });
    assert.equal(head.headers.get(MARK), "js");
    assert.equal(head.headers.get("x-plumblog-cache"), "hit");
    const post = await fetch(`${w.url}${url("/search", "screens")}`, { method: "POST" });
    await post.arrayBuffer();
    assert.equal(post.headers.get(MARK), null);
  });

  // A fresh isolate (same D1 and cache; entries moved to the new version id, as one version's
  // second isolate would find them) answers a repeated search without loading wasm.
  test("a repeated search in a new isolate never loads wasm", async () => {
    const warm = await hit(w, url("/search", "Da Lat"));
    const oldId = await versionId(w);
    await w.stop({ keepState: true });
    w = await startWorker({ state: w.state, port: Number(new URL(w.url).port) });
    const newId = await versionId(w);
    const db = new DatabaseSync(cacheFile(w.state));
    try {
      db.exec("PRAGMA busy_timeout = 5000");
      const n = db.prepare("UPDATE _mf_entries SET key = replace(key, ?, ?) WHERE key LIKE ?").run(`/__page/${oldId}/`, `/__page/${newId}/`, `%/__page/${oldId}/%`).changes;
      assert.ok(n > 0);
    } finally {
      db.close();
    }
    for (const q of ["Da Lat", " Da  Lat "]) {
      const r = await read(w, url("/search", q));
      assert.equal(r.res.headers.get(MARK), "js", q);
      assert.equal(r.res.headers.get("x-plumblog-cache"), "hit", q);
      assert.equal(r.res.headers.get("x-plumblog-wasm"), null, `${q}: loaded wasm`);
      assert.equal(r.body, warm.body, q);
    }
    const miss = await read(w, url("/search", "never searched before"));
    assert.equal(miss.res.headers.get("x-plumblog-wasm"), "loaded", "the marker works: a miss loads wasm");
  });
});
