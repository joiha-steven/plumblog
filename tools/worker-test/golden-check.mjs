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
// Settings a site owner sets; rows migrations add are not the owner's data.
const OWNER_SETTINGS = ["site_id", "origin", "turnstile_site_key", "site_title", "site_lang", "site_languages", "multilang"];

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

/** The local R2 objects under `media/`: [{ key, size, path }], path the file of its bytes (or null). */
function r2Objects(state) {
  const file = r2File(state);
  if (file === null) return [];
  const db = new DatabaseSync(file);
  let rows;
  try {
    rows = db.prepare("SELECT key, blob_id, size FROM _mf_objects WHERE key LIKE 'media/%' ORDER BY key").all();
  } finally {
    db.close();
  }
  const blobs = filesByName(join(state, "v3/r2"));
  return rows.map((r) => ({ key: r.key, size: Number(r.size), path: blobs.get(r.blob_id) ?? null }));
}

/** The local R2 objects under `media/`: key -> { size, sha256 } of the stored bytes. */
export function r2Media(state) {
  const out = {};
  for (const o of r2Objects(state)) out[o.key] = { size: o.size, sha256: o.path ? sha256hex(readFileSync(o.path)) : "(blob missing)" };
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
 * language links, comments shown.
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
  return { reader_status: 200, article_text_sha256: text, images, alternates, comments_shown: comments };
}

/** The first `<tag>` text in an XML fragment, or its `href` for an Atom link. */
const xmlField = (xml, tag) => new RegExp(`<${tag}\\b[^>]*>([\\s\\S]*?)</${tag}>`).exec(xml)?.[1] ?? "";

/** A feed's items as { url, title, content }: RSS, Atom or JSON Feed. */
function feedItems(path, text) {
  if (path.endsWith(".json")) return JSON.parse(text).items.map((i) => ({ url: i.url, title: i.title ?? "", content: i.content_html ?? i.content_text ?? "" }));
  if (text.includes("<entry")) {
    return [...text.matchAll(/<entry>([\s\S]*?)<\/entry>/g)].map(([, e]) => ({
      url: (/<link\b[^>]*?href="([^"]+)"/.exec(e)?.[1] ?? "").replaceAll("&amp;", "&"), title: xmlField(e, "title"), content: xmlField(e, "content") || xmlField(e, "summary"),
    }));
  }
  return [...text.matchAll(/<item>([\s\S]*?)<\/item>/g)].map(([, i]) => ({ url: xmlField(i, "link"), title: xmlField(i, "title"), content: xmlField(i, "content:encoded") || xmlField(i, "description") }));
}

/**
 * A feed's item links in order, and per item its title and a hash of its content (as
 * `item <url>` fields, so a report names the post); a sitemap's <loc>s. Relative to the site.
 */
async function readFeed(url, path, origin) {
  const res = await fetch(url + path);
  const text = await res.text();
  if (res.status !== 200) return { reader_status: res.status };
  const local = (u) => u.replaceAll(origin, "");
  if (path.includes("sitemap")) return { reader_status: 200, links: [...text.matchAll(/<loc>([^<]+)<\/loc>/g)].map((m) => local(m[1])) };
  const items = feedItems(path, text);
  const fields = Object.fromEntries(items.map((i) => [`item ${local(i.url)}`, `${i.title} | ${sha256hex(local(i.content))}`]));
  return { reader_status: 200, links: items.map((i) => local(i.url)), ...fields };
}

/**
 * A snapshot of the site a Worker at `url` serves from `state`: { "<object>": { label, ...fields } }.
 * Absolute links are made relative to the stored `origin` setting, so a site read back on another
 * host compares equal; the origin itself is compared by shape.
 */
export async function snapshot({ state, url }) {
  const q = (sql) => d1Query(state, sql);
  const setting = Object.fromEntries(q(`SELECT key, value_json FROM settings WHERE key IN (${OWNER_SETTINGS.map((k) => `'${k}'`).join(",")})`).map((r) => [r.key, JSON.parse(r.value_json)]));
  const origin = setting.origin ?? url;
  const mainLang = setting.site_lang ?? "en";
  const out = {};
  for (const k of OWNER_SETTINGS) out[`setting ${k}`] = { label: "", value: setting[k] ?? null };
  // Each run serves the site on its own local port: the row must exist and be an origin.
  const o = setting.origin;
  out["setting origin"].value = typeof o === "string" && /^https?:\/\/[^/]+$/.test(o) ? "(an http(s) origin)" : (o ?? null);

  for (const u of q("SELECT id, login, slug, display_name, role, password_hash, disabled_at FROM users ORDER BY id")) {
    out[`user ${u.id}`] = { label: u.login, login: u.login, slug: u.slug, display_name: u.display_name, role: u.role, password_hash_sha256: u.password_hash ? sha256hex(u.password_hash) : null, disabled: u.disabled_at !== null };
  }
  // R2 keys an item's commit queued for deletion (migration 0029).
  const trash = q("SELECT key, media_id FROM media_trash ORDER BY key");
  for (const m of q("SELECT id, r2_key, mime, bytes, width, height, alt, variants_json, uploaded_by, sha256, kind, stripped, clean_run FROM media ORDER BY id")) {
    const variants = JSON.parse(m.variants_json).map((v) => `${v.key} ${v.mime} ${v.width}x${v.height} ${v.bytes}`).sort();
    const { id, variants_json: _, ...row } = m;
    out[`media ${id}`] = { label: m.r2_key, ...row, variants, trash_keys: trash.filter((t) => t.media_id === id).map((t) => t.key) };
  }
  for (const [key, o] of Object.entries(r2Media(state))) out[`r2 ${key}`] = { label: "", ...o };

  const posts = q(`SELECT id, kind, translation_group, lang, slug, status, trashed_from, published_at, author_id, title, markdown, html, toc_json, excerpt,
    pinned, comments_enabled, cover_media_id, series_id, series_position FROM posts ORDER BY id`);
  const tags = q("SELECT pt.post_id, t.slug FROM post_tags pt JOIN tags t ON t.id = pt.tag_id ORDER BY t.slug");
  for (const p of posts) {
    const path = postPath(p, mainLang);
    const group = posts.filter((g) => g.translation_group === p.translation_group).map((g) => `${g.lang}:${g.id}`).sort();
    const { html: _, images = {}, ...page } = await readPage(url, path, origin);
    const { id: _id, translation_group: _g, markdown, html, toc_json, ...row } = p;
    out[`post ${p.id}`] = {
      label: path, ...row, markdown_sha256: sha256hex(markdown), html_sha256: sha256hex(html), toc_sha256: sha256hex(toc_json), translations: group,
      tags: tags.filter((t) => t.post_id === p.id).map((t) => t.slug), url: path, ...page,
      // One field per image, so a report names the image: "image /media/1/x.jpg <sha256> -> <sha256>".
      ...Object.fromEntries(Object.entries(images).map(([src, sha]) => [`image ${src}`, sha])),
    };
  }
  for (const c of q("SELECT id, post_id, parent_id, author_name, body, body_html, status, created_at FROM comments ORDER BY id")) {
    const { id, body, body_html, ...row } = c;
    out[`comment ${id}`] = { label: c.author_name, ...row, body_sha256: sha256hex(body), body_html_sha256: body_html === null ? null : sha256hex(body_html) };
  }
  for (const r of q("SELECT from_path, to_path FROM redirects ORDER BY from_path")) {
    // Stored with the language (/vi/old); readers of the main language open it without (/old).
    const paths = [r.from_path];
    if (r.from_path.startsWith(`/${mainLang}/`)) paths.push(r.from_path.slice(mainLang.length + 1));
    const reader = {};
    for (const path of paths) {
      const res = await fetch(url + path, { redirect: "manual" });
      await res.arrayBuffer();
      reader[path] = `${res.status} ${(res.headers.get("location") ?? "").replace(origin, "")}`;
    }
    out[`redirect ${r.from_path}`] = { label: "", to: r.to_path, reader };
  }
  const langs = [...new Set([mainLang, ...(setting.multilang === "by_lang" ? (setting.site_languages ?? []) : [])])];
  const feeds = ["/sitemap.xml", ...langs.flatMap((l) => (l === mainLang ? ["/feed.xml", "/feed.json"] : [`/${l}/feed.xml`, `/${l}/feed.json`]))];
  for (const f of feeds) out[`feed ${f}`] = { label: "", ...(await readFeed(url, f, origin)) };
  return out;
}

const show = (v) => (v === undefined ? "(none)" : typeof v === "string" ? v : JSON.stringify(v));

/**
 * The differences between two snapshots, one line each: "<object> (<label>): <field> <before> -> <after>",
 * or the object missing or new. Empty when the site came through whole.
 */
export function diff(before, after) {
  const lines = [];
  for (const [key, a] of Object.entries(before)) {
    const b = after[key];
    const name = a.label ? `${key} (${a.label})` : key;
    if (b === undefined) {
      lines.push(`${name}: missing after`);
      continue;
    }
    for (const field of new Set([...Object.keys(a), ...Object.keys(b)])) {
      if (field === "label") continue;
      if (JSON.stringify(a[field]) !== JSON.stringify(b[field])) lines.push(`${name}: ${field} ${show(a[field])} -> ${show(b[field])}`);
    }
  }
  for (const key of Object.keys(after)) if (!(key in before)) lines.push(`${key}${after[key].label ? ` (${after[key].label})` : ""}: new after`);
  return lines;
}

/** A report for a person: what was compared and every difference. */
export function report(title, snap, lines) {
  const kinds = {};
  for (const k of Object.keys(snap)) kinds[k.split(" ")[0]] = (kinds[k.split(" ")[0]] ?? 0) + 1;
  const counted = Object.entries(kinds).map(([k, n]) => `${n} ${k}`).join(", ");
  return [`${title}: compared ${counted}; ${lines.length} difference(s)`, ...lines.map((l) => `  ${l}`)].join("\n");
}
