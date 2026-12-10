// The steps of guides/export.md, done the way an AI reading that guide would: page every list, write
// one Markdown file per post, the media originals and export.json. tools/worker-test/export-guide.test.mjs
// runs it against a real Worker, so a step the guide names that the API cannot answer fails there.
import { mkdirSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";

/** Every page of `path` (`key` holds the rows), following `next_cursor` until it is null; also the first page. */
async function paged(get, path, key, limit) {
  const rows = [];
  let first = null;
  for (let cursor = null, i = 0; i < 1000; i++) {
    const q = `limit=${limit}${cursor ? `&cursor=${encodeURIComponent(cursor)}` : ""}`;
    const r = await get(`${path}?${q}`);
    if (r.status !== 200) throw new Error(`GET ${path}: ${r.status} ${r.text}`);
    first ??= r.json;
    rows.push(...r.json[key]);
    cursor = r.json.next_cursor;
    if (cursor === null) return { rows, first };
  }
  throw new Error(`${path}: more than 1000 pages`);
}

const yaml = (v) => JSON.stringify(v); // a JSON string is a valid YAML scalar
const iso = (ms) => new Date(ms).toISOString();

/** Front matter then the Markdown body unchanged (step 7). */
export function postFile(post, tagSlug, seriesSlug) {
  const lines = ["---", `id: ${post.id}`, `title: ${yaml(post.title)}`, `lang: ${post.lang}`, `slug: ${post.slug}`, `status: ${post.status}`];
  if (post.published_at !== null) lines.push(`published_at: ${iso(post.published_at)}`);
  lines.push(`tags: [${post.tags.map((id) => tagSlug.get(id)).join(", ")}]`);
  if (post.series_id !== null) lines.push(`series: ${seriesSlug.get(post.series_id)}`);
  lines.push(`translation_group: ${post.translation_group}`);
  if (post.excerpt) lines.push(`excerpt: ${yaml(post.excerpt)}`);
  lines.push("---", "", "");
  return lines.join("\n") + post.markdown;
}

/**
 * `get(path)` -> {status, bytes, text, json} for an API path under /api/v1 with the right token.
 * Returns what step 9 asks for: the counts and everything left out.
 */
export async function exportSite({ get, dir, limit = 100, withTrash = false }) {
  const posts = await paged(get, "/posts", "posts", limit); // step 1
  const tags = await paged(get, "/tags", "tags", limit); // step 2
  const series = await paged(get, "/series", "series", limit);
  const redirects = await paged(get, "/redirects", "redirects", limit);
  const media = await paged(get, "/media", "media", limit); // step 3
  const settings = (await get("/settings")).json; // step 4
  const options = (await get("/themes/spring/options")).json;
  const plugins = (await get("/plugins")).json;
  const comments = await paged(get, "/comments", "comments", limit); // step 5
  const users = await paged(get, "/users", "users", limit); // step 6
  const log = await paged(get, "/log", "entries", limit);

  const tagSlug = new Map(tags.rows.map((t) => [t.id, t.slug]));
  const seriesSlug = new Map(series.rows.map((s) => [s.id, s.slug]));
  const report = { posts_seen: posts.rows.length, posts_written: 0, skipped: [], media_written: 0, media_missing: [] };
  const put = (rel, data) => {
    const file = join(dir, rel);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, data);
  };
  for (const row of posts.rows) {
    if (row.status === "trashed" && !withTrash) {
      report.skipped.push({ id: row.id, why: "trashed" });
      continue;
    }
    const full = (await get(`/posts/${row.id}`)).json;
    put(`posts/${full.lang}/${full.slug}.md`, postFile(full, tagSlug, seriesSlug));
    report.posts_written++;
  }
  for (const m of media.rows) {
    const r = await get(`/media/${m.id}/original`);
    if (r.status === 404) {
      report.media_missing.push(m.id); // a missing stored file is listed, never a reason to stop
      continue;
    }
    if (r.status !== 200) throw new Error(`media ${m.id}: ${r.status}`);
    put(`media/${m.id}/${basename(m.src)}`, r.bytes);
    report.media_written++;
  }
  put(
    "export.json",
    JSON.stringify({ exported_at: iso(Date.now()), tags: tags.rows, series: series.rows, redirects: redirects.rows, folders: redirects.first.folders, media: media.rows, comments: comments.rows, users: users.rows, log: log.rows, settings, options, plugins, report }, null, 2),
  );
  return report;
}
