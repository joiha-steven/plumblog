// What a site holds, item by item, and the differences between two such snapshots.
// upgrade.test.mjs takes one before and one after an upgrade and requires no difference. A
// snapshot reads the local D1 and R2 files a Worker left in its `--persist-to` dir, plus what
// readers get over HTTP. Every value is plain JSON, keyed by the object (post 3, media 1,
// r2 media/.../x.jpg), so a report names the object and the field.
import { createHash } from "node:crypto";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";

import { d1Query, r2File } from "./harness.mjs";
import { DatabaseSync } from "node:sqlite";

const sha256hex = (b) => createHash("sha256").update(b).digest("hex");

/** Every file under `dir`, by name (miniflare names R2 blobs by id). */
function filesByName(dir, out = new Map()) {
  let names;
  try {
    names = readdirSync(dir);
  } catch {
    return out;
  }
  for (const n of names) {
    const p = join(dir, n);
    if (statSync(p).isDirectory()) filesByName(p, out);
    else out.set(n, p);
  }
  return out;
}

/** The local R2 objects under `prefix`: [{ key, size, path }], path the file of its bytes (or null). */
export function r2Objects(state, prefix = "media/") {
  const file = r2File(state);
  if (file === null) return [];
  const db = new DatabaseSync(file);
  let rows;
  try {
    rows = db.prepare("SELECT key, blob_id, size FROM _mf_objects WHERE key LIKE ? ORDER BY key").all(`${prefix}%`);
  } finally {
    db.close();
  }
  const blobs = filesByName(join(state, "v3/r2"));
  return rows.map((r) => ({ key: r.key, size: Number(r.size), path: blobs.get(r.blob_id) ?? null }));
}

/** The local R2 objects under `media/` and `packages/` (installed themes and plugins): key -> { size, sha256 }. */
export function r2Media(state) {
  const out = {};
  for (const o of [...r2Objects(state), ...r2Objects(state, "packages/")]) out[o.key] = { size: o.size, sha256: o.path ? sha256hex(readFileSync(o.path)) : "(blob missing)" };
  return out;
}

/** The file holding the bytes of R2 object `key` in a local state dir, or null. */
export const r2BlobPath = (state, key) => r2Objects(state).find((o) => o.key === key)?.path ?? null;

/** The path a reader opens a post at: the main language at /<slug>, others at /<lang>/<slug>. */
const postPath = (p, mainLang) => (p.lang === mainLang ? `/${p.slug}` : `/${p.lang}/${p.slug}`);

/** Visible text of an HTML fragment: tags dropped, entities of markup and spaces collapsed. */
const textOf = (html) => html.replace(/<[^>]*>/g, " ").replace(/&nbsp;|\s+/g, " ").trim();

/**
 * Facts a reader gets from a post page: the article text (by hash), images (bytes by hash),
 * linked or played files (bytes by hash, type, disposition), language links, comments shown.
 */
async function readPage(url, path, origin) {
  const res = await fetch(url + path, { redirect: "manual" });
  const html = await res.text();
  if (res.status !== 200) return { reader_status: res.status };
  const local = (u) => u.replaceAll("&amp;", "&").replace(origin, "");
  const images = {};
  for (const m of html.matchAll(/<img\b[^>]*?\ssrc="([^"]+)"/g)) {
    const src = local(m[1]);
    if (!src.startsWith("/media/") || src in images) continue;
    const r = await fetch(url + src);
    images[src] = r.status === 200 ? sha256hex(Buffer.from(await r.arrayBuffer())) : `HTTP ${r.status}`;
  }
  // Files a post links or plays (a PDF, a video): their bytes and the headers that decide
  // whether a reader downloads or plays them.
  const files = {};
  for (const m of html.matchAll(/<(?:a\b[^>]*?\shref|source\b[^>]*?\ssrc|video\b[^>]*?\ssrc)="([^"]+)"/g)) {
    const src = local(m[1]);
    if (!src.startsWith("/media/") || src in images || src in files) continue;
    const r = await fetch(url + src);
    const bytes = Buffer.from(await r.arrayBuffer());
    files[src] = r.status === 200 ? `${sha256hex(bytes)} | ${r.headers.get("content-type")} | ${r.headers.get("content-disposition") ?? "-"}` : `HTTP ${r.status}`;
  }
  const alternates = {};
  for (const m of html.matchAll(/<link\b[^>]*>/g)) {
    const tag = m[0];
    const lang = /hreflang="([^"]+)"/.exec(tag)?.[1];
    const href = /href="([^"]+)"/.exec(tag)?.[1];
    if (/rel="alternate"/.test(tag) && lang && href) alternates[lang] = local(href);
  }
  const comments = [...html.matchAll(/<li class="comment[^"]*" id="c(\d+)"/g)].map((m) => Number(m[1]));
  // The post body as the default theme wraps it (themes/spring/templates/post.html).
  const prose = /<div class="prose"[^>]*>([\s\S]*?)<\/div>\s*<footer class="post-foot">/.exec(html)?.[1];
  const text = prose === undefined ? "(no prose block)" : sha256hex(textOf(prose));
  return { reader_status: 200, article_text_sha256: text, images, files, alternates, comments_shown: comments };
}

/** The first `<tag>` text in an XML fragment, or its `href` for an Atom link. */
const xmlField = (xml, tag) => new RegExp(`<${tag}\\b[^>]*>([\\s\\S]*?)</${tag}>`).exec(xml)?.[1] ?? "";

/** A feed's items as { url, title, date, content }: RSS, Atom or JSON Feed; date is every date the item gives. */
function feedItems(path, text) {
  if (path.endsWith(".json")) {
    return JSON.parse(text).items.map((i) => ({ url: i.url, title: i.title ?? "", date: `${i.date_published ?? ""} ${i.date_modified ?? ""}`.trim(), content: i.content_html ?? i.content_text ?? "" }));
  }
  if (text.includes("<entry")) {
    return [...text.matchAll(/<entry>([\s\S]*?)<\/entry>/g)].map(([, e]) => ({
      url: (/<link\b[^>]*?href="([^"]+)"/.exec(e)?.[1] ?? "").replaceAll("&amp;", "&"), title: xmlField(e, "title"),
      date: `${xmlField(e, "published")} ${xmlField(e, "updated")}`.trim(), content: xmlField(e, "content") || xmlField(e, "summary"),
    }));
  }
  return [...text.matchAll(/<item>([\s\S]*?)<\/item>/g)].map(([, i]) => ({
    url: xmlField(i, "link"), title: xmlField(i, "title"), date: xmlField(i, "pubDate"), content: xmlField(i, "content:encoded") || xmlField(i, "description"),
  }));
}

/**
 * A feed's item links in order, and per item its title, dates and a hash of its content (as
 * `item <url>` fields, so a report names the post); a sitemap's <loc>s with each <lastmod>
 * (`lastmod <loc>` fields). Relative to the site.
 */
async function readFeed(url, path, origin) {
  const res = await fetch(url + path);
  const text = await res.text();
  if (res.status !== 200) return { reader_status: res.status };
  const local = (u) => u.replaceAll(origin, "");
  if (path.includes("sitemap")) {
    const urls = [...text.matchAll(/<url>([\s\S]*?)<\/url>/g)].map(([, u]) => ({ loc: local(xmlField(u, "loc")), lastmod: xmlField(u, "lastmod") || "(none)" }));
    return { reader_status: 200, links: urls.map((u) => u.loc), ...Object.fromEntries(urls.map((u) => [`lastmod ${u.loc}`, u.lastmod])) };
  }
  const items = feedItems(path, text);
  const fields = Object.fromEntries(items.map((i) => [`item ${local(i.url)}`, `${i.title} | ${i.date} | ${sha256hex(local(i.content))}`]));
  return { reader_status: 200, links: items.map((i) => local(i.url)), ...fields };
}

/**
 * Facts a reader gets from a list page (home, tag, series): its heading, which of the post and
 * page `paths` it links to in order, and the stored images it shows (bytes by hash).
 * Only known paths count, so theme chrome (menus, pagination markup) is not compared.
 */
async function readList(url, path, origin, paths) {
  const res = await fetch(url + path, { redirect: "manual" });
  const html = await res.text();
  if (res.status !== 200) return { reader_status: res.status, location: (res.headers.get("location") ?? "").replace(origin, "") };
  const main = /<main\b[^>]*>([\s\S]*?)<\/main>/.exec(html)?.[1] ?? html;
  const local = (u) => u.replaceAll("&amp;", "&").replace(origin, "");
  const links = [];
  for (const m of main.matchAll(/<a\b[^>]*?\shref="([^"]+)"/g)) {
    const href = local(m[1]);
    if (paths.has(href) && !links.includes(href)) links.push(href);
  }
  const images = {};
  for (const m of main.matchAll(/<img\b[^>]*?\ssrc="([^"]+)"/g)) {
    const src = local(m[1]);
    if (!src.startsWith("/media/") || src in images) continue;
    const r = await fetch(url + src);
    images[`image ${src}`] = r.status === 200 ? sha256hex(Buffer.from(await r.arrayBuffer())) : `HTTP ${r.status}`;
  }
  return { reader_status: 200, heading: textOf(xmlField(main, "h1")), links, ...images };
}

/** A row with the `hash` columns as `<column>_sha256` (null stays null): long text, compared by hash. */
const hashed = (row, hash = []) => Object.fromEntries(Object.entries(row).map(([k, v]) => (hash.includes(k) ? [`${k}_sha256`, v === null ? null : sha256hex(v)] : [k, v])));

/**
 * The stored rows, every column: each `setting`, user, media (plus its R2 objects), tag, series,
 * revision, passkey, plugin, webhook, package (with the site's active ones) and theme or plugin option. Posts, comments and redirects are in [`snapshot`].
 */
function storedRows(q, state, out) {
  for (const s of q("SELECT key, value_json, updated_at FROM settings ORDER BY key")) out[`setting ${s.key}`] = { label: "", value: JSON.parse(s.value_json), updated_at: s.updated_at };
  // Each run serves the site on its own local port: the row must exist and be an origin. The
  // stored origin itself is asserted unchanged by upgrade.test.mjs before a Worker serves it.
  const o = out["setting origin"];
  if (o) o.value = typeof o.value === "string" && /^https?:\/\/[^/]+$/.test(o.value) ? "(an http(s) origin)" : o.value;
  for (const u of q("SELECT * FROM users ORDER BY id")) {
    const { id, ...row } = u;
    out[`user ${id}`] = { label: u.login, ...hashed(row, ["password_hash"]) };
  }
  // R2 keys an item's commit queued for deletion (migration 0029).
  const trash = q("SELECT key, media_id FROM media_trash ORDER BY key");
  for (const m of q("SELECT * FROM media ORDER BY id")) {
    const variants = JSON.parse(m.variants_json).map((v) => `${v.key} ${v.mime} ${v.width}x${v.height} ${v.bytes}`).sort();
    const { id, variants_json: _, ...row } = m;
    out[`media ${id}`] = { label: m.r2_key, ...row, variants, trash_keys: trash.filter((t) => t.media_id === id).map((t) => t.key) };
  }
  for (const [key, o] of Object.entries(r2Media(state))) out[`r2 ${key}`] = { label: "", ...o };
  for (const t of q("SELECT * FROM tags ORDER BY id")) out[`tag ${t.id}`] = { label: t.slug, ...t };
  for (const s of q("SELECT * FROM series ORDER BY id")) out[`series ${s.id}`] = { label: s.slug, ...s };
  for (const r of q("SELECT * FROM revisions ORDER BY id")) out[`revision ${r.id}`] = { label: `post ${r.post_id}`, ...hashed(r, ["markdown"]) };
  for (const k of q("SELECT * FROM passkeys ORDER BY id")) out[`passkey ${k.id}`] = { label: k.name, ...hashed(k, ["public_key"]) };
  for (const pl of q("SELECT * FROM plugins ORDER BY id")) out[`plugin ${pl.id}`] = { label: "", ...pl };
  for (const w of q("SELECT * FROM webhooks ORDER BY id")) out[`webhook ${w.id}`] = { label: w.url, ...hashed(w, ["secret"]) };
  // Installed theme and plugin packages and which ones the site runs (migrations 0033, 0037):
  // read where the schema has them, so a release that had packages is compared too.
  if (q("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'packages'").length) {
    for (const p of q("SELECT * FROM packages ORDER BY kind, id, version")) out[`package ${p.kind}/${p.id}/${p.version}`] = { label: "", ...p };
    const cols = q("SELECT name FROM pragma_table_info('site') WHERE name IN ('theme_package', 'plugin_packages')").map((c) => c.name);
    if (cols.length) out["site packages"] = { label: "", ...q(`SELECT ${cols.join(", ")} FROM site`)[0] };
  }
  for (const e of q("SELECT * FROM extension_options ORDER BY owner_kind, owner_id, key")) {
    out[`option ${e.owner_kind}/${e.owner_id}/${e.key}`] = { label: "", value: JSON.parse(e.value_json), updated_at: e.updated_at };
  }
}

/**
 * A snapshot of the site a Worker at `url` serves from `state`: { "<object>": { label, ...fields } }.
 * Stored rows are read whole (every column; long text by hash); reader pages by what a reader
 * gets. Absolute links are made relative to the stored `origin` setting, so a site read back on
 * another host compares equal; the origin itself is compared by shape.
 */
export async function snapshot({ state, url }) {
  const q = (sql) => d1Query(state, sql);
  const out = {};
  storedRows(q, state, out);
  const setting = (k) => out[`setting ${k}`]?.value;
  const origin = q("SELECT value_json FROM settings WHERE key = 'origin'").map((r) => JSON.parse(r.value_json))[0] ?? url;
  const mainLang = setting("site_lang") ?? "en";

  const posts = q("SELECT * FROM posts ORDER BY id");
  const tags = q("SELECT pt.post_id, t.slug FROM post_tags pt JOIN tags t ON t.id = pt.tag_id ORDER BY t.slug");
  const used = q("SELECT post_id, media_id FROM post_media ORDER BY media_id");
  for (const p of posts) {
    const path = postPath(p, mainLang);
    const group = posts.filter((g) => g.translation_group === p.translation_group).map((g) => `${g.lang}:${g.id}`).sort();
    const { images = {}, files = {}, ...page } = await readPage(url, path, origin);
    const { id: _id, translation_group: _g, ...row } = p;
    out[`post ${p.id}`] = {
      label: path, ...hashed(row, ["markdown", "html", "toc_json"]), translations: group,
      tags: tags.filter((t) => t.post_id === p.id).map((t) => t.slug), media_used: used.filter((m) => m.post_id === p.id).map((m) => m.media_id), url: path, ...page,
      // One field per image, so a report names the image: "image /media/1/x.jpg <sha256> -> <sha256>".
      ...Object.fromEntries(Object.entries(images).map(([src, sha]) => [`image ${src}`, sha])),
      ...Object.fromEntries(Object.entries(files).map(([src, got]) => [`file ${src}`, got])),
    };
  }
  for (const c of q("SELECT * FROM comments ORDER BY id")) {
    const { id, ...row } = c;
    out[`comment ${id}`] = { label: c.author_name, ...hashed(row, ["body", "body_html"]) };
  }
  for (const r of q("SELECT * FROM redirects ORDER BY from_path")) {
    // Stored with the language (/vi/old); readers of the main language open it without (/old).
    const paths = [r.from_path];
    if (r.from_path.startsWith(`/${mainLang}/`)) paths.push(r.from_path.slice(mainLang.length + 1));
    const reader = {};
    for (const path of paths) {
      const res = await fetch(url + path, { redirect: "manual" });
      await res.arrayBuffer();
      reader[path] = `${res.status} ${(res.headers.get("location") ?? "").replace(origin, "")}`;
    }
    const { from_path: _, ...row } = r;
    out[`redirect ${r.from_path}`] = { label: "", ...row, reader };
  }
  // Folder redirects (migration 0034) where the schema has them: the row, and what a reader of
  // the folder gets for the first tag.
  if (q("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'redirect_prefixes'").length) {
    const tag = q("SELECT slug FROM tags ORDER BY id LIMIT 1")[0]?.slug ?? "x";
    for (const r of q("SELECT * FROM redirect_prefixes ORDER BY from_prefix")) {
      const res = await fetch(`${url}${r.from_prefix}${tag}`, { redirect: "manual" });
      await res.arrayBuffer();
      out[`folder-redirect ${r.from_prefix}`] = { label: "", ...r, reader: `${res.status} ${(res.headers.get("location") ?? "").replace(origin, "")}` };
    }
  }
  const langs = [...new Set([mainLang, ...(setting("multilang") === "by_lang" ? (setting("site_languages") ?? []) : [])])];
  const prefix = (l) => (l === mainLang ? "" : `/${l}`);
  // Home per language, then each tag's and series' page (main language): which posts of that
  // language they list, in order. Links to translations are theme chrome, not the list.
  const known = (lang) => new Set(posts.filter((p) => p.lang === lang).map((p) => postPath(p, mainLang)));
  const lists = [...langs.map((l) => [`${prefix(l)}/`, l])];
  for (const t of q("SELECT slug FROM tags ORDER BY id")) lists.push([`/tag/${t.slug}`, mainLang]);
  for (const s of q("SELECT slug FROM series ORDER BY id")) lists.push([`/series/${s.slug}`, mainLang]);
  for (const [l, lang] of lists) out[`list ${l}`] = { label: "", ...(await readList(url, l, origin, known(lang))) };
  const feeds = ["/sitemap.xml", ...langs.flatMap((l) => [`${prefix(l)}/feed.xml`, `${prefix(l)}/feed.json`])];
  for (const f of feeds) out[`feed ${f}`] = { label: "", ...(await readFeed(url, f, origin)) };
  return out;
}

/**
 * Every table of the database, `sqlite_master` read fresh (virtual and shadow tables too): its
 * row count and a hash of its rows, sorted, over its columns (`only[table]`: these instead, as an
 * older schema had them). Catches a table the snapshot does not read by row.
 */
export function tableDigests(state, only = {}) {
  const q = (sql) => d1Query(state, sql);
  const out = {};
  for (const { name } of q("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' AND name NOT LIKE '\\_cf\\_%' ESCAPE '\\' ORDER BY name")) {
    const columns = only[name] ?? q(`SELECT name FROM pragma_table_info('${name}')`).map((c) => c.name);
    const rows = q(`SELECT ${columns.map((c) => `"${c}"`).join(", ")} FROM "${name}"`).map((r) => JSON.stringify(r, (_, v) => (typeof v === "bigint" ? String(v) : v))).sort();
    out[name] = { rows: rows.length, sha256: sha256hex(rows.join("\n")), columns };
  }
  return out;
}

/** The tables whose digests differ, and those only one side has: "<table>: <rows> -> <rows>". */
export function tableDiff(before, after) {
  const lines = [];
  for (const name of [...new Set([...Object.keys(before), ...Object.keys(after)])].sort()) {
    const [a, b] = [before[name], after[name]];
    if (a?.sha256 !== b?.sha256) lines.push(`${name}: ${a ? a.rows : "(none)"} -> ${b ? b.rows : "(none)"} rows`);
  }
  return lines;
}

const show = (v) => (v === undefined ? "(none)" : typeof v === "string" ? v : JSON.stringify(v));

/**
 * The differences between two snapshots, one line each: "<object> (<label>): <field> <before> -> <after>",
 * or the object missing or new. Empty when the site came through whole. `added` names what a newer
 * version may add, with why: an object ("setting <key>") or a field of every object of a kind
 * ("comment edited_at"); anything else new is a difference.
 */
export function diff(before, after, added = {}) {
  const lines = [];
  for (const [key, a] of Object.entries(before)) {
    const b = after[key];
    const name = a.label ? `${key} (${a.label})` : key;
    if (b === undefined) {
      lines.push(`${name}: missing after`);
      continue;
    }
    for (const field of new Set([...Object.keys(a), ...Object.keys(b)])) {
      if (field === "label" || (!(field in a) && `${key.split(" ")[0]} ${field}` in added)) continue;
      if (JSON.stringify(a[field]) !== JSON.stringify(b[field])) lines.push(`${name}: ${field} ${show(a[field])} -> ${show(b[field])}`);
    }
  }
  for (const key of Object.keys(after)) if (!(key in before) && !(key in added)) lines.push(`${key}${after[key].label ? ` (${after[key].label})` : ""}: new after`);
  return lines;
}

/**
 * Where the release before had no packages (no "site packages" object), the lines saying one
 * appeared after: the object missing, with a field more, or set; or a package row. Empty when none did.
 */
export function packagesAppeared(before, after) {
  if ("site packages" in before) return [];
  const site = after["site packages"];
  const lines = [];
  // The newer schema always has the object, exactly empty: no field more, none set.
  const empty = { label: "", theme_package: null, plugin_packages: null };
  if (!site) lines.push("site packages: missing after");
  else if (JSON.stringify(Object.entries(site).sort()) !== JSON.stringify(Object.entries(empty).sort())) lines.push(`site packages: ${JSON.stringify(site)}`);
  for (const key of Object.keys(after)) if (key.startsWith("package ")) lines.push(`${key}: new after`);
  return lines;
}

/** A report for a person: what was compared and every difference. */
export function report(title, snap, lines) {
  const kinds = {};
  for (const k of Object.keys(snap)) kinds[k.split(" ")[0]] = (kinds[k.split(" ")[0]] ?? 0) + 1;
  const counted = Object.entries(kinds).map(([k, n]) => `${n} ${k}`).join(", ");
  return [`${title}: compared ${counted}; ${lines.length} difference(s)`, ...lines.map((l) => `  ${l}`)].join("\n");
}
