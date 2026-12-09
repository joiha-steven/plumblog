/**
 * The mock's tag and series writes, series list, usage counts and redirects, in memory:
 * `PATCH|DELETE /api/v1/{tags,series}/{id}`, `GET .../{id}/usage`, `POST .../{id}/merge`,
 * `GET /api/v1/series`, `GET|PUT|DELETE /api/v1/redirects` (`replaces` included). A rename that
 * moves the address and a merge add a redirect, as the server does. `?redirects=0` starts with none; a redirect from
 * `/live-post` is refused as live, one that comes back to its start as a loop. Folder rules (`/x/*`) come as `folders`
 * on the first page, at most 50 (`redirect.limit_reached`). Tag reads stay in mock.ts.
 */

import seriesFixtures from "../../fixtures/series.json";
import { TAXON_SLUG, isSlug } from "../editor/slug";
import { type JsonBody, type Method, type Result, fail } from "./client";
import { type SecTag, setSection, shaped } from "./mock-sections";

type Body = JsonBody | undefined;
const DAY = 86_400_000;

type Tag = SecTag;
interface Series {
  id: number;
  slug: string;
  title: string;
  description: string;
}
interface Redirect {
  from: string;
  to: string;
  created_at: number;
}
/** The posts as far as this mock needs them. */
interface PostRef {
  kind: string;
  status: string;
  tags: number[];
  series_id: number | null;
}

export function taxonomyMock(params: URLSearchParams, tags: Tag[], posts: PostRef[]) {
  const mode = params.get("mock");
  const series: Series[] =
    mode === "empty"
      ? []
      : [
          ...(seriesFixtures as Series[]).map((x) => ({ ...x })),
          // `?tags=many` also adds series, two with names too long for a row.
          ...(params.get("tags") === "many"
            ? Array.from({ length: 9 }, (_, i) => ({ id: 50 + i, slug: `many-${i}`, title: i % 4 === 0 ? `M\u1ed9t lo\u1ea1t b\u00e0i c\u00f3 c\u00e1i t\u00ean r\u1ea5t d\u00e0i s\u1ed1 ${i} \u0111\u1ec3 th\u1eed ch\u1ed7 c\u1eaft ch\u1eef` : `Lo\u1ea1t ${i}`, description: "" }))
            : []),
        ];
  for (const [i, p] of posts.entries()) if (series.length && i % 4 === 0) p.series_id = series[i % series.length]?.id ?? null;
  const redirects: Redirect[] =
    mode === "empty" || params.get("redirects") === "0"
      ? []
      : [
          { from: "/2019/05/old-hanoi-post", to: "/a-slow-week-in-hanoi", created_at: Date.now() - 40 * DAY },
          { from: "/en/coffee-hoi-an", to: "/en/morning-coffee-in-hoi-an", created_at: Date.now() - 12 * DAY },
          { from: "/tag/food", to: "/tag/cooking", created_at: Date.now() - 3 * DAY },
          { from: "/category/*", to: "/tag/*", created_at: Date.now() - 2 * DAY },
          { from: "/blog/archive/a-very-long-imported-address-from-the-old-wordpress-site-that-nobody-remembers", to: "/archive", created_at: Date.now() - 90 * DAY },
        ];
  const addRedirect = (from: string, to: string): void => {
    for (const r of redirects) if (r.to === from) r.to = to;
    const i = redirects.findIndex((r) => r.from === to);
    if (i >= 0) redirects.splice(i, 1);
    const old = redirects.find((r) => r.from === from);
    if (old) Object.assign(old, { to, created_at: Date.now() });
    else redirects.push({ from, to, created_at: Date.now() });
  };

  return async <T>(method: Method, path: string, body: Body): Promise<Result<T> | undefined> => {
    const url = new URL(path, location.origin);
    const tx = /^\/api\/v1\/(tags|series)(?:\/(\d+)(?:\/(usage|merge))?)?$/.exec(url.pathname);
    const rd = url.pathname === "/api/v1/redirects";
    if (!tx && !rd) return undefined;
    // The tag list and creating a tag or series are mock.ts's (the editor's picker uses them).
    if (tx && ((tx[1] === "tags" && method === "GET" && !tx[3]) || (!tx[2] && method !== "GET"))) return undefined;
    if (mode === "loading") await new Promise(() => undefined);
    await new Promise((r) => setTimeout(r, 200));
    if (mode === "offline") return fail("network", 0);
    if (mode === "error") return fail("internal", 500);
    const b = (body ?? {}) as Record<string, unknown>;

    if (rd) {
      if (method === "GET") {
        const byFrom = (a: Redirect, c: Redirect): number => (a.from < c.from ? -1 : 1);
        const sorted = redirects.filter((r) => !r.from.endsWith("/*")).sort(byFrom);
        const folders = redirects.filter((r) => r.from.endsWith("/*")).sort(byFrom);
        const from = Number(url.searchParams.get("cursor") ?? 0);
        const limit = Number(url.searchParams.get("limit") ?? 50);
        const page = { redirects: sorted.slice(from, from + limit), next_cursor: sorted.length > from + limit ? String(from + limit) : null };
        return { ok: true, value: (from === 0 ? { ...page, folders } : page) as T };
      }
      if (params.get("role") === "writer") return fail("auth.forbidden", 403);
      if (method === "DELETE") {
        const i = redirects.findIndex((r) => r.from === url.searchParams.get("from"));
        if (i >= 0) redirects.splice(i, 1);
        return { ok: true, value: undefined as T };
      }
      const from = String(b.from ?? "");
      const to = String(b.to ?? "");
      if (!from.startsWith("/") || from.startsWith("//")) return fail("input.invalid", 400, { field: "from" });
      if (!to.startsWith("/") || to.startsWith("//")) return fail("input.invalid", 400, { field: "to" });
      if (/[?#]/.test(from)) return fail("redirect.from_invalid", 400, { field: "from" });
      if (from === "/live-post") return fail("redirect.from_live", 400, { field: "from" });
      const isNewFolder = from.endsWith("/*") && !redirects.some((r) => r.from === from || r.from === b.replaces);
      if (isNewFolder && redirects.filter((r) => r.from.endsWith("/*")).length >= 50) return fail("redirect.limit_reached", 409);
      // An edit names the row it replaces: the walk skips it and the swap is one write.
      // A trailing slash or another encoding is the same row, as on the server.
      const key = (p: string): string => {
        let d = p;
        try {
          d = decodeURI(p);
        } catch {
          // A stray % stays as typed.
        }
        return d.length > 1 ? d.replace(/\/$/, "") : d;
      };
      const old = typeof b.replaces === "string" ? key(b.replaces) : undefined;
      if (b.replaces !== undefined && (typeof b.replaces !== "string" || !b.replaces.startsWith("/"))) return fail("input.invalid", 400, { field: "replaces" });
      // A loop: the target already leads back here.
      let cur = to;
      for (let i = 0; i < 6; i++) {
        if (key(cur) === key(from)) return fail("redirect.loop", 400, { field: "to" });
        const next = redirects.find((r) => key(r.from) === key(cur) && key(r.from) !== old);
        if (!next) break;
        cur = next.to;
      }
      const i = old === undefined ? -1 : redirects.findIndex((r) => key(r.from) === old);
      if (i >= 0) redirects.splice(i, 1);
      addRedirect(from, to);
      return { ok: true, value: undefined as T };
    }

    const kind = tx?.[1] as "tags" | "series";
    const list: (Tag | Series)[] = kind === "tags" ? tags : series;
    const id = Number(tx?.[2]);
    const one = list.find((x) => x.id === id);
    const prefix = kind === "tags" ? "/tag/" : "/series/";
    const uses = (x: number): PostRef[] => posts.filter((p) => (kind === "tags" ? p.tags.includes(x) : p.series_id === x));
    if (method === "GET" && !tx?.[2]) {
      const counted = series.map((x) => ({ ...x, posts: uses(x.id).filter((p) => p.kind === "post" && p.status === "published").length }));
      const byTitle = (a: Series, c: Series) => a.title.localeCompare(c.title, "vi") || a.id - c.id;
      const sorted = url.searchParams.get("sort") === "posts" ? counted.sort((a, c) => c.posts - a.posts || byTitle(a, c)) : counted.sort(byTitle);
      const from = Number(url.searchParams.get("cursor") ?? 0);
      const limit = Number(url.searchParams.get("limit") ?? 20);
      return { ok: true, value: { series: sorted.slice(from, from + limit), next_cursor: sorted.length > from + limit ? String(from + limit) : null } as T };
    }
    if (!one) return fail("store.not_found", 404);
    // As the server and the sidebar count: posts (not pages) that are not in the trash.
    if (method === "GET" && tx?.[3] === "usage") return { ok: true, value: { posts: uses(id).filter((p) => p.kind === "post" && p.status !== "trashed").length } as T };
    if (method === "GET") return { ok: true, value: one as T };
    if (method === "PATCH") {
      const slug = typeof b.slug === "string" ? b.slug : one.slug;
      // Like the server: only a slug sent is checked, so an old one (`a--b`) can still be renamed.
      if (b.slug !== undefined && !isSlug(slug, TAXON_SLUG)) return fail("input.invalid", 400, { field: "slug" });
      if (list.some((x) => x.slug === slug && x.id !== id)) return fail("store.conflict", 409, { field: "slug" });
      const label = kind === "tags" ? b.name : b.title;
      if (label !== undefined && String(label).trim() === "") return fail("input.invalid", 400, { field: kind === "tags" ? "name" : "title" });
      if (slug !== one.slug) addRedirect(prefix + one.slug, prefix + slug);
      const bad = kind === "tags" && typeof b.section === "boolean" ? (params.get("role") === "writer" ? fail("auth.forbidden", 403) : setSection(tags, one as Tag, b.section)) : undefined;
      if (bad) return bad as Result<T>;
      Object.assign(one, { slug, ...(label === undefined ? {} : kind === "tags" ? { name: label } : { title: label }) });
      return { ok: true, value: structuredClone(kind === "tags" ? shaped(one as Tag) : one) as T };
    }
    if (method === "DELETE") {
      for (const p of uses(id)) {
        if (kind === "tags") p.tags = p.tags.filter((x) => x !== id);
        else p.series_id = null;
      }
      list.splice(list.indexOf(one), 1);
      return { ok: true, value: undefined as T };
    }
    if (method === "POST" && tx?.[3] === "merge") {
      const into = list.find((x) => x.id === Number(b.into));
      if (!into || into.id === id) return fail("input.invalid", 400, { field: "into" });
      for (const p of uses(id)) {
        if (kind === "tags") p.tags = [...new Set(p.tags.map((x) => (x === id ? into.id : x)))];
        else p.series_id = into.id;
      }
      list.splice(list.indexOf(one), 1);
      addRedirect(prefix + one.slug, prefix + into.slug);
      return { ok: true, value: structuredClone(into) as T };
    }
    return undefined;
  };
}
