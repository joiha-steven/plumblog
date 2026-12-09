// The site time zone (`site_timezone`), through the real Worker and local D1: no row is UTC;
// the API takes an IANA name or an alias and stores the canonical one, refuses a name that is
// not in the list `GET /api/v1/timezones` serves, and never logs the value; the reader shows the
// zone's calendar day and starts the archive's years there, while feeds and JSON-LD keep the UTC
// instant and nothing public names the zone; deleting the row is UTC again.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { startWorker } from "./harness.mjs";

const T = Date.now();
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const hash = createHash("sha256").update(TOKEN).digest("hex");
// 2024-12-31 20:00 UTC: already 2025-01-01 in Ho Chi Minh City (+7), still the 31st in New York.
const LATE = Date.UTC(2024, 11, 31, 20, 0);

let worker;
before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, bio, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', '', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) VALUES
        (11, 'post', 11, 'en', 'late', 'published', ${LATE}, 1, 'Late', 'x', '<p>x</p>', ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T});`,
  });
});
after(async () => {
  await worker?.stop();
});

const api = async (method, path, body) => {
  const res = await fetch(`${worker.url}${path}`, {
    method,
    headers: { authorization: `Bearer ${TOKEN}`, origin: worker.url, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const raw = await res.text();
  return { status: res.status, json: raw ? JSON.parse(raw) : null };
};
const page = async (path) => {
  const res = await fetch(`${worker.url}${path}`);
  return { status: res.status, body: await res.text() };
};
const put = (value) => api("PUT", "/api/v1/settings/site_timezone", { value });
const stored = () => worker.query("SELECT value_json FROM settings WHERE key = 'site_timezone'");

test("with no zone stored the site is UTC", async () => {
  assert.deepEqual(stored(), []);
  const post = await page("/late");
  assert.match(post.body, /<time datetime="2024-12-31">/);
  const archive = await page("/archive");
  assert.match(archive.body, /2024/);
  assert.doesNotMatch(archive.body, /2025/);
  assert.equal((await page("/archive/2025")).status, 404);
  assert.equal((await page("/archive/2024")).status, 200);
});

test("the zone list is served and the setting takes only names from it", async () => {
  const list = await api("GET", "/api/v1/timezones");
  assert.equal(list.status, 200);
  const names = list.json.timezones;
  assert.ok(names.includes("Asia/Ho_Chi_Minh") && names.includes("UTC") && names.length > 300);
  assert.deepEqual(names, [...names].sort());
  assert.ok(!names.includes("Asia/Saigon"), "an alias is accepted, not offered");
  // `?resolve=` names the canonical zone of an alias, for clients holding an old name (the admin uses its generated table).
  assert.equal((await api("GET", "/api/v1/timezones?resolve=Asia%2FSaigon")).json.resolved, "Asia/Ho_Chi_Minh");
  assert.equal((await api("GET", "/api/v1/timezones?resolve=Asia%2FHo_Chi_Minh")).json.resolved, "Asia/Ho_Chi_Minh");
  assert.equal((await api("GET", "/api/v1/timezones?resolve=Mars%2FBase")).json.resolved, null);
  assert.equal(list.json.resolved, null);
  for (const bad of ["Mars/Base", "", 7, null, "Asia/Ho_Chi_Minh\n"]) {
    const r = await put(bad);
    assert.equal(r.status, 400, JSON.stringify(bad));
    assert.equal(r.json.field, "value");
  }
  assert.deepEqual(stored(), []);
});

test("a zone moves the day and the archive's years, not the instants, and is never shown", async () => {
  // An alias is stored as its canonical name.
  assert.equal((await put("Asia/Saigon")).status, 204);
  assert.deepEqual(stored(), [{ value_json: '"Asia/Ho_Chi_Minh"' }]);
  const settings = await api("GET", "/api/v1/settings");
  assert.equal(settings.json.settings.site_timezone, "Asia/Ho_Chi_Minh");

  const post = await page("/late");
  assert.match(post.body, /<time datetime="2025-01-01">/);
  assert.equal((await page("/archive/2025")).status, 200);
  assert.equal((await page("/archive/2024")).status, 404);
  assert.match((await page("/archive")).body, /2025/);

  // The instants stay UTC: the feed and the JSON-LD say the same time whatever the zone.
  const feed = await page("/feed.xml");
  assert.match(feed.body, /2024-12-31T20:00:00Z/);
  assert.match(post.body, /2024-12-31T20:00:00Z/);
  // Nothing a reader gets names the zone or its offset.
  for (const path of ["/", "/late", "/archive", "/archive/2025", "/feed.xml", "/rss.xml", "/feed.json", "/sitemap.xml"]) {
    const body = (await page(path)).body;
    for (const leak of ["Ho_Chi_Minh", "Saigon", "+07:00", "+0700", "UTC+7", "GMT+7"]) {
      assert.ok(!body.includes(leak), `${path} leaks ${leak}`);
    }
  }
  // The system log records that a setting changed, never its value.
  const log = JSON.stringify(worker.query("SELECT * FROM system_log"));
  assert.ok(!log.includes("Ho_Chi_Minh") && !log.includes("Saigon"), log);
});

test("another zone, and no zone, move it again", async () => {
  assert.equal((await put("America/New_York")).status, 204);
  assert.match((await page("/late")).body, /<time datetime="2024-12-31">/);
  assert.equal((await page("/archive/2024")).status, 200);
  const r = await api("DELETE", "/api/v1/settings/site_timezone");
  assert.equal(r.status, 204);
  assert.deepEqual(stored(), []);
  assert.match((await page("/late")).body, /<time datetime="2024-12-31">/);
});
