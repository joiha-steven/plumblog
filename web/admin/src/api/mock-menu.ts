/**
 * The mock's main menu as `site_menu` stores it (#449, Appearance): `?menu=items` seeds a page,
 * two tags and a link, `?menu=items-full` eight items; a save over eight items is 400 as the
 * Worker answers (each item is checked there), `?menu=fail` makes it 500. The menu's reads
 * (one post by id, the published pages) and a post's trash and restore are answered here too.
 */

import { type JsonBody, type Result, fail } from "./client";
import type { Post, PostRead } from "./model.gen";

/** Seeds `site_menu` once per page load for `?menu=items` and `items-full`. */
export function seedMenu(settings: Record<string, unknown>, params: URLSearchParams): void {
  const mode = params.get("menu");
  if (settings["site_menu"] !== undefined || !mode?.startsWith("items")) return;
  const link = { label: "GitHub", url: "https://github.com/plumblog" };
  settings["site_menu"] = mode === "items-full" ? [{ page: 4 }, { tag: 1 }, { tag: 4 }, { tag: 6 }, { page: 32 }, link, { label: "Newsletter", url: "/newsletter" }, { label: "Mail", url: "mailto:me@example.com" }] : [{ page: 4 }, { tag: 1 }, { tag: 4 }, link];
}

/** The Worker's rule for a `site_menu` or `site_footer_menu` write, roughly: at most eight items. */
export function menuRefused<T>(body: JsonBody | undefined, params: URLSearchParams): Result<T> | undefined {
  const v = (body as Record<string, unknown> | undefined)?.["value"];
  if (!Array.isArray(v) || v.length > 8) return fail("input.invalid", 400, { field: "value" });
  return params.get("menu") === "fail" ? fail("internal", 500) : undefined;
}

/** `GET /api/v1/posts/{id}` and the page list the menu reads; undefined for any other call. */
function menuReads<T>(method: string, path: string, store: Post[], read: (p: Post) => PostRead): Result<T> | undefined {
  if (method !== "GET") return undefined;
  const one = /^\/api\/v1\/posts\/(\d+)$/.exec(path);
  if (one) {
    const p = store.find((x) => x.id === Number(one[1]));
    return p ? { ok: true, value: read(p) as T } : fail("post.not_found", 404);
  }
  if (!path.startsWith("/api/v1/posts?")) return undefined;
  const q = new URLSearchParams(path.split("?")[1]);
  const rows = store.filter((x) => (!q.get("kind") || x.kind === q.get("kind")) && (!q.get("status") || x.status === q.get("status")));
  return { ok: true, value: { posts: rows.map((x) => ({ id: x.id, title: x.title, status: x.status, kind: x.kind })), next_cursor: null } as T };
}

/**
 * The post calls `mockApi` answers from its store besides the editor's: the menu's reads, and
 * `POST /api/v1/posts/{id}/trash|restore`. A function to run once the caller has waited and
 * checked for offline, so nothing changes on a failed call; undefined for any other call.
 */
export function postCall<T>(method: string, path: string, store: Post[], read: (p: Post) => PostRead, full: (p: Post) => Post): (() => Result<T>) | undefined {
  const reads = menuReads<T>(method, path, store, read);
  if (reads) return () => reads;
  const m = /^\/api\/v1\/posts\/(\d+)\/(trash|restore)$/.exec(path);
  if (method !== "POST" || !m) return undefined;
  return () => {
    const p = store.find((x) => x.id === Number(m[1]));
    if (!p) return fail("post.not_found", 404);
    if (m[2] === "trash") {
      p.trashed_from = p.status === "trashed" ? p.trashed_from : p.status;
      p.status = "trashed";
    } else p.status = p.trashed_from ?? "draft";
    p.version += 1;
    p.updated_at = Date.now();
    return { ok: true, value: full(p) as T };
  };
}
