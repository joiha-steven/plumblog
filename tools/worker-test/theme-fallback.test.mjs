// The fallbacks of a pushed theme: a broken or missing theme.json, an API range that leaves out
// this blog, a document at and over the size cap, a page the theme fails to render and a theme
// that tries to loosen the security headers. The Worker serves the embedded default and logs a
// stable code once (theme.test.mjs holds the theme that works).
import assert from "node:assert/strict";
import { rmSync } from "node:fs";
import { after, before, describe, test } from "node:test";

import { startWorkers } from "./harness.mjs";
import { contentVersion, pageKeys, versionId } from "./r2.mjs";
import { cron } from "./subreq.mjs";
import {
  DEFAULT_ACCENT,
  assetsWith,
  API_OUT_OF_RANGE,
  tagOf,
  MAX_DOCUMENT,
  AT_CAP,
  OVER_CAP,
  FRAGILE,
  LOOSE_META,
  CSP_BAIT,
  READER_CSP,
  seed,
  postSeed,
  put,
  count,
  cold,
} from "./theme-fixtures.mjs";

describe("pushed theme", () => {
  const dirs = [];
  const workers = {};
  const first = {};
  before(async () => {
    const setups = {
      broken: { vars: { PLUMBLOG_THEME: "paper" }, assets: assetsWith("paper", "{not json"), seedSql: seed },
      badapi: { vars: { PLUMBLOG_THEME: "paper" }, assets: assetsWith("paper", API_OUT_OF_RANGE), seedSql: seed },
      atcap: { vars: { PLUMBLOG_THEME: "paper" }, assets: assetsWith("paper", AT_CAP) },
      overcap: { vars: { PLUMBLOG_THEME: "paper" }, assets: assetsWith("paper", OVER_CAP) },
      missing: { vars: { PLUMBLOG_THEME: "ghost" }, assets: assetsWith("other", null) },
      embedded: {},
      fragile: { vars: { PLUMBLOG_THEME: "paper" }, assets: assetsWith("paper", FRAGILE), seedSql: postSeed },
      cspbait: { vars: { PLUMBLOG_THEME: "paper" }, assets: assetsWith("paper", CSP_BAIT), seedSql: postSeed },
    };
    for (const s of Object.values(setups)) if (s.assets) dirs.push(s.assets);
    // One at a time (harness.mjs startWorkers): concurrent cold starts on CI miss the ready window, as limit-key.test.mjs found;
    // three at a time still left nine starts at 57-70 s each on CI (runs 47945626321, 47948556275).
    const started = await startWorkers(Object.values(setups));
    Object.keys(setups).forEach((k, i) => (workers[k] = started[i]));
    for (const k of Object.keys(setups)) if (k !== "oldadmin" && k !== "oldcron") first[k] = await cold(workers[k]);
  });
  after(async () => {
    await Promise.all(Object.values(workers).map((w) => w.stop()));
    for (const d of dirs) rmSync(d, { recursive: true, force: true });
  });

  test("a broken theme.json falls back to the default and is logged once", async () => {
    const w = workers.broken;
    assert.equal(first.broken.res.status, 200);
    assert.match(first.broken.html, new RegExp(`--c-accent:light-dark\\(${DEFAULT_ACCENT},`));
    for (const path of ["/", "/archive/", "/missing-page"]) await (await fetch(w.url + path)).text();
    const log = w.log();
    assert.equal(count(log, "theme.pushed_invalid name=paper"), 1, log);
    assert.doesNotMatch(first.broken.res.headers.get("etag"), /-t[0-9a-f]{16}-/);
    assert.equal(first.broken.res.headers.get("x-plumblog-theme"), null, "no theme tag on the default");
    assert.equal(first.embedded.res.headers.get("x-plumblog-theme"), null);
  });
  test("a pushed theme whose api range leaves out this blog's API falls back to the default and is logged", () => {
    assert.equal(first.badapi.res.status, 200);
    assert.match(first.badapi.html, new RegExp(`--c-accent:light-dark\\(${DEFAULT_ACCENT},`));
    assert.equal(first.badapi.res.headers.get("x-plumblog-theme"), null, "no theme tag on the default");
    const log = workers.badapi.log();
    assert.equal(count(log, "theme.pushed_invalid name=paper"), 1, log);
    // The log carries the problem's code and values (decision 2026-12-09-package-problems-typed).
    assert.match(log, /api\.out_of_range file=\\?"theme\.toml\\?" min=\\?"\d+\\?" max=\\?"\d+\\?" api=\\?"1\\?"/, log);
  });
  test("theme.json at the cap loads; over it the default renders and it is logged (cold wall time printed)", async () => {
    assert.ok(Buffer.byteLength(AT_CAP) <= MAX_DOCUMENT && Buffer.byteLength(OVER_CAP) > MAX_DOCUMENT);
    assert.equal(first.atcap.res.headers.get("x-plumblog-theme"), tagOf(AT_CAP), workers.atcap.log());
    assert.equal(first.overcap.res.status, 200);
    assert.match(first.overcap.html, new RegExp(`--c-accent:light-dark\\(${DEFAULT_ACCENT},`));
    assert.equal(first.overcap.res.headers.get("x-plumblog-theme"), null);
    const log = workers.overcap.log();
    assert.match(log, /theme\.pushed_invalid name=paper detail=theme\.json is \d+ bytes, over 262144/, log);
    const loaded = workers.atcap.log().match(/theme\.pushed_loaded .*fetch_ms=(\d+) load_ms=(\d+)/);
    console.log(
      `cold first GET / with theme.json at the cap (${(Buffer.byteLength(AT_CAP) / 1024).toFixed(0)} KB): wall ${first.atcap.wall.toFixed(1)} ms, ` +
        `${first.atcap.render}; in the Worker fetch ${loaded?.[1]} ms, parse+load ${loaded?.[2]} ms`,
    );
  });
  test("a store error with a pushed theme takes the plain error path, not the theme fallback", async () => {
    const w = workers.fragile;
    w.exec("ALTER TABLE tags RENAME TO tags_gone");
    try {
      const res = await fetch(`${w.url}/tag/anything`);
      await res.text();
      assert.equal(res.status, 500);
    } finally {
      w.exec("ALTER TABLE tags_gone RENAME TO tags");
    }
    // The Worker's own connection can still see the renamed schema for a moment after the restore
    // (the next test then read "no such table: tags", issue #302): leave only once it reads `tags` again.
    let back = 500;
    for (let i = 0; i < 100 && back === 500; i++) {
      const res = await fetch(`${w.url}/tag/anything`);
      await res.text();
      back = res.status;
      if (back === 500) await new Promise((r) => setTimeout(r, 100));
    }
    assert.equal(back, 404, "the Worker reads the restored tags table again");
    assert.doesNotMatch(w.log(), /theme\.pushed_render_failed/, "a D1 error is not a theme failure");
  });
  test("option writes for a pushed theme that failed to load are refused", async () => {
    const w = workers.broken;
    const r = await put(w, "/api/v1/themes/paper/options/excerpt_words", 41);
    assert.equal(r.status, 409);
    assert.deepEqual(await r.json(), { error: "theme.unavailable" });
    // The embedded default is still checked under its own name.
    assert.equal((await put(w, "/api/v1/themes/spring/options/accent", "#336699")).status, 400);
  });
  test("a page the pushed theme fails to render is served with the default, uncached, logged once", async () => {
    const w = workers.fragile;
    assert.equal(first.fragile.res.status, 200, first.fragile.html);
    for (let i = 0; i < 2; i++) {
      const res = await fetch(`${w.url}/real-post`);
      const html = await res.text();
      assert.equal(res.status, 200, html);
      assert.match(html, /Real post/);
      assert.match(html, new RegExp(`--c-accent:light-dark\\(${DEFAULT_ACCENT},`), "the default theme");
      assert.equal(res.headers.get("cache-control"), "no-store");
      assert.equal(res.headers.get("etag"), null);
      assert.equal(res.headers.get("x-plumblog-cache"), "bypass");
      assert.equal(res.headers.get("x-plumblog-theme"), null);
    }
    assert.equal(first.fragile.res.headers.get("x-plumblog-theme"), tagOf(FRAGILE), "home renders with the push");
    const log = w.log();
    assert.equal(count(log, "theme.pushed_render_failed"), 1, log);
    assert.match(log, /theme\.pushed_render_failed name=paper path=\/real-post/);
  });
  test("the cron never stores a page the pushed theme fails to render (readers get the uncached default)", async () => {
    const w = workers.fragile;
    await cron(w);
    const keys = pageKeys(w);
    const group = `pages/${await versionId(w)}/v${contentVersion(w)}-t${tagOf(FRAGILE)}`;
    assert.ok(keys.includes(`${group}/`), `home pre-rendered with the push: ${keys.join(", ")}`);
    assert.ok(keys.includes(`${group}/feed.xml`), keys.join(", "));
    assert.ok(!keys.includes(`${group}/real-post`), keys.join(", "));
    // Marked handled, so later runs do not render it again.
    const skip = `pages/${await versionId(w)}/.skip-v${contentVersion(w)}-t${tagOf(FRAGILE)}/real-post`;
    assert.ok(keys.includes(skip), keys.join(", "));
  });
  test("a theme.json that was never pushed falls back to the default", async () => {
    assert.equal(first.missing.res.status, 200);
    assert.match(first.missing.html, new RegExp(`--c-accent:light-dark\\(${DEFAULT_ACCENT},`));
    assert.equal(count(workers.missing.log(), "theme.pushed_missing name=ghost"), 1, workers.missing.log());
  });
  test("a pushed theme cannot loosen the reader's security headers (#653)", async () => {
    const w = workers.cspbait;
    const want = (res, what) => {
      assert.equal(res.headers.get("x-plumblog-theme"), tagOf(CSP_BAIT), `${what}: the bait theme served, not the default`);
      // The base policy a theme cannot change, then the page's own script policy (built from its markup: never unsafe-inline or a wildcard).
      const csp = res.headers.get("content-security-policy");
      assert.ok(csp.startsWith(READER_CSP), `${what}: ${csp}`);
      assert.doesNotMatch(csp.slice(READER_CSP.length), /unsafe|\*|data:/, what);
      assert.equal(res.headers.get("x-frame-options"), "DENY", what);
      assert.equal(res.headers.get("referrer-policy"), "strict-origin-when-cross-origin", what);
      assert.equal(res.headers.get("x-content-type-options"), "nosniff", what);
    };
    const home = first.cspbait;
    assert.equal(home.res.status, 200, home.html);
    assert.ok(home.html.includes(LOOSE_META), "the template's metas reached the page, so the headers were tested against them");
    want(home.res, "home, first render");
    const again = await fetch(`${w.url}/`);
    assert.equal(again.headers.get("x-plumblog-cache"), "hit");
    want(again, "home, cache hit");
    const post = await fetch(`${w.url}/real-post`);
    assert.equal(post.status, 200);
    want(post, "post");
    const missing = await fetch(`${w.url}/no-such-post`);
    assert.equal(missing.status, 404);
    want(missing, "404");
  });
});

