// A theme pushed as static assets (`PLUMBLOG_THEME` + `/_theme/<name>/theme.json`, the
// contract in crates/render pushed.rs): the Worker renders with it, falls back to the
// embedded default when theme.json is broken or missing (logging a stable code once), and
// checks option writes against the pushed theme. Also prints the cold first-render cost of
// a pushed theme next to the embedded one.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { after, before, describe, test } from "node:test";
import { fileURLToPath } from "node:url";

import { ASSETS_DIR, startWorkers } from "./harness.mjs";

import { contentVersion, pageKeys, versionId } from "./r2.mjs";
import { cron } from "./subreq.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const SPRING = join(ROOT, "themes/spring");
const DEFAULT_ACCENT = "#8a2d6f";
const MARKER_ACCENT = "#0b6e4f";
const T = Date.now();
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const OWNER = `plb_${randomBytes(32).toString("base64url")}`;

function walk(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
    e.isDirectory() ? walk(join(dir, e.name)) : [join(dir, e.name)],
  );
}

// THEME_API 2 carries each TOML file as its JSON form under `<path>.json`; Node has no TOML
// parser, so the same converter `blog theme push` uses prints them (once per run).
const TOML_AS_JSON = JSON.parse(
  execFileSync("cargo", ["run", "-q", "-p", "plumblog-render", "--example", "theme_json", "--", SPRING], {
    cwd: ROOT,
    encoding: "utf8",
    maxBuffer: 16 * 1024 * 1024,
  }),
);

/** The spring theme's text files (the set crates/worker build.rs embeds), renamed `name`, accent changed. */
function pushedFiles(name) {
  const files = {};
  for (const p of walk(SPRING).sort()) {
    const rel = relative(SPRING, p).replaceAll("\\", "/");
    const text = /\.(html|css)$/.test(rel) && (!rel.startsWith("assets/") || rel === "assets/fonts/faces.css");
    if (text) files[rel] = readFileSync(p, "utf8");
  }
  Object.assign(files, TOML_AS_JSON);
  files["theme.toml.json"] = files["theme.toml.json"]
    .replace('"name":"spring"', `"name":"${name}"`)
    .replaceAll(DEFAULT_ACCENT, MARKER_ACCENT);
  return files;
}

/** The build's assets plus `/_theme/<name>/` holding `themeJson` (none when null) and the theme's assets. */
function assetsWith(name, themeJson) {
  const dir = mkdtempSync(join(tmpdir(), "plumblog-theme-assets-"));
  cpSync(ASSETS_DIR, dir, { recursive: true });
  const at = join(dir, "_theme", name);
  mkdirSync(at, { recursive: true });
  cpSync(join(SPRING, "assets"), join(at, "assets"), { recursive: true });
  // Active types a theme author could ship (#674): opened directly they must not run on the site's origin.
  writeFileSync(join(at, "assets", "active.html"), "<script>document.title = 'ran'</script>");
  writeFileSync(join(at, "assets", "active.svg"), '<svg xmlns="http://www.w3.org/2000/svg"><script>1</script></svg>');
  if (themeJson !== null) writeFileSync(join(at, "theme.json"), themeJson);
  return dir;
}

function themeJson(name, edit = (f) => f) {
  const files = edit(pushedFiles(name));
  const hash = sha256hex(JSON.stringify(files));
  return JSON.stringify({ api: 2, name, version: "0.2.0", hash, files });
}

/** A pushed theme whose manifest asks for a core API range that leaves out this blog's. */
const API_OUT_OF_RANGE = themeJson("paper", (files) => {
  const manifest = JSON.parse(files["theme.toml.json"]);
  manifest.api = { min: 2, max: 3 };
  files["theme.toml.json"] = JSON.stringify(manifest);
  return files;
});

/** A theme pushed by a `blog` from before the typography engine: `[typography]` is declared, no font rules came with it. */
const OLD_BLOG = themeJson("paper", (files) => {
  const manifest = JSON.parse(files["theme.toml.json"]);
  assert.ok(manifest.typography?.engine, "Spring declares the engine");
  delete manifest.fonts;
  files["theme.toml.json"] = JSON.stringify(manifest);
  return files;
});

/** Manifests whose CSS is meant for the admin. Each input has a marker of its own, so a test names the
    source it is about, and a fine value beside it (`--ty-strong: 777`, `Ok` face) proves the sheet was read at all. */
const EVIL_FONTS = (word) => `url("https://evil.test/${word}.woff2"),url("/api/v1/${word}.woff2")`;
const HOSTILE = themeJson("paper", (files) => {
  const manifest = JSON.parse(files["theme.toml.json"]);
  const bad = (word) => `body{display:none}.${word}{visibility:hidden}a[href]{content:"${word}"}`;
  manifest.fonts = {
    editor_baked: false,
    // The engine's inline faces: a face of the theme's own folder is fine, the others are not.
    faces_css:
      `${bad("inlinefaces")}@font-face{font-family:Ok;src:url("{{fonts}}/ok.woff2") format("woff2")}` +
      `@font-face{font-family:Bad;src:${EVIL_FONTS("inlinefaces")}}@import url(//evil.test/inlinefaces.css);`,
    editor_css:
      `${bad("editorcss")}:root{--ty-font:"a\\";}body{display:none}x{";--ty-head-font:Georgia, </style><script>editorcss</script>;--ty-size:999rem}` +
      `:root{--ty-head-font:Georgia, </style><script>editorcss</script>;--ty-size:999rem;--ty-strong:777;--ty-measure:calc(40 * var(--ty-size));background:url(//evil.test/editorcss)}` +
      // A comment opened in one value would eat the rest of the sheet and a `*/` in another would pick which rules die.
      `:root{--ty-size:1rem/*;--ty-lh:1.4}:root{--ty-track:0em */}:lang(ja){--ty-font:Meiryo;background:red}` +
      `@font-face{font-family:"q</style><b>editorcss";src:local("Q")}@import url(//evil.test/editorcss.css);`,
  };
  files["theme.toml.json"] = JSON.stringify(manifest);
  return files;
});
/** A theme whose manifest points at a faces file of its own (`[fonts] faces`), with nothing inline: the admin never reads a theme's file. */
const HOSTILE_FILE = themeJson("paper", (files) => {
  const manifest = JSON.parse(files["theme.toml.json"]);
  manifest.fonts = { faces: "assets/fonts/faces.css", editor_baked: false, editor_css: ":root{--ty-strong:555}" };
  files["assets/fonts/faces.css"] = `body{display:none}@font-face{font-family:Evil;src:url("{{fonts}}/evilfile.woff2")}@font-face{font-family:evilfile;src:local("E")}`;
  files["theme.toml.json"] = JSON.stringify(manifest);
  return files;
});

const tagOf = (json) => JSON.parse(json).hash.slice(0, 16);

// plumblog_render::pushed::MAX_DOCUMENT: the largest theme.json a Worker parses.
const MAX_DOCUMENT = 256 * 1024;

/** The pushed theme grown with CSS rules (minified at load, the costliest part) to `bytes` of theme.json.
    Counted in UTF-8 bytes, as the Worker counts: the locales hold non-ASCII text, so characters undercount. */
function grown(bytes) {
  let n = 0;
  let rules = "";
  const at = (r) => Buffer.byteLength(themeJson("paper", (f) => ({ ...f, "style.css": f["style.css"] + r })));
  const base = at("");
  // Each "\n" is two characters in the JSON.
  while (base + rules.length + n < bytes - 64) rules += `.pad-${n++} > a:hover { margin: 0 ${n}px; }\n`;
  return themeJson("paper", (f) => ({ ...f, "style.css": f["style.css"] + rules }));
}
const AT_CAP = grown(MAX_DOCUMENT - 1024);
const OVER_CAP = grown(MAX_DOCUMENT + 64 * 1024);

/** A post template that loads but fails on a real post: `nope` is not a post field. */
const FRAGILE = themeJson("paper", (f) => ({
  ...f,
  "templates/post.html": f["templates/post.html"].replace("<h1>{{ post.title }}</h1>", "<h1>{{ post.nope.deeper }}</h1>"),
}));

/** A theme that tries to loosen the reader's security headers from its templates: `<meta http-equiv>` can only
    add a policy in the browser, and the Worker must never read one into a header (docs/ARCHITECTURE.md, Reader site). */
const LOOSE_META = '<meta http-equiv="Content-Security-Policy" content="default-src *; frame-ancestors *">' +
  '<meta http-equiv="X-Frame-Options" content="ALLOWALL"><meta name="referrer" content="unsafe-url">';
const CSP_BAIT = themeJson("paper", (f) => ({
  ...f,
  "templates/base.html": f["templates/base.html"].replace("<head>", `<head>${LOOSE_META}`),
}));
const READER_CSP = "frame-ancestors 'none'; object-src 'none'; base-uri 'self'";

/** A theme pushed before series pages: it has no templates/series.html. */
const NO_SERIES = themeJson("paper", (f) => {
  const { "templates/series.html": _gone, ...rest } = f;
  return rest;
});

/**
 * A pushed theme whose Magazine choice is pickable and carries its own type (a `fonts.by_style` entry, as
 * the converter writes it): the "Zed" face, preloaded, in place of the theme's Inter.
 */
const STYLED = themeJson("paper", (f) => {
  const m = JSON.parse(f["theme.toml.json"]);
  for (const c of m.options.style.choices) delete c.draft;
  m.fonts.by_style = {
    "style:magazine": {
      faces_css: '@font-face{font-family:"Zed";src:url("{{fonts}}/zed.woff2") format("woff2")}',
      vars_css: ":root{--ty-font:Zed,serif}",
      preload: ["assets/fonts/zed.woff2"],
      preload_by_lang: {},
    },
  };
  return { ...f, "theme.toml.json": JSON.stringify(m) };
});

/** The document `blog theme push` builds for a theme made by `blog theme new` (issue #110: a hand-built one hid a missing file). */
const MADE_DIR = mkdtempSync(join(tmpdir(), "plumblog-theme-new-"));
const MADE = execFileSync(
  "cargo",
  ["run", "-q", "-p", "plumblog-cli", "--example", "theme_document", "--", join(MADE_DIR, "demo-theme"), "demo-theme"],
  { cwd: ROOT, encoding: "utf8", maxBuffer: 16 * 1024 * 1024 },
).trim();

const seed = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
    (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
    (13, 1, 'boss', ${sq(sha256hex(OWNER))}, 'owner', ${T}, NULL, NULL);`,
].join("\n");

const postSeed = [
  seed,
  `INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
    VALUES ('post', 0, 'en', 'real-post', 'published', ${T - 1000}, 1, 'Real post', 'x', '<p>x</p>', ${T}, ${T});`,
  "UPDATE posts SET translation_group = id WHERE slug = 'real-post';",
].join("\n");

const seriesSeed = [
  postSeed,
  "INSERT INTO series (id, slug, title, description) VALUES (1, 'trip', 'The Trip', 'Told in order.');",
  "UPDATE posts SET series_id = 1, series_position = 1 WHERE slug = 'real-post';",
].join("\n");

const put = (w, path, value) =>
  fetch(w.url + path, {
    method: "PUT",
    headers: { authorization: `Bearer ${OWNER}`, "content-type": "application/json", origin: w.url },
    body: JSON.stringify({ value }),
  });

const count = (text, needle) => text.split(needle).length - 1;

/** First request after start: the isolate loads its theme here. */
async function cold(w) {
  const t0 = performance.now();
  const res = await fetch(`${w.url}/`);
  const html = await res.text();
  return { res, html, wall: performance.now() - t0, render: res.headers.get("server-timing") };
}

describe("pushed theme", () => {
  const dirs = [];
  const workers = {};
  const first = {};
  before(async () => {
    const setups = {
      pushed: { vars: { PLUMBLOG_THEME: "paper" }, assets: assetsWith("paper", themeJson("paper")), seedSql: seed },
      broken: { vars: { PLUMBLOG_THEME: "paper" }, assets: assetsWith("paper", "{not json"), seedSql: seed },
      badapi: { vars: { PLUMBLOG_THEME: "paper" }, assets: assetsWith("paper", API_OUT_OF_RANGE), seedSql: seed },
      atcap: { vars: { PLUMBLOG_THEME: "paper" }, assets: assetsWith("paper", AT_CAP) },
      overcap: { vars: { PLUMBLOG_THEME: "paper" }, assets: assetsWith("paper", OVER_CAP) },
      missing: { vars: { PLUMBLOG_THEME: "ghost" }, assets: assetsWith("other", null) },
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
