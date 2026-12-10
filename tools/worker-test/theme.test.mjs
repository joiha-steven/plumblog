// A theme pushed as static assets (`PLUMBLOG_THEME` + `/_theme/<name>/theme.json`, the
// contract in crates/render pushed.rs): the Worker renders with it, serves its assets and
// editor type, and checks option writes against it. The fallbacks (broken, missing, over the
// cap, failing to render) are in theme-fallback.test.mjs. Also prints the cold first-render
// cost of a pushed theme next to the embedded one.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, describe, test } from "node:test";

import { startWorkers } from "./harness.mjs";
import { contentVersion } from "./r2.mjs";
import { cron } from "./subreq.mjs";
import {
  DEFAULT_ACCENT,
  MARKER_ACCENT,
  ROOT,
  assetsWith,
  themeJson,
  OLD_BLOG,
  HOSTILE,
  HOSTILE_FILE,
  tagOf,
  NO_SERIES,
  STYLED,
  seed,
  seriesSeed,
  put,
  count,
  cold,
} from "./theme-fixtures.mjs";

/** The document `blog theme push` builds for a theme made by `blog theme new` (issue #110: a hand-built one hid a missing file). */
const MADE_DIR = mkdtempSync(join(tmpdir(), "plumblog-theme-new-"));
const MADE = execFileSync(
  "cargo",
  ["run", "-q", "-p", "plumblog-cli", "--example", "theme_document", "--", join(MADE_DIR, "demo-theme"), "demo-theme"],
  { cwd: ROOT, encoding: "utf8", maxBuffer: 16 * 1024 * 1024 },
).trim();


describe("pushed theme", () => {
  const dirs = [];
  const workers = {};
  const first = {};
  before(async () => {
    const setups = {
      pushed: { vars: { PLUMBLOG_THEME: "paper" }, assets: assetsWith("paper", themeJson("paper")), seedSql: seed },
      made: { vars: { PLUMBLOG_THEME: "demo-theme" }, assets: assetsWith("demo-theme", MADE), seedSql: seed },
      oldblog: { vars: { PLUMBLOG_THEME: "paper" }, assets: assetsWith("paper", OLD_BLOG), seedSql: seed },
      // Never asked for a page before the test: its first request is the admin's.
      oldadmin: { vars: { PLUMBLOG_THEME: "paper" }, assets: assetsWith("paper", OLD_BLOG), seedSql: seed },
      // Met first by the cron run: its pre-render loads the theme, with no request to carry the log write.
      oldcron: { vars: { PLUMBLOG_THEME: "paper" }, assets: assetsWith("paper", OLD_BLOG), seedSql: seed },
      hostile: { vars: { PLUMBLOG_THEME: "paper" }, assets: assetsWith("paper", HOSTILE), seedSql: seed },
      hostilefile: { vars: { PLUMBLOG_THEME: "paper" }, assets: assetsWith("paper", HOSTILE_FILE), seedSql: seed },
      embedded: {},
      oldtheme: { vars: { PLUMBLOG_THEME: "paper" }, assets: assetsWith("paper", NO_SERIES), seedSql: seriesSeed },
      styled: { vars: { PLUMBLOG_THEME: "paper" }, assets: assetsWith("paper", STYLED), seedSql: seed },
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
    rmSync(MADE_DIR, { recursive: true, force: true });
  });

  test("a theme made by `blog theme new` and pushed renders with the pushed theme and its font CSS (#110)", () => {
    const { res, html } = first.made;
    assert.equal(res.status, 200, html);
    assert.equal(res.headers.get("x-plumblog-theme"), tagOf(MADE), "the pushed theme served, not the default");
    assert.ok(html.includes("@font-face"), "faces.css is inlined");
    assert.match(html, /\/_theme\/demo-theme\/assets\/fonts\/[a-z-]+\.woff2/);
    const log = workers.made.log();
    assert.equal(count(log, "theme.pushed_loaded name=demo-theme"), 1, log);
    assert.ok(!log.includes("theme.pushed_invalid"), log);
  });
  test("the page renders with the pushed theme and its assets", async () => {
    const { res, html } = first.pushed;
    assert.equal(res.status, 200, html);
    assert.match(html, new RegExp(`--c-accent:light-dark\\(${MARKER_ACCENT},`));
    assert.ok(!html.includes(DEFAULT_ACCENT), "no default accent");
    const font = html.match(/\/_theme\/paper\/assets\/fonts\/[a-z-]+\.woff2/)?.[0];
    assert.ok(font, "fonts load from the pushed theme's assets");
    assert.equal((await fetch(workers.pushed.url + font)).status, 200, font);
    // Every pushed file is served sandboxed, as /_pkg/ files are (#674); the font above still loads.
    for (const path of [font, "/_theme/paper/assets/active.html", "/_theme/paper/assets/active.svg", "/_theme/paper/assets/license.txt"]) {
      const r = await fetch(workers.pushed.url + path);
      await r.arrayBuffer();
      assert.equal(r.status, 200, path);
      assert.equal(r.headers.get("content-security-policy"), "sandbox", path);
      assert.equal(r.headers.get("x-content-type-options"), "nosniff", path);
    }
    assert.match(res.headers.get("etag"), /-t[0-9a-f]{16}-/, "ETag names the theme");
    // blog deploy's smoke check reads this to confirm the pushed theme is the one serving.
    assert.equal(res.headers.get("x-plumblog-theme"), tagOf(themeJson("paper")));
    assert.equal((await fetch(`${workers.pushed.url}/`)).headers.get("x-plumblog-cache"), "hit");
    const log = workers.pushed.log();
    assert.equal(count(log, "theme.pushed_loaded name=paper"), 1, log);
    assert.ok(!log.includes("theme.pushed_invalid") && !log.includes("theme.pushed_missing"), log);
  });
  test("a theme pushed by an older blog renders and tells the owner in the system log, once per version", async () => {
    const w = workers.oldblog;
    assert.equal(first.oldblog.res.status, 200);
    await (await fetch(w.url + "/archive/")).text();
    const rows = () => w.query("SELECT kind, detail FROM system_log WHERE kind = 'theme.engine_output_missing'");
    for (let i = 0; i < 40 && rows().length === 0; i++) await new Promise((r) => setTimeout(r, 250));
    assert.equal(rows().length, 1, JSON.stringify(rows()));
    // The version and the document's hash, so an unversioned theme logs again after a fix and a re-break.
    assert.equal(rows()[0].detail, `paper 0.2.0\nhash\t${tagOf(OLD_BLOG)}`);
    assert.equal(count(w.log(), "theme.engine_output_missing name=paper"), 1, w.log());
    // A theme with its engine output (the pushed one) writes nothing.
    assert.equal(workers.pushed.query("SELECT count(*) AS n FROM system_log WHERE kind = 'theme.engine_output_missing'")[0].n, 0);
  });

  const editorType = (w, headers = {}) => fetch(`${w.url}/admin/editor-type.css`, { headers });
  test("the editor's type is the theme's own, from a sheet the editor asks for, never in the shell", async () => {
    const mine = await (await editorType(workers.pushed)).text();
    const other = await (await editorType(workers.hostile)).text();
    // Spring's measure and size; the hostile theme's own value, which Spring does not have.
    assert.match(mine, /^:root\{--ty-font:Inter, /, mine);
    assert.ok(mine.includes("--ty-size:clamp(") && !mine.includes("--ty-strong:777") && !mine.includes("@font-face"), mine);
    assert.ok(other.includes("--ty-strong:777;--ty-measure:calc(40 * var(--ty-size))"), other);
    assert.ok(!other.includes("Inter"), "one theme's sheet is not another's");
    // Revalidates: a 304 while the sheet is the same, and nothing of the theme in any page.
    const res = await editorType(workers.pushed);
    assert.equal(res.headers.get("content-type"), "text/css; charset=utf-8");
    assert.match(res.headers.get("cache-control"), /no-cache/);
    const again = await editorType(workers.pushed, { "if-none-match": res.headers.get("etag") });
    assert.equal(again.status, 304);
    for (const path of ["/admin/posts/new", "/admin/posts/1", "/admin/", "/admin/settings"]) {
      const html = await (await fetch(`${workers.pushed.url}${path}`)).text();
      assert.ok(!html.includes("<style") && !html.includes("--ty-"), path);
    }
    // No `[typography]` or an older blog's push: an empty sheet, so the editor keeps the admin's own type.
    assert.notEqual(await (await editorType(workers.embedded)).text(), "", "the embedded Spring has one");
    assert.equal(await (await editorType(workers.oldblog)).text(), "");
  });
  test("the editor's type follows the picked style: Book's serif and its faces, then Writer's Inter again", async () => {
    const w = workers.embedded;
    const set = (v) => w.exec(`INSERT INTO extension_options (owner_kind, owner_id, key, value_json, updated_at) VALUES ('theme', 'spring', 'style', '"${v}"', 1) ON CONFLICT (owner_kind, owner_id, key) DO UPDATE SET value_json = excluded.value_json`);
    try {
      set("book");
      const book = await (await editorType(w)).text();
      // The variables first, in a sheet the frame waits for; the font rules apart, swapping, linked after the first paint.
      assert.ok(book.includes("Source Serif 4") && !book.includes("@font-face") && book.includes("--ed-faces:1"), book);
      const faces = await (await fetch(`${w.url}/admin/editor-type.css?faces`)).text();
      assert.ok(faces.includes('@font-face{font-family:"Source Serif 4"') && faces.includes("font-display:swap") && !faces.includes(":root{"), faces);
      set("writer");
      const writer = await (await editorType(w)).text();
      assert.match(writer, /^:root\{--ty-font:Inter, /, writer);
      assert.ok(!writer.includes("--ed-faces"), "the admin has Writer's files: nothing to link");
      assert.notEqual(book, writer);
    } finally {
      w.exec("DELETE FROM extension_options WHERE owner_kind = 'theme' AND owner_id = 'spring' AND key = 'style'");
    }
  });

  const sheetRules = (css) => css.match(/[^{}]+\{[^{}]*\}/g) ?? [];
  const leaks = (css, words) => words.filter((w) => css.includes(w));
  test("the admin rebuilds a theme's editor_css from checked values: hostile input is dropped, the rest kept", async () => {
    const css = await (await editorType(workers.hostile)).text();
    assert.ok(css.includes("--ty-strong:777") && css.includes("--ty-measure:calc(40 * var(--ty-size))"), css);
    assert.deepEqual(leaks(css, ["display:none", "visibility", "evil", "editorcss", "@import", "background", "<", "script", "999rem", "a[href]", "/*", "*/", "--ty-track"]), [], css);
    // The comment markers are not values, so the rule after them is read as itself and survives.
    assert.ok(css.includes("--ty-lh:1.4") && css.includes(":lang(ja){--ty-font:Meiryo;}"), css);
    // Only variables in :root or :lang() rules and font rules have a selector at all.
    for (const rule of sheetRules(css)) assert.match(rule, /^(:root|:lang\([a-zA-Z-]+\)(,:lang\([a-zA-Z-]+\))*|@font-face)\{/, rule);
    // The shell is the same page for every theme.
    const html = await (await fetch(`${workers.hostile.url}/admin/posts/new`)).text();
    assert.deepEqual(leaks(html, ["evil", "editorcss", "<style", "--ty-"]), [], html);
  });
  test("the engine's inline faces reach the admin only for font files of the theme's own folder", async () => {
    const css = await (await fetch(`${workers.hostile.url}/admin/editor-type.css?faces`)).text();
    assert.match(css, /@font-face\{font-family:Ok;src:url\("\/_theme\/paper\/assets\/fonts\/ok\.woff2"\) format\("woff2"\);font-display:swap\}/, css);
    assert.deepEqual(leaks(css, ["inlinefaces", "evil.test", "/api/", "Bad"]), [], css);
  });
  test("a theme's own faces file is never read into the admin", async () => {
    const css = await (await editorType(workers.hostilefile)).text();
    assert.equal(css, ":root{--ty-strong:555;}");
  });
  test("a flagged theme met first by the cron run is logged too, by its content hash", async () => {
    const w = workers.oldcron;
    await cron(w);
    const rows = () => w.query("SELECT detail FROM system_log WHERE kind = 'theme.engine_output_missing'");
    for (let i = 0; i < 40 && rows().length === 0; i++) await new Promise((r) => setTimeout(r, 250));
    assert.equal(rows().length, 1, `${JSON.stringify(rows())}\n${w.log()}`);
    assert.equal(rows()[0].detail, `paper 0.2.0\nhash\t${tagOf(OLD_BLOG)}`);
  });
  test("a flagged theme met first by an admin request is logged after the answer, by its content hash", async () => {
    const w = workers.oldadmin;
    assert.equal(await (await editorType(w)).text(), "");
    const rows = () => w.query("SELECT detail FROM system_log WHERE kind = 'theme.engine_output_missing'");
    for (let i = 0; i < 40 && rows().length === 0; i++) await new Promise((r) => setTimeout(r, 250));
    assert.equal(rows().length, 1, JSON.stringify(rows()));
    assert.equal(rows()[0].detail, `paper 0.2.0\nhash\t${tagOf(OLD_BLOG)}`);
    // Another request of the same isolate does not write again.
    await editorType(w);
    await new Promise((r) => setTimeout(r, 500));
    assert.equal(rows().length, 1);
  });
  test("a pushed theme without series.html shows series pages with the default template, cached", async () => {
    const w = workers.oldtheme;
    const res = await fetch(`${w.url}/series/trip`);
    const html = await res.text();
    assert.equal(res.status, 200, html);
    assert.match(html, /<h1 class="list-title">The Trip<\/h1>/);
    assert.match(html, new RegExp(`--c-accent:light-dark\\(${MARKER_ACCENT},`), "the pushed theme's look");
    assert.equal(res.headers.get("x-plumblog-theme"), tagOf(NO_SERIES), "served by the pushed theme, not the fallback");
    assert.match(res.headers.get("cache-control"), /s-maxage/);
    assert.ok(res.headers.get("etag"), "cacheable like any page");
    assert.equal((await fetch(`${w.url}/series/trip`)).headers.get("x-plumblog-cache"), "hit");
    assert.doesNotMatch(w.log(), /theme\.pushed_render_failed|theme\.pushed_invalid/, w.log());
  });
  test("option writes are checked against the pushed theme", async () => {
    const w = workers.pushed;
    const r = await put(w, "/api/v1/themes/paper/options/excerpt_words", 41);
    assert.equal(r.status, 400);
    assert.deepEqual(await r.json(), { error: "input.invalid", field: "value" });
    assert.equal((await put(w, "/api/v1/themes/paper/options/excerpt_words", 40)).status, 204);
    // The embedded default is checked too, under its own name.
    assert.equal((await put(w, "/api/v1/themes/spring/options/accent", "#336699")).status, 400);
    const html = await (await fetch(`${w.url}/`)).text();
    assert.match(html, new RegExp(`--c-accent:light-dark\\(${MARKER_ACCENT},`), "still the pushed theme");
  });
  test("switching the style bumps the content version and the next request serves the new style's fonts", async () => {
    const w = workers.styled;
    const before = await (await fetch(`${w.url}/`)).text();
    assert.match(before, /font-family:"Inter"/, "writer: the theme's own set");
    assert.doesNotMatch(before, /Zed/);
    const v0 = contentVersion(w);
    assert.equal((await put(w, "/api/v1/themes/paper/options/style", "magazine")).status, 204);
    assert.notEqual(contentVersion(w), v0, "the option write moved the content version");
    const after = await (await fetch(`${w.url}/`)).text();
    assert.match(after, /font-family:"Zed"/, "the picked style's faces");
    assert.match(after, /--ty-font:Zed,serif/, "its variables");
    assert.match(after, /rel="preload" href="\/_theme\/paper\/assets\/fonts\/zed\.woff2" as="font"/, "its preload");
    assert.doesNotMatch(after, /font-family:"Inter"|inter-latin\.woff2/, "none of the theme's own set");
    // And back: writer again, no stale page of the other style.
    assert.equal((await put(w, "/api/v1/themes/paper/options/style", "writer")).status, 204);
    assert.doesNotMatch(await (await fetch(`${w.url}/`)).text(), /Zed/);
  });
  test("cold first render: pushed vs embedded (printed, not gated)", () => {
    const loaded = workers.pushed.log().match(/theme\.pushed_loaded .*fetch_ms=(\d+) load_ms=(\d+)/);
    for (const k of ["pushed", "embedded"]) {
      const f = first[k];
      console.log(`cold first GET / (${k}): wall ${f.wall.toFixed(1)} ms, ${f.render}`);
    }
    console.log(`pushed theme load in the Worker: fetch ${loaded?.[1]} ms, parse+load ${loaded?.[2]} ms`);
    assert.ok(loaded, "the load is logged with its timing");
  });
});
