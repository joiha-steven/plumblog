// scripts/demo-import fills a fresh site with the demo seed, and a second run changes nothing.
// Real Worker over HTTP; the importer runs as a child process with an owner token in its environment.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";

const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const token = `plb_${randomBytes(32).toString("base64url")}`;
let w;

// The seed: 50 posts and 3 pages; 10 groups with translations and the languages of each.
const GROUPS = {
  welcome: ["en", "ja", "vi"],
  tour: ["en", "fr"],
  coffee: ["en", "es"],
  "pgt-1": ["en", "es", "ja"],
  "pgt-3": ["en", "fr"],
  "bws-6": ["de", "en", "fr"],
  "not-1": ["de", "en"],
  "not-2": ["en", "pt-br"],
  "night-train": ["de", "en"],
  letterpress: ["en", "zh-hant"],
};

before(async () => {
  w = await startWorker({
    seedSql: [
      `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
      // Like the demo before the swap: site language en, multilang left at its default (off).
      `INSERT INTO settings (key, value_json, updated_at) VALUES ('site_lang', '"en"', ${T});`,
      `INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (11, 1, 'seed', '${sha(token)}', 'owner', ${T}, NULL, NULL);`,
    ].join("\n"),
  });
});
after(async () => {
  await w?.stop();
});

const get = async (path) => {
  const r = await fetch(w.url + path, { headers: { authorization: `Bearer ${token}` } });
  return { status: r.status, json: await r.json() };
};
const all = async (path) => {
  const out = [];
  let cursor = null;
  do {
    const r = await get(`${path}${path.includes("?") ? "&" : "?"}limit=100${cursor ? `&cursor=${cursor}` : ""}`);
    assert.equal(r.status, 200, JSON.stringify(r.json));
    out.push(...(r.json.posts ?? r.json.tags ?? r.json.series ?? r.json.media ?? r.json.items));
    cursor = r.json.next_cursor ?? null;
  } while (cursor);
  return out;
};
// Async on purpose: spawnSync froze this process for the whole import, so the sockets the test
// had pooled to the Worker were closed by it unseen, and the next fetch reused a dead one
// ("fetch failed" after the import's length). Awaiting lets node see each close first.
const run = (extra = []) =>
  new Promise((done) => {
    const child = spawn("node", ["scripts/demo-import", "--site", w.url, "--yes", ...extra], {
      env: { ...process.env, PLUMBLOG_TOKEN: token },
    });
    let stdout = "";
    let stderr = "";
    child.stdout.on("data", (d) => (stdout += d));
    child.stderr.on("data", (d) => (stderr += d));
    const timer = setTimeout(() => child.kill("SIGKILL"), 240_000);
    child.on("close", (status) => {
      clearTimeout(timer);
      done({ status, stdout, stderr });
    });
  });

test("the importer refuses a --token flag and a plain-http remote site", () => {
  const flag = spawnSync("node", ["scripts/demo-import", "--site", w.url, "--token", "x"], { encoding: "utf8", env: { ...process.env, PLUMBLOG_TOKEN: token } });
  assert.equal(flag.status, 2);
  const http = spawnSync("node", ["scripts/demo-import", "--site", "http://example.com", "--yes"], { encoding: "utf8", env: { ...process.env, PLUMBLOG_TOKEN: token } });
  assert.equal(http.status, 2);
  assert.match(http.stderr, /https/);
  assert.ok(!flag.stdout.includes(token) && !flag.stderr.includes(token));
});

for (const other of ["vi", "it"]) {
test(`a live ${other} post at a seed slug stops the import before any write, naming both (${other === "it" ? "a language the seed does not use" : "a seed language"})`, async () => {
  // The old demo had a Vietnamese page at /colophon: the server refuses the English one while
  // multilang is off (one slug is one address), so the preflight must say so before it writes.
  const mk = await fetch(`${w.url}/api/v1/posts`, {
    method: "POST",
    headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
    body: JSON.stringify({ lang: other, slug: "colophon", title: "Colophon cu", markdown: "Cu.", kind: "page", status: "published", published_at: T }),
  });
  const made = await mk.text();
  assert.equal(mk.status, 201, made);
  const { id } = JSON.parse(made);
  const r = await run();
  assert.equal(r.status, 4, r.stdout + r.stderr);
  assert.match(r.stderr, new RegExp(`en/colophon would share /colophon with ${other}/colophon \\(post \\d+, published\\)`));
  assert.equal((await all("/api/v1/tags")).length, 0, "nothing was written");
  assert.equal((await all("/api/v1/series")).length, 0);
  const gone = await fetch(`${w.url}/api/v1/posts/${id}/trash`, { method: "POST", headers: { authorization: `Bearer ${token}` } });
  assert.ok(gone.status < 300, await gone.text());
});
}

test("without --yes it prints the plan and writes nothing", async () => {
  const r = spawnSync("node", ["scripts/demo-import", "--site", w.url], { encoding: "utf8", env: { ...process.env, PLUMBLOG_TOKEN: token } });
  assert.equal(r.status, 0, r.stdout + r.stderr);
  assert.match(r.stdout, /will create 53 of 53 posts/);
  assert.match(r.stdout, /Nothing written/);
  assert.equal((await all("/api/v1/tags")).length, 0);
});

test("import fills the site exactly, and running it again adds nothing", async () => {
  const first = await run();
  assert.equal(first.status, 0, first.stdout + first.stderr);
  assert.match(first.stdout, /created: posts 53, tags 20, series 3, media 24/);
  assert.ok(!first.stdout.includes(token) && !first.stderr.includes(token));

  // The list is one row per translation group; each row names every version in `langs`.
  const rows = [];
  for (const status of ["published", "draft", "scheduled"]) rows.push(...(await all(`/api/v1/posts?status=${status}`)));
  const byId = new Map();
  for (const r of rows) for (const l of r.langs) byId.set(l.id, { ...l, translation_group: r.translation_group });
  const posts = [...byId.values()];
  assert.equal(posts.length, 53);
  assert.equal(posts.filter((p) => p.status === "draft").length, 3);
  const scheduled = rows.filter((p) => p.status === "scheduled");
  assert.equal(scheduled.length, 1);
  assert.ok(scheduled[0].published_at > Date.now(), "the scheduled post is in the future");
  assert.equal((await all("/api/v1/tags")).length, 20);
  assert.equal((await all("/api/v1/series")).length, 3);
  assert.equal((await all("/api/v1/media")).length, 24);
  assert.equal((await all("/api/v1/media?missing_alt=true")).length, 0);

  // Each translation group shares one translation_group, with the right languages.
  const byGroup = new Map();
  for (const p of posts) byGroup.set(p.translation_group, [...(byGroup.get(p.translation_group) ?? []), p.lang]);
  const multi = [...byGroup.values()].filter((l) => l.length > 1).map((l) => l.sort().join());
  assert.deepEqual(multi.sort(), Object.values(GROUPS).map((l) => l.join()).sort());

  const second = await run();
  assert.equal(second.status, 0, second.stdout + second.stderr);
  assert.match(second.stdout, /created: posts 0, tags 0, series 0, media 0/);

  // The importer set the demo's settings itself: multilang stays off and the seed's title is in.
  const cfg = await fetch(`${w.url}/api/v1/settings`, { headers: { authorization: `Bearer ${token}` } });
  const settings = (await cfg.json()).settings;
  assert.equal(settings.multilang, "off");
  assert.equal(settings.site_title, "Marrow & Quill");
});

test("a trashed seed post stops the import before any write, naming its slug", async () => {
  const posts = await all("/api/v1/posts?status=published&lang=en");
  const tour = posts.find((p) => p.slug === "the-feature-tour");
  assert.ok(tour);
  const send = (path) => fetch(`${w.url}${path}`, { method: "POST", headers: { authorization: `Bearer ${token}`, "content-type": "application/json" }, body: "{}" });
  assert.equal((await send(`/api/v1/posts/${tour.id}/trash`)).status, 200);
  const r = await run();
  assert.equal(r.status, 4, r.stdout + r.stderr);
  assert.match(r.stderr, /en\/the-feature-tour/);
  assert.equal((await send(`/api/v1/posts/${tour.id}/restore`)).status, 200);
});
