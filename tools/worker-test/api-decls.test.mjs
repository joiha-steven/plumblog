// The read-only routes the admin builds its Appearance and plugin tabs from: installed themes
// and option declarations, through the real Worker, in the shapes generated from crates/model.
// The Worker bundles one plugin (stats), whose declarations are not read here: plugin
// declarations are covered only for their gate and 404; crates/render/tests/extensions.rs covers a loaded plugin.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync, readdirSync } from "node:fs";
import { after, before, test } from "node:test";

import * as gen from "../../web/admin/src/api/model.gen.ts";
import { checkShape } from "../shape-check.mjs";
import { startWorker } from "./harness.mjs";

const { SHAPES, ...rest } = gen;
const lists = Object.fromEntries(Object.entries(rest).filter(([, v]) => Array.isArray(v)));
const check = (name, value) => checkShape(SHAPES, lists, name, value);

const T = Date.now();
const DAY = 86_400_000;
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const b64u = (buf) => Buffer.from(buf).toString("base64url");
const OWNER = b64u(randomBytes(32));
const WRITER = b64u(randomBytes(32));
const READ_TOKEN = `plb_${b64u(randomBytes(32))}`;

const theme = (f) => readFileSync(new URL(`../../themes/spring/${f}`, import.meta.url), "utf8");
/** `[options.<key>]` tables of theme.toml and their `type`, without a TOML parser. */
const declared = theme("theme.toml")
  .split(/^\[/m)
  .filter((t) => t.startsWith("options."))
  .map((t) => [t.match(/^options\.(\w+)\]/)[1], t.match(/^type = "(\w+)"$/m)[1]]);
/** One `[options]` string of a locale file. */
const localeText = (lang, key) => {
  const section = theme(`locales/${lang}.toml`).split(/^\[options\]$/m)[1];
  return section.match(new RegExp(`^${key} = "(.*)"$`, "m"))[1];
};

let w;
before(async () => {
  w = await startWorker({
    seedSql: [
      `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}),
        (2, 'will', 'will', 'Will', 'writer', NULL, NULL, ${T}, ${T});`,
      `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES
        ('${sha256hex(OWNER)}', 1, ${T}, ${T + DAY}),
        ('${sha256hex(WRITER)}', 2, ${T}, ${T + DAY});`,
      `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (1, 'reader', '${sha256hex(READ_TOKEN)}', 'read', ${T}, NULL, NULL);`,
    ].join("\n"),
  });
});
after(async () => {
  await w?.stop();
});

async function get(path, session = OWNER) {
  const headers = { origin: w.url };
  if (session) headers.cookie = `__Host-plumblog_session=${session}`;
  const res = await fetch(w.url + path, { headers });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}
const shaped = (name, r) => {
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(check(name, r.json), [], r.text);
  return r.json;
};
const refused = (r, status, code) => {
  assert.equal(r.status, status, r.text);
  assert.equal(r.json.error, code, r.text);
};
async function mcp(method, params) {
  const res = await fetch(`${w.url}/mcp`, {
    method: "POST",
    headers: { "content-type": "application/json", accept: "application/json", authorization: `Bearer ${READ_TOKEN}` },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, ...(params ? { params } : {}) }),
  });
  return (await res.json()).result;
}

test("the theme list shows the embedded default theme, active", async () => {
  const { themes } = shaped("theme_list", await get("/api/v1/themes"));
  const version = theme("theme.toml").match(/^version = "(.*)"$/m)[1];
  // `key` of the theme's own `[meta]` table in `locales/<lang>.toml`.
  const meta = (lang, key) => {
    const table = theme(`locales/${lang}.toml`).match(/^\[meta\]\n([\s\S]*?)(?=^\[)/m)[1];
    return table.match(new RegExp(`^${key} = "(.*)"$`, "m"))[1];
  };
  const description = (lang) => meta(lang, "description");
  assert.deepEqual(themes, [
    { name: "spring", title: meta("en", "name"), version, description: description("en"), author: "plumblog", active: true, source: "embedded", available: true },
  ]);
  // Any signed-in caller, like theme option values.
  shaped("theme_list", await get("/api/v1/themes", WRITER));
  // Description in the asked language, English for one the theme lacks.
  const vi = shaped("theme_list", await get("/api/v1/themes?lang=vi_VN")).themes[0];
  assert.equal(vi.description, description("vi"));
  assert.equal(vi.title, "Spring");
  assert.equal(shaped("theme_list", await get("/api/v1/themes?lang=fr")).themes[0].description, description("en"));
});

// The bundled plugins are the folders of plugins/, each with `[meta] description` in its locales.
const bundled = readdirSync(new URL("../../plugins/", import.meta.url), { withFileTypes: true }).filter((d) => d.isDirectory()).map((d) => d.name).sort();
const pluginMeta = (name, lang, key) =>
  new RegExp(`^${key} = "(.*)"$`, "m").exec(readFileSync(new URL(`../../plugins/${name}/locales/${lang}.toml`, import.meta.url), "utf8"))[1];
const pluginDescription = (name, lang) => pluginMeta(name, lang, "description");

test("the plugin list names every bundled plugin, off until enabled but the default-on ones, for any signed-in caller", async () => {
  assert.ok(bundled.length >= 3, "the sample plugins are bundled");
  const en = shaped("plugin_list", await get("/api/v1/plugins")).plugins;
  // embeds and lightbox are on from the start (migrations 0051, 0055), so they alone have a time of change.
  const on = (n) => n === "embeds" || n === "lightbox";
  assert.deepEqual(en.map((p) => [p.name, p.enabled, p.available, p.updated_at !== null, p.author]), bundled.map((n) => [n, on(n), true, on(n), "plumblog"]));
  assert.ok(en.every((p) => p.uploaded === false), "none of them came as a package");
  assert.deepEqual(en.map((p) => p.description), bundled.map((n) => pluginDescription(n, "en")));
  // Description in the asked language, for writers too.
  const vi = shaped("plugin_list", await get("/api/v1/plugins?lang=vi", WRITER)).plugins;
  assert.deepEqual(vi.map((p) => p.description), bundled.map((n) => pluginDescription(n, "vi")));
  // The human name is the package's own `meta.name`, translated too.
  assert.deepEqual(en.map((p) => p.title), bundled.map((n) => pluginMeta(n, "en", "name")));
  assert.deepEqual(vi.map((p) => p.title), bundled.map((n) => pluginMeta(n, "vi", "name")));
  refused(await get("/api/v1/plugins", null), 401, "auth.unauthenticated");
});

test("the default theme's declarations match its theme.toml", async () => {
  assert.ok(declared.length >= 5, `found ${declared.length} options in theme.toml`);
  const d = shaped("option_declarations", await get("/api/v1/themes/spring/declarations"));
  assert.equal(d.name, "spring");
  assert.equal(d.lang, "en", "English without ?lang");
  assert.deepEqual(
    d.options.map((o) => [o.key, o.type]),
    [...declared].sort(([a], [b]) => (a < b ? -1 : 1)),
  );
  const by = Object.fromEntries(d.options.map((o) => [o.key, o]));
  assert.deepEqual([by.excerpt_words.min, by.excerpt_words.max, by.excerpt_words.step], [0, 120, 5]);
  assert.equal(by.excerpt_words.default, 55);
  assert.equal(by.accent.token, "accent");
  assert.deepEqual(by.style.choices.map((c) => c.value), ["writer", "book", "magazine"], "draft styles are not offered (none ships)");
  assert.equal(by.sidenotes.label, localeText("en", "sidenotes"));
  assert.deepEqual(d.groups.map((g) => g.key).sort(), ["look", "reading"]);
  // Writers read it as they read the values.
  shaped("option_declarations", await get("/api/v1/themes/spring/declarations", WRITER));
});

test("labels come in the asked language, English for one the theme lacks", async () => {
  const vi = shaped("option_declarations", await get("/api/v1/themes/spring/declarations?lang=vi"));
  assert.equal(vi.lang, "vi");
  const style = vi.options.find((o) => o.key === "style");
  assert.equal(style.label, localeText("vi", "style"));
  assert.equal(style.help, localeText("vi", "style_help"));
  assert.equal(style.label_key, "options.style");
  assert.equal(vi.groups.find((g) => g.key === "look").label, localeText("vi", "group_look"));
  const region = shaped("option_declarations", await get("/api/v1/themes/spring/declarations?lang=vi-VN"));
  assert.equal(region.lang, "vi");
  const fr = shaped("option_declarations", await get("/api/v1/themes/spring/declarations?lang=fr"));
  assert.equal(fr.lang, "en");
  assert.equal(fr.options.find((o) => o.key === "style").label, localeText("en", "style"));
});

test("unknown themes and plugins are 404; plugin declarations are for plugin managers only", async () => {
  refused(await get("/api/v1/themes/nope/declarations"), 404, "store.not_found");
  refused(await get("/api/v1/plugins/nope/declarations"), 404, "store.not_found");
  // Access before lookup: a writer learns nothing, not even whether the plugin exists.
  refused(await get("/api/v1/plugins/nope/declarations", WRITER), 403, "auth.forbidden");
  refused(await get("/api/v1/themes/Bad/declarations"), 400, "input.invalid");
  for (const path of ["/api/v1/themes", "/api/v1/themes/spring/declarations"]) {
    refused(await get(path, null), 401, "auth.unauthenticated");
  }
});

test("a read token gets theme declarations over MCP, but not plugin ones", async () => {
  const r = await mcp("tools/call", { name: "theme_declarations", arguments: { name: "spring", lang: "vi" } });
  assert.equal(r.isError, false, JSON.stringify(r));
  assert.deepEqual(check("option_declarations", r.structuredContent), []);
  assert.equal(r.structuredContent.lang, "vi");
  const names = (await mcp("tools/list")).tools.map((t) => t.name);
  assert.ok(names.includes("theme_list") && names.includes("theme_declarations"), names.join());
  assert.ok(!names.includes("plugin_declarations"), "plugin.manage is beyond a read token");
  // Unlisted is not enough: calling it anyway is refused before any lookup.
  const called = await mcp("tools/call", { name: "plugin_declarations", arguments: { name: "hello" } });
  assert.equal(called.isError, true, JSON.stringify(called));
  assert.deepEqual(called.structuredContent, { error: "auth.forbidden" });
});

test("a language tag is read case-insensitively, with _ as -", async () => {
  for (const lang of ["VI", "vi_VN", "Vi-vn"]) {
    const r = await mcp("tools/call", { name: "theme_declarations", arguments: { name: "spring", lang } });
    assert.equal(r.structuredContent.lang, "vi", lang);
  }
});

// --- `_active`: the theme that renders, for the two read routes (the admin asks in parallel with the list) ---

async function write(method, path, body) {
  const res = await fetch(w.url + path, {
    method,
    headers: { origin: w.url, cookie: `__Host-plumblog_session=${OWNER}`, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}

test("_active answers like the active theme's own name, for declarations and values", async () => {
  const named = await get("/api/v1/themes/spring/declarations?lang=vi");
  const alias = await get("/api/v1/themes/_active/declarations?lang=vi");
  assert.equal(alias.text, named.text);
  assert.equal(shaped("option_declarations", alias).name, "spring");
  assert.equal((await write("PUT", "/api/v1/themes/spring/options/excerpt_words", { value: 60 })).status, 204);
  const values = await get("/api/v1/themes/spring/options");
  assert.equal((await get("/api/v1/themes/_active/options")).text, values.text);
  assert.equal(values.json.options.excerpt_words, 60);
  // Read like the named routes: any signed-in caller, nobody anonymous.
  shaped("option_declarations", await get("/api/v1/themes/_active/declarations", WRITER));
  refused(await get("/api/v1/themes/_active/options", null), 401, "auth.unauthenticated");
});

test("_active is read-only: writes refuse it and nothing is stored under it", async () => {
  refused(await write("PUT", "/api/v1/themes/_active/options/excerpt_words", { value: 10 }), 400, "input.invalid");
  refused(await write("DELETE", "/api/v1/themes/_active/options"), 400, "input.invalid");
  assert.equal((await get("/api/v1/themes/spring/options")).json.options.excerpt_words, 60, "the real values are untouched");
  // Plugins have no alias: the name is checked like any other.
  refused(await get("/api/v1/plugins/_active/declarations"), 400, "input.invalid");
});

test("_active with a bound theme that did not load is 409 theme.unavailable", async () => {
  const bound = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha256hex(OWNER)}', 1, ${T}, ${T + DAY});`,
    vars: { PLUMBLOG_THEME: "ghost" },
  });
  try {
    const headers = { origin: bound.url, cookie: `__Host-plumblog_session=${OWNER}` };
    for (const what of ["declarations", "options"]) {
      const res = await fetch(`${bound.url}/api/v1/themes/_active/${what}`, { headers });
      assert.equal(res.status, 409, what);
      assert.equal((await res.json()).error, "theme.unavailable");
    }
  } finally {
    await bound.stop();
  }
});

test("the reference documents _active on the two theme read routes only", async () => {
  const ref = (await get("/api/v1/reference")).json;
  // Every route with a note, exactly: the two theme reads (`_active`), the icon upload, the
  // post create and update (their language rules while multilang is off), the posts list (`q`)
  // the media clean routes (anonymity mode, their order and limits) and the upload in parts but
  // its read (decision 2026-12-07-chunked-upload: sizes, the picture rule, retries, cleanup), and
  // the tag update (`section` needs `settings.manage`; decision 2026-12-10-sections), and the two settings writes
  // (two keys only `blog setup` writes; decision 2026-12-31-setup-only-settings).
  const noted = ref.routes.filter((r) => r.note !== "").map((r) => `${r.method} ${r.path}`).sort();
  assert.deepEqual(noted, ["DELETE /api/v1/media/uploads/{id}", "DELETE /api/v1/settings/{key}", "GET /api/v1/media/uncleaned", "GET /api/v1/posts", "GET /api/v1/themes/{name}/declarations", "GET /api/v1/themes/{name}/options", "PATCH /api/v1/posts/{id}", "PATCH /api/v1/tags/{id}", "POST /api/v1/media/uploads", "POST /api/v1/media/uploads/{id}/complete", "POST /api/v1/posts", "PUT /api/v1/media/uploads/{id}/parts/{n}", "PUT /api/v1/settings/{key}", "PUT /api/v1/site/icons/{size}"]);
  const note = (method, path) => ref.routes.find((r) => r.method === method && r.path === path).note;
  for (const path of ["/api/v1/themes/{name}/declarations", "/api/v1/themes/{name}/options"]) assert.match(note("GET", path), /_active/);
  for (const method of ["PUT", "DELETE"]) assert.match(note(method, "/api/v1/settings/{key}"), /`origin`.*`blog setup`/s);
  const icon = note("PUT", "/api/v1/site/icons/{size}");
  assert.doesNotMatch(icon, /_active/);
  assert.match(icon, /180, 192 or 512/);
  assert.match(icon, /image\/png/);
  assert.match(icon, /`hash`/);
  assert.match(note("GET", "/api/v1/posts"), /`q`/);
  for (const [method, path] of [["POST", "/api/v1/media/uploads"], ["PUT", "/api/v1/media/uploads/{id}/parts/{n}"], ["POST", "/api/v1/media/uploads/{id}/complete"], ["DELETE", "/api/v1/media/uploads/{id}"]]) assert.doesNotMatch(note(method, path), /_active/);
  assert.match(note("POST", "/api/v1/media/uploads"), /`scrubbed: true`/);
  assert.match(note("PUT", "/api/v1/media/uploads/{id}/parts/{n}"), /`Content-Length` must be exactly `part_bytes`/);
});
