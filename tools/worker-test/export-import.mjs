// The way back for tools/worker-test/export-walk.mjs's files: what an AI would do with an export folder and
// `blog guide import` (tags, series, media, posts, redirects, settings through the API). Comments, users and
// the log have no write route, so they stay in the export only (guides/export.md says so).
import { readFileSync, readdirSync } from "node:fs";
import { basename, join } from "node:path";

/** Front matter `key: value` lines and the body after the closing line. Values are YAML-quoted JSON strings or plain words. */
export function parsePost(text) {
  const end = text.indexOf("\n---\n\n", 4);
  const meta = {};
  for (const line of text.slice(4, end).split("\n")) {
    const at = line.indexOf(": ");
    const [key, raw] = [line.slice(0, at), line.slice(at + 2)];
    meta[key] = raw.startsWith('"') ? JSON.parse(raw) : raw.startsWith("[") ? raw.slice(1, -1).split(",").map((v) => v.trim()).filter(Boolean) : raw;
  }
  return { meta, markdown: text.slice(end + "\n---\n\n".length) };
}

/** The settings an owner sets by hand (guides/site.md); the rest of `settings` is derived or owner-session only. */
const SETTING_KEYS = ["site_title", "site_description", "site_footer", "site_per_page", "site_comments"];

/** `call(method, path, {body, query, raw})` -> {status, text, json}. Returns what could not be written back. */
export async function importSite({ call, dir }) {
  const exp = JSON.parse(readFileSync(join(dir, "export.json"), "utf8"));
  const left = [];
  const must = async (what, method, path, o) => {
    const r = await call(method, path, o);
    if (r.status >= 300) left.push(`${what}: ${r.status} ${r.text}`);
    return r.json;
  };
  const tagId = new Map();
  for (const t of exp.tags) tagId.set(t.slug, (await must(`tag ${t.slug}`, "POST", "/tags", { body: { slug: t.slug, name: t.name } }))?.id);
  const seriesId = new Map();
  for (const s of exp.series) seriesId.set(s.slug, (await must(`series ${s.slug}`, "POST", "/series", { body: { slug: s.slug, title: s.title, description: s.description } }))?.id);
  for (const k of SETTING_KEYS) if (k in exp.settings.settings) await must(`setting ${k}`, "PUT", `/settings/${k}`, { body: { value: exp.settings.settings[k] } });
  for (const m of exp.media) {
    const file = join(dir, "media", String(m.id), basename(m.src));
    let bytes;
    try {
      bytes = readFileSync(file);
    } catch {
      left.push(`media ${m.id}: no file in the export`); // it was listed as missing there
      continue;
    }
    await must(`media ${m.id}`, "POST", "/media", { raw: bytes, query: `?name=${encodeURIComponent(m.name ?? basename(m.src))}&mime=${m.mime}&width=${m.width}&height=${m.height}` });
  }
  for (const lang of readdirSync(join(dir, "posts"))) {
    for (const f of readdirSync(join(dir, "posts", lang))) {
      const { meta, markdown } = parsePost(readFileSync(join(dir, "posts", lang, f), "utf8"));
      const body = { lang: meta.lang, slug: meta.slug, title: meta.title, markdown, status: meta.status, tags: meta.tags.map((s) => tagId.get(s)) };
      if (meta.published_at) body.published_at = Date.parse(meta.published_at);
      if (meta.series) body.series_id = seriesId.get(meta.series);
      if (meta.excerpt) body.excerpt = meta.excerpt;
      await must(`post ${meta.slug}`, "POST", "/posts", { body });
    }
  }
  for (const r of [...exp.redirects, ...exp.folders]) await must(`redirect ${r.from}`, "PUT", "/redirects", { body: { from: r.from, to: r.to } });
  return left;
}
