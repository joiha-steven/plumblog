//! The mock's tag and series lists: `GET /api/v1/tags[...]`, `POST /api/v1/tags` and `GET /api/v1/series`.

import posts from "../../fixtures/posts.json";
import seriesFixtures from "../../fixtures/series.json";
import { type SecTag, shaped } from "./mock-sections";
import { TAXON_SLUG, isSlug } from "../editor/slug";
import { type JsonBody, type Method, type Result, fail } from "./client";
import { type Post, type TagTop } from "./model.gen";

type Tag = SecTag;
type Body = JsonBody | undefined;

interface Shared {
  settle: () => Promise<void>;
  down: <T>() => Result<T> | undefined;
  tags: Tag[];
  store: Post[];
}

export function listCalls(params: URLSearchParams, { settle, down, tags, store }: Shared) {
  const mode = params.get("mock");
  const tagMode = params.get("tags");
  const tagsCall = async <T>(path: string, method: Method = "GET", body?: Body): Promise<Result<T>> => {
    await settle();
    const bad = down<T>();
    if (bad) return bad;
    const url = new URL(path, location.origin);
    if (url.pathname === "/api/v1/tags/top") {
      if (tagMode === "error") return fail("internal", 500);
      const used = tags
        .map((tg) => ({ ...shaped(tg), posts: store.filter((p) => p.kind === "post" && p.status === "published" && p.tags.includes(tg.id)).length, capped: false }))
        .filter((u) => u.posts > 0)
        .sort((a, b) => b.posts - a.posts || a.name.localeCompare(b.name) || a.id - b.id)
        .slice(0, 8);
      return { ok: true, value: { tags: used, more: tags.length > used.length } satisfies TagTop as T };
    }
    if (method === "POST") {
      // Like the server: any writer may add a tag; a slug in use is 409 on `slug`.
      const slug = typeof body?.["slug"] === "string" ? body["slug"] : "";
      const name = typeof body?.["name"] === "string" ? body["name"].trim() : "";
      if (!isSlug(slug, TAXON_SLUG)) return fail("input.invalid", 400, { field: "slug" });
      if (!name) return fail("input.invalid", 400, { field: "name" });
      if (tags.some((x) => x.slug === slug)) return fail("store.conflict", 409, { field: "slug" });
      const tg = { id: Math.max(0, ...tags.map((x) => x.id)) + 1, slug, name };
      tags.push(tg);
      return { ok: true, value: tg as T };
    }
    const one = /^\/api\/v1\/tags\/(\d+)$/.exec(url.pathname);
    if (one) {
      const tg = tags.find((x) => x.id === Number(one[1]));
      return tg ? { ok: true, value: shaped(tg) as T } : fail("store.not_found", 404);
    }
    // By display name, a page at a time. The server orders by a stored Vietnamese collation
    // key (crates/model/src/sort_key.rs); the browser's "vi" collation with numeric runs is
    // close enough for a mock. The cursor here is just an offset.
    const from = Number(atob(url.searchParams.get("cursor") ?? "MA"));
    const limit = Number(url.searchParams.get("limit") ?? 20);
    const counted = tags.map((tg) => ({ ...shaped(tg), posts: store.filter((p) => p.kind === "post" && p.status !== "trashed" && p.tags.includes(tg.id)).length }));
    // `?sort=posts`: most used first, then by name (the screens' sort keys; the real API gains it with them).
    const byName = (a: Tag, b: Tag) => a.name.localeCompare(b.name, "vi", { numeric: true }) || a.id - b.id;
    const sorted = url.searchParams.get("sort") === "posts" ? counted.sort((a, b) => b.posts - a.posts || byName(a, b)) : counted.sort(byName);
    const page = sorted.slice(from, from + limit);
    return { ok: true, value: { tags: page, next_cursor: sorted.length > from + limit ? btoa(String(from + limit)) : null } as T };
  };
  /** `/api/v1/series`, by slug like the server; `?mock=empty` has none. The cursor is the last slug, base64. */
  const seriesCall = async <T>(path: string): Promise<Result<T>> => {
    await settle();
    const bad = down<T>();
    if (bad) return bad;
    const url = new URL(path, location.origin);
    const after = url.searchParams.get("cursor");
    const limit = Number(url.searchParams.get("limit") ?? 20);
    const all = (mode === "empty" ? [] : seriesFixtures).slice().sort((a, b) => (a.slug < b.slug ? -1 : 1));
    const rest = after === null ? all : all.filter((x) => x.slug > atob(after));
    const page = rest.slice(0, limit);
    const last = page[page.length - 1];
    return { ok: true, value: { series: page, next_cursor: rest.length > limit && last ? btoa(last.slug) : null } as T };
  };
  return { tagsCall, seriesCall };
}
