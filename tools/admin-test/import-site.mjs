// The blog an import test sends to: the API's own rules for tags, posts and redirects, in memory
// (crates/worker/src/api/v1/{posts,taxonomy,redirects}.rs), and a place to break each request.
import { DAILY_ROWS } from "../../web/admin/src/import/plan.ts";

const no = (status, code, extra = {}) => ({ ok: false, error: { code, status, ...extra } });
const yes = (value) => ({ ok: true, value });
const key = (from) => from.replace(/\/+$/, "") || "/";
/** The other spelling of a post's or tag's path in the main language: `/en/x` is `/x`. */
const spellings = (path) => (/^\/[^/]+$|^\/tag\/[^/]+$/.test(path) ? [path, `/en${path}`] : [path]);

export function fakeSite({ clock, user = 1 }) {
  const site = {
    user,
    posts: [],
    tags: [],
    redirects: new Map(),
    folders: new Map(),
    /** Every request: `[method, path, body]`. */
    asked: [],
    /** Writes that changed something, as `what:key`. */
    made: [],
    /** `(n, method, path, body) => answer | "lost" | "hang" | undefined`, before the site sees it. */
    before: null,
    /** The same, once the site has done it: the answer is replaced. */
    after: null,
    facts: () => ({
      lang: "en",
      plan: "free",
      posts: site.posts.map(({ id, kind, slug, status, title, published_at }) => ({ id, kind, slug, status, title, published_at })),
      tags: site.tags.map((t) => ({ ...t })),
      redirects: Array.from(site.redirects, ([from, to]) => ({ from, to })),
      folders: Array.from(site.folders, ([from, to]) => ({ from, to })),
      webhooks: 0,
    }),
    add: (p) => {
      const post = { id: site.posts.length + 1, kind: "post", status: "published", title: "Mine", markdown: "", published_at: 1, author_id: site.user, version: 1, tags: [], ...p };
      site.posts.push(post);
      return post;
    },
  };
  const post = (b) => {
    for (const field of ["slug", "title", "markdown"]) if (typeof b[field] !== "string") return no(400, "input.invalid", { field });
    const twin = b.client_id && site.posts.find((p) => p.client_id === b.client_id && p.author_id === site.user);
    if (twin) return yes({ ...twin });
    if (b.slug.includes("/")) return no(400, "input.invalid", { field: "slug" });
    const now = clock.now();
    if (b.status === "draft" && b.published_at !== undefined) return no(400, "input.invalid", { field: "published_at" });
    if (b.status === "published" && b.published_at > now) return no(400, "post.published_in_future", { field: "published_at" });
    if (b.status === "scheduled" && !(b.published_at > now)) return no(400, "input.invalid", { field: "published_at" });
    if ((b.tags ?? []).some((t) => !site.tags.some((x) => x.id === t))) return no(400, "input.invalid", { field: "tags" });
    const other = site.posts.find((p) => p.slug === b.slug);
    if (other) return no(409, "store.conflict", { field: "slug", post_id: other.id });
    if (b.status === "published") for (const p of spellings(`/${encodeURIComponent(b.slug)}`)) site.redirects.delete(p);
    const made = site.add({ ...b, published_at: b.published_at ?? null });
    site.made.push(`post:${b.client_id}`);
    return yes({ ...made });
  };
  const handle = (method, path, b) => {
    const url = new URL(path, "http://x");
    if (url.pathname === "/api/v1/posts" && method === "POST") return post(b);
    const one = /^\/api\/v1\/posts\/(\d+)$/.exec(url.pathname);
    if (one && method === "GET") {
      const p = site.posts.find((x) => x.id === Number(one[1]));
      return p ? yes({ ...p }) : no(404, "post.not_found");
    }
    const term = /^\/api\/v1\/tags\/(\d+)$/.exec(url.pathname);
    if (term && method === "GET") {
      const found = site.tags.find((x) => x.id === Number(term[1]));
      return found ? yes({ ...found }) : no(404, "store.not_found");
    }
    if (url.pathname === "/api/v1/tags" && method === "GET") return yes({ tags: site.tags.map((t) => ({ ...t, posts: 0 })), next_cursor: null });
    if (url.pathname === "/api/v1/tags") {
      if (site.tags.some((t) => t.slug === b.slug)) return no(409, "store.conflict", { field: "slug" });
      const t = { id: 100 + site.made.length, slug: b.slug, name: b.name };
      site.tags.push(t);
      site.made.push(`tag:${b.slug}`);
      return yes({ ...t });
    }
    if (url.pathname === "/api/v1/redirects" && method === "GET") {
      const c = url.searchParams.get("cursor");
      const from = c ? Buffer.from(c, "base64url").toString() : "";
      const rows = Array.from(site.redirects, ([f, to]) => ({ from: f, to })).filter((r) => r.from > from).sort((x, y) => (x.from < y.from ? -1 : 1));
      const limit = Number(url.searchParams.get("limit") ?? 20);
      const page = rows.slice(0, limit);
      return yes({ redirects: page, next_cursor: rows.length > limit ? Buffer.from(page.at(-1).from).toString("base64url") : null, ...(!c && { folders: Array.from(site.folders, ([f, to]) => ({ from: f, to })) }) });
    }
    if (url.pathname === "/api/v1/redirects" && method === "PUT") {
      if (site.posts.some((p) => p.status === "published" && `/${encodeURIComponent(p.slug)}` === key(b.from))) return no(400, "redirect.from_live", { field: "from" });
      const rows = b.from.endsWith("/*") ? site.folders : site.redirects;
      const was = rows.get(key(b.from));
      // No loops: the target of a redirect leads nowhere else.
      for (const p of [...spellings(b.to), ...spellings(key(b.from)).slice(1)]) site.redirects.delete(p);
      (b.from.endsWith("/*") ? site.folders : site.redirects).set(key(b.from), b.to);
      if (was !== b.to) site.made.push(`redirect:${key(b.from)}`);
      return yes(undefined);
    }
    throw new Error(`the site knows no ${method} ${path}`);
  };
  const ask = async (method, path, body) => {
    const n = site.asked.push([method, path, body && structuredClone(body)]);
    const settle = (a) => (a === "lost" ? no(0, "network") : a === "hang" ? new Promise(() => undefined) : a);
    const early = site.before?.(n, method, path, body);
    if (early) return settle(early);
    const got = path === "/api/auth/me" ? yes({ id: site.user }) : handle(method, path, body);
    const late = await site.after?.(n, method, path, body, got);
    return late ? settle(late) : got;
  };
  site.api = { me: () => ask("GET", "/api/auth/me"), call: (method, path, body) => ask(method, path, body) };
  return site;
}

/** A clock that only `sleep` and the test move. */
export function fakeClock(at) {
  const clock = {
    at,
    slept: [],
    now: () => clock.at,
    sleep: async (ms, signal) => {
      if (signal?.aborted) return false;
      clock.slept.push(ms);
      clock.at += ms;
      return true;
    },
  };
  return clock;
}
export const FREE = DAILY_ROWS.free;
