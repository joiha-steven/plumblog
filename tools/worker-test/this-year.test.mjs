// The daily run's `this_year` setting (docs/decisions/2026-12-09-date-style.md): render drops
// the year from this year's dates by the stored year, never the clock, so the write must bump
// the content version when the year changes and touch nothing when it does not.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, describe, test } from "node:test";

import { d1Exec, startWorker } from "./harness.mjs";
import { contentVersion } from "./r2.mjs";
import { DAILY, NORMAL, assertWithinBudget, cron, jobRuns } from "./subreq.mjs";

/** `plumblog_model::zone::settled_year` of the clock, as stored: a year, or null near New Year. */
function settled(now) {
  const margin = 60 * 3_600_000;
  const before = new Date(now - margin).getUTCFullYear();
  return before === new Date(now + margin).getUTCFullYear() ? String(before) : "null";
}

describe("this_year", () => {
  let w;
  before(async () => {
    w = await startWorker();
  });
  after(() => w?.stop());

  const stored = () => w.query("SELECT value_json v FROM settings WHERE key = 'this_year'")[0]?.v;

  test("only the daily run stores it, and an unchanged year writes nothing", async () => {
    await cron(w, NORMAL);
    assert.equal(stored(), undefined, "a normal run leaves it");
    const v0 = contentVersion(w);
    // The daily run reads the clock (the scheduled time only picks the slot).
    const want = settled(Date.now());
    await cron(w, DAILY);
    assert.equal(stored(), want);
    assertWithinBudget(jobRuns(w, "settings.this_year"), "settings.this_year");
    const v1 = contentVersion(w);
    assert.equal(v1, v0 + 1, "the new year is a new content version");
    await cron(w, DAILY);
    assert.equal(stored(), want);
    assert.equal(contentVersion(w), v1, "the same year again bumps nothing");
  });

  test("a stale year is replaced, and its pages with it", async () => {
    d1Exec(w.state, "UPDATE settings SET value_json = '1999' WHERE key = 'this_year'");
    const v = contentVersion(w);
    await cron(w, DAILY);
    assert.equal(stored(), settled(Date.now()));
    assert.equal(contentVersion(w), v + 1);
  });
});

describe("turning date_hide_year on before any daily run", () => {
  const T = Date.now();
  const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
  const hash = createHash("sha256").update(TOKEN).digest("hex");
  let w;
  const api = async (method, path, body) => {
    const res = await fetch(`${w.url}/api/v1${path}`, {
      method,
      headers: { authorization: `Bearer ${TOKEN}`, origin: w.url, "content-type": "application/json" },
      body: JSON.stringify(body),
    });
    assert.ok(res.ok, `${method} ${path}: ${res.status} ${await res.clone().text()}`);
  };
  /** The home page's dates, `datetime` year to shown text. */
  const dates = async () => {
    const html = await (await fetch(`${w.url}/`)).text();
    return Object.fromEntries([...html.matchAll(/<time datetime="(\d{4})-\d\d-\d\d">([^<]*)<\/time>/g)].map((m) => [m[1], m[2]]));
  };
  before(async () => {
    w = await startWorker({
      seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
        INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);`,
    });
    const year = new Date(T).getUTCFullYear();
    for (const [slug, at] of [["now", T - 3_600_000], ["last-year", Date.UTC(year - 1, 5, 15, 12)], ["in-2020", Date.UTC(2020, 5, 15, 12)]]) {
      await api("POST", "/posts", { lang: "en", slug, status: "published", published_at: at, title: slug, markdown: "Words." });
    }
  });
  after(() => w?.stop());

  test("takes effect at once: the option save stores the year when it is unset", async () => {
    const year = String(new Date(T).getUTCFullYear()), last = String(Number(year) - 1);
    assert.equal(w.query("SELECT value_json v FROM settings WHERE key = 'this_year'")[0]?.v, undefined);
    const off = await dates();
    assert.match(off[year], new RegExp(`${year}$`), "off: this year's date keeps its year");
    await api("PUT", "/themes/spring/options/date_hide_year", { value: true });
    const want = settled(Date.now());
    assert.equal(w.query("SELECT value_json v FROM settings WHERE key = 'this_year'")[0]?.v, want === "null" ? undefined : want);
    const on = await dates();
    // Near New Year the settled year is unset on purpose, and every date keeps its year.
    if (want === "null") assert.match(on[year], new RegExp(`${year}$`));
    else assert.doesNotMatch(on[year], /\d{4}/, `on: ${on[year]}`);
    assert.match(on[last], new RegExp(`${last}$`), "last year's date keeps its year");
  });

  test("a year left stale by a stopped daily run is cleared by the first request, then an option save sets it again", async () => {
    const year = String(new Date(T).getUTCFullYear());
    const stored = () => w.query("SELECT value_json v FROM settings WHERE key = 'this_year'")[0]?.v;
    // As if the cron stopped in 2020: the year 2020 is past Dec 29 12:00 UTC of 2020.
    // An upsert: near New Year the option save above stored no year, so there may be no row to change.
    d1Exec(w.state, `INSERT INTO settings (key, value_json, updated_at) VALUES ('this_year', '2020', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json`);
    const v = contentVersion(w);
    const shown = await dates();
    assert.equal(stored(), "null", "the request cleared it");
    assert.ok(contentVersion(w) > v, "and moved the content version, so no cached page keeps it");
    assert.match(shown[year], new RegExp(`${year}$`), "every date has its year");
    assert.equal(stored(), "null", "a second request writes nothing more");
    await api("PUT", "/themes/spring/options/date_hide_year", { value: true });
    const want = settled(Date.now());
    assert.equal(stored(), want === "null" ? "null" : want, "an option save stores the settled year again");
  });

  test("a page cached before the year's end is not served after it, even when clearing the year fails", async (t) => {
    // Last: the failed clear starts the request path's 10 s retry wait (pages::due).
    const year = String(new Date(T).getUTCFullYear());
    const want = settled(Date.now());
    if (want === "null") return t.skip("near New Year no year is stored, so there is nothing to cut off");
    const home = () => fetch(`${w.url}/`);
    const shownIn = (html) => Object.fromEntries([...html.matchAll(/<time datetime="(\d{4})-\d\d-\d\d">([^<]*)<\/time>/g)].map((m) => [m[1], m[2]]));
    // Before the cutoff: this year's post has no year, and the page is in the cache.
    let before;
    const byJs = (r) => r.headers.get("x-plumblog-entry") === "js";
    for (let i = 0; i < 20 && !(before && byJs(before)); i++) before = await home();
    assert.ok(byJs(before), "the page is cached, and the JS path serves it (its key has the year tag too)");
    const etag = before.headers.get("etag");
    assert.doesNotMatch(shownIn(await before.text())[year], /\d{4}/);
    // The cutoff passes with the clear failing: the stored year is stale (2020 here, the same
    // as the clock passing Dec 29 12:00 UTC of the stored year) under the same content
    // version, as when the write that would bump it is refused.
    const v = contentVersion(w);
    d1Exec(w.state, "UPDATE settings SET value_json = '2020' WHERE key = 'this_year'");
    d1Exec(w.state, `UPDATE site SET content_version = ${v} WHERE id = 1`);
    d1Exec(w.state, "CREATE TRIGGER fail_this_year BEFORE UPDATE ON settings WHEN NEW.key = 'this_year' BEGIN SELECT RAISE(ABORT, 'test: write refused'); END");
    try {
      assert.equal(contentVersion(w), v, "same version");
      // The first request is due (wasm, which fails to clear); later ones are the JS path once
      // wasm's copy under the new key is stored.
      const paths = new Set();
      for (let i = 0; i < 20 && !(paths.has("js") && paths.has("wasm")); i++) {
        const res = await fetch(`${w.url}/`, { headers: { "if-none-match": etag } });
        paths.add(byJs(res) ? "js" : "wasm");
        assert.equal(res.status, 200, `request ${i}: not a 304 for the old ETag`);
        assert.notEqual(res.headers.get("etag"), etag, `request ${i}: a new ETag`);
        const shown = shownIn(await res.text());
        assert.match(shown[year], new RegExp(`${year}$`), `request ${i}: ${shown[year]}`);
        assert.match(shown["2020"], /2020$/, `request ${i}: a 2020 post keeps its year`);
      }
      assert.deepEqual([...paths].sort(), ["js", "wasm"], "both paths answered");
      assert.equal(w.query("SELECT value_json v FROM settings WHERE key = 'this_year'")[0]?.v, "2020", "the clear failed");
      assert.equal(contentVersion(w), v, "and the version never moved");
    } finally {
      d1Exec(w.state, "DROP TRIGGER fail_this_year");
    }
  });
});

describe("the editor preview in a fresh isolate", () => {
  const T = Date.now();
  const TOKEN = `plb_${randomBytes(32).toString("base64url")}`, SESSION = randomBytes(32).toString("base64url");
  const sha = (v) => createHash("sha256").update(v).digest("hex");
  let w;
  before(async () => {
    w = await startWorker({
      seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
        INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${sha(TOKEN)}', 'owner', ${T}, NULL, NULL);
        INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(SESSION)}', 1, ${T}, ${T + 86_400_000});`,
    });
  });
  after(() => w?.stop());

  test("shows this year's date as the reader does, before any reader page was served", async (t) => {
    if (settled(Date.now()) === "null") return t.skip("near New Year no year is stored, so every date keeps its year");
    const headers = { authorization: `Bearer ${TOKEN}`, origin: w.url, "content-type": "application/json" };
    const put = await fetch(`${w.url}/api/v1/themes/spring/options/date_hide_year`, { method: "PUT", headers, body: JSON.stringify({ value: true }) });
    assert.ok(put.ok, `option: ${put.status}`);
    // The first page request of this isolate: no version read has run in it yet.
    const preview = await fetch(`${w.url}/api/preview`, {
      method: "POST",
      headers: { "content-type": "application/x-www-form-urlencoded", cookie: `__Host-plumblog_session=${SESSION}`, origin: w.url },
      body: new URLSearchParams({ title: "Draft", body: "Words.", lang: "en" }).toString(),
    });
    assert.equal(preview.status, 200);
    const shown = (html) => html.match(/<time datetime="\d{4}-\d\d-\d\d">([^<]*)<\/time>/)?.[1];
    const inPreview = shown(await preview.text());
    const post = await fetch(`${w.url}/api/v1/posts`, {
      method: "POST",
      headers,
      body: JSON.stringify({ lang: "en", slug: "now", status: "published", published_at: Date.now() - 60_000, title: "Now", markdown: "Words." }),
    });
    assert.ok(post.ok, `post: ${post.status}`);
    const inReader = shown(await (await fetch(`${w.url}/now`)).text());
    assert.ok(inPreview && inReader, `dates found: ${inPreview} / ${inReader}`);
    assert.doesNotMatch(inReader, /\d{4}/, `the reader drops this year: ${inReader}`);
    assert.doesNotMatch(inPreview, /\d{4}/, `and so does the preview: ${inPreview}`);
  });
});

describe("search in a fresh isolate", () => {
  const T = Date.now();
  const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
  const sha = (v) => createHash("sha256").update(v).digest("hex");
  let w;
  before(async () => {
    w = await startWorker({
      seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
        INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${sha(TOKEN)}', 'owner', ${T}, NULL, NULL);`,
    });
  });
  after(() => w?.stop());

  test("shows this year's date as the reader does, before any reader page was served", async (t) => {
    if (settled(Date.now()) === "null") return t.skip("near New Year no year is stored, so every date keeps its year");
    const headers = { authorization: `Bearer ${TOKEN}`, origin: w.url, "content-type": "application/json" };
    const put = await fetch(`${w.url}/api/v1/themes/spring/options/date_hide_year`, { method: "PUT", headers, body: JSON.stringify({ value: true }) });
    assert.ok(put.ok, `option: ${put.status}`);
    const body = { lang: "en", slug: "zebrafish", status: "published", published_at: Date.now() - 60_000, title: "Zebrafish", markdown: "Zebrafish words." };
    const post = await fetch(`${w.url}/api/v1/posts`, { method: "POST", headers, body: JSON.stringify(body) });
    assert.ok(post.ok, `post: ${post.status}`);
    const shown = (html) => html.match(/<time datetime="\d{4}-\d\d-\d\d">([^<]*)<\/time>/)?.[1];
    // The first page request of this isolate is a search (wasm's search path reads no version);
    // the second is the same search from entry.mjs's cache.
    const found = [];
    for (let i = 0; i < 2; i++) {
      const res = await fetch(`${w.url}/search?q=zebrafish`);
      assert.equal(res.status, 200, `search ${i}`);
      found.push(shown(await res.text()));
    }
    const inReader = shown(await (await fetch(`${w.url}/zebrafish`)).text());
    assert.ok(inReader && found.every(Boolean), `dates found: ${found} / ${inReader}`);
    assert.doesNotMatch(inReader, /\d{4}/, `the reader drops this year: ${inReader}`);
    for (const d of found) assert.equal(d, inReader, "search shows the date as the reader does");
  });
});

