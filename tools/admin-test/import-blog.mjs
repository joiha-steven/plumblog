// Writes small exports for the plan, run and worker tests, and a stand-in for the converter that
// passes the body on and lists its links, as the real one's types promise.
import { C } from "./import-help.mjs";

export const PAST = "2020-01-31 09:05:00";
export const AHEAD = "2030-01-31 09:05:00";
export const at = (s) => Date.parse(`${s.replace(" ", "T")}Z`);
export const OLD = "https://old.example";

export const post = (id, o = {}) => {
  const p = { type: "post", status: "publish", title: `T${id}`, slug: `s${id}`, date: PAST, body: `b${id}`, link: `${OLD}/s${id}/`, password: "", terms: [], extra: "", excerpt: "", ...o };
  const terms = p.terms.map(([domain, slug, name]) => `<category domain="${domain}" nicename="${encodeURIComponent(slug)}">${C(name ?? slug)}</category>`).join("");
  return (
    `<item><title>${C(p.title)}</title><link>${p.link.replaceAll("&", "&amp;")}</link><dc:creator>mira</dc:creator><content:encoded>${C(p.body)}</content:encoded>` +
    `<excerpt:encoded>${C(p.excerpt)}</excerpt:encoded><wp:post_id>${id}</wp:post_id><wp:post_date_gmt>${p.date}</wp:post_date_gmt><wp:post_name>${C(p.slug)}</wp:post_name>` +
    `<wp:status>${p.status}</wp:status><wp:post_type>${p.type}</wp:post_type><wp:post_password>${p.password}</wp:post_password>${terms}${p.extra}</item>\n`
  );
};
export const category = (id, slug, name = slug, parent = "", about = "") =>
  `<wp:category><wp:term_id>${id}</wp:term_id><wp:category_nicename>${encodeURIComponent(slug)}</wp:category_nicename><wp:category_parent>${parent}</wp:category_parent><wp:cat_name>${C(name)}</wp:cat_name><wp:category_description>${about}</wp:category_description></wp:category>`;
export const tag = (id, slug, name = slug) => `<wp:tag><wp:term_id>${id}</wp:term_id><wp:tag_slug>${slug}</wp:tag_slug><wp:tag_name>${C(name)}</wp:tag_name></wp:tag>`;
const NS = ["excerpt", "content", "dc", "wp"].map((n) => `xmlns:${n}="http://x.test/${n}/"`).join(" ");
export const blog = (items, { head = "", url = OLD, site = url, link = url } = {}) =>
  `<?xml version="1.0"?>\n<rss ${NS}><channel><title>T</title><link>${link}</link><wp:wxr_version>1.2</wp:wxr_version><wp:base_site_url>${site}</wp:base_site_url><wp:base_blog_url>${url}</wp:base_blog_url>${head}\n${items.join("")}</channel></rss>`;

export const convert = (body) => ({ markdown: body, issues: [], pictures: [], links: Array.from(body.matchAll(/\]\((http[^)]+)\)/g), (m) => m[1]) });
