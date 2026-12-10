// Shared by theme.test.mjs and theme-fallback.test.mjs: the pushed-theme documents, seeds and helpers.
// Two files so the Worker starts (one at a time, 15-30 s each on CI) fill two shard slots, not one (#657).
import assert from "node:assert/strict";
import { ASSETS_DIR } from "./harness.mjs";
import { execFileSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { cpSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
export const SPRING = join(ROOT, "themes/spring");
export const DEFAULT_ACCENT = "#8a2d6f";
export const MARKER_ACCENT = "#0b6e4f";
export const T = Date.now();
export const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
export const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
export const OWNER = `plb_${randomBytes(32).toString("base64url")}`;

export function walk(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
    e.isDirectory() ? walk(join(dir, e.name)) : [join(dir, e.name)],
  );
}

// THEME_API 2 carries each TOML file as its JSON form under `<path>.json`; Node has no TOML
// parser, so the same converter `blog theme push` uses prints them (once per run).
export const TOML_AS_JSON = JSON.parse(
  execFileSync("cargo", ["run", "-q", "-p", "plumblog-render", "--example", "theme_json", "--", SPRING], {
    cwd: ROOT,
    encoding: "utf8",
    maxBuffer: 16 * 1024 * 1024,
  }),
);

/** The spring theme's text files (the set crates/worker build.rs embeds), renamed `name`, accent changed. */
export function pushedFiles(name) {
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
export function assetsWith(name, themeJson) {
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

export function themeJson(name, edit = (f) => f) {
  const files = edit(pushedFiles(name));
  const hash = sha256hex(JSON.stringify(files));
  return JSON.stringify({ api: 2, name, version: "0.2.0", hash, files });
}

/** A pushed theme whose manifest asks for a core API range that leaves out this blog's. */
export const API_OUT_OF_RANGE = themeJson("paper", (files) => {
  const manifest = JSON.parse(files["theme.toml.json"]);
  manifest.api = { min: 2, max: 3 };
  files["theme.toml.json"] = JSON.stringify(manifest);
  return files;
});

/** A theme pushed by a `blog` from before the typography engine: `[typography]` is declared, no font rules came with it. */
export const OLD_BLOG = themeJson("paper", (files) => {
  const manifest = JSON.parse(files["theme.toml.json"]);
  assert.ok(manifest.typography?.engine, "Spring declares the engine");
  delete manifest.fonts;
  files["theme.toml.json"] = JSON.stringify(manifest);
  return files;
});

/** Manifests whose CSS is meant for the admin. Each input has a marker of its own, so a test names the
    source it is about, and a fine value beside it (`--ty-strong: 777`, `Ok` face) proves the sheet was read at all. */
export const EVIL_FONTS = (word) => `url("https://evil.test/${word}.woff2"),url("/api/v1/${word}.woff2")`;
export const HOSTILE = themeJson("paper", (files) => {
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
export const HOSTILE_FILE = themeJson("paper", (files) => {
  const manifest = JSON.parse(files["theme.toml.json"]);
  manifest.fonts = { faces: "assets/fonts/faces.css", editor_baked: false, editor_css: ":root{--ty-strong:555}" };
  files["assets/fonts/faces.css"] = `body{display:none}@font-face{font-family:Evil;src:url("{{fonts}}/evilfile.woff2")}@font-face{font-family:evilfile;src:local("E")}`;
  files["theme.toml.json"] = JSON.stringify(manifest);
  return files;
});

export const tagOf = (json) => JSON.parse(json).hash.slice(0, 16);

// plumblog_render::pushed::MAX_DOCUMENT: the largest theme.json a Worker parses.
export const MAX_DOCUMENT = 256 * 1024;

/** The pushed theme grown with CSS rules (minified at load, the costliest part) to `bytes` of theme.json.
    Counted in UTF-8 bytes, as the Worker counts: the locales hold non-ASCII text, so characters undercount. */
export function grown(bytes) {
  let n = 0;
  let rules = "";
  const at = (r) => Buffer.byteLength(themeJson("paper", (f) => ({ ...f, "style.css": f["style.css"] + r })));
  const base = at("");
  // Each "\n" is two characters in the JSON.
  while (base + rules.length + n < bytes - 64) rules += `.pad-${n++} > a:hover { margin: 0 ${n}px; }\n`;
  return themeJson("paper", (f) => ({ ...f, "style.css": f["style.css"] + rules }));
}
export const AT_CAP = grown(MAX_DOCUMENT - 1024);
export const OVER_CAP = grown(MAX_DOCUMENT + 64 * 1024);

/** A post template that loads but fails on a real post: `nope` is not a post field. */
export const FRAGILE = themeJson("paper", (f) => ({
  ...f,
  "templates/post.html": f["templates/post.html"].replace("<h1>{{ post.title }}</h1>", "<h1>{{ post.nope.deeper }}</h1>"),
}));

/** A theme that tries to loosen the reader's security headers from its templates: `<meta http-equiv>` can only
    add a policy in the browser, and the Worker must never read one into a header (docs/ARCHITECTURE.md, Reader site). */
export const LOOSE_META = '<meta http-equiv="Content-Security-Policy" content="default-src *; frame-ancestors *">' +
  '<meta http-equiv="X-Frame-Options" content="ALLOWALL"><meta name="referrer" content="unsafe-url">';
export const CSP_BAIT = themeJson("paper", (f) => ({
  ...f,
  "templates/base.html": f["templates/base.html"].replace("<head>", `<head>${LOOSE_META}`),
}));
export const READER_CSP = "frame-ancestors 'none'; object-src 'none'; base-uri 'self'";

/** A theme pushed before series pages: it has no templates/series.html. */
export const NO_SERIES = themeJson("paper", (f) => {
  const { "templates/series.html": _gone, ...rest } = f;
  return rest;
});

/**
 * A pushed theme whose Magazine choice is pickable and carries its own type (a `fonts.by_style` entry, as
 * the converter writes it): the "Zed" face, preloaded, in place of the theme's Inter.
 */
export const STYLED = themeJson("paper", (f) => {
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

export const seed = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
    (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
    (13, 1, 'boss', ${sq(sha256hex(OWNER))}, 'owner', ${T}, NULL, NULL);`,
].join("\n");

export const postSeed = [
  seed,
  `INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
    VALUES ('post', 0, 'en', 'real-post', 'published', ${T - 1000}, 1, 'Real post', 'x', '<p>x</p>', ${T}, ${T});`,
  "UPDATE posts SET translation_group = id WHERE slug = 'real-post';",
].join("\n");

export const seriesSeed = [
  postSeed,
  "INSERT INTO series (id, slug, title, description) VALUES (1, 'trip', 'The Trip', 'Told in order.');",
  "UPDATE posts SET series_id = 1, series_position = 1 WHERE slug = 'real-post';",
].join("\n");

export const put = (w, path, value) =>
  fetch(w.url + path, {
    method: "PUT",
    headers: { authorization: `Bearer ${OWNER}`, "content-type": "application/json", origin: w.url },
    body: JSON.stringify({ value }),
  });

export const count = (text, needle) => text.split(needle).length - 1;

/** First request after start: the isolate loads its theme here. */
export async function cold(w) {
  const t0 = performance.now();
  const res = await fetch(`${w.url}/`);
  const html = await res.text();
  return { res, html, wall: performance.now() - t0, render: res.headers.get("server-timing") };
}
