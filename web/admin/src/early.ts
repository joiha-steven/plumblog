/**
 * GETs a screen needs, started at boot beside `me` instead of after the screen's chunk has
 * loaded (the account page's lists: Lighthouse mobile LCP). Each answer serves one read.
 */
import type { Api, Result } from "./api/client";
import type { Post } from "./api/model.gen";
import { lang } from "./i18n";

const started = new Map<string, Promise<Result<unknown>>>();

export function startEarly(api: Api, paths: readonly string[]): void {
  for (const p of paths) started.set(p, api.call("GET", p));
}

/** The early answer for `path` if one was started, else a new GET. */
export function getOnce<T>(api: Api, path: string): Promise<Result<T>> {
  const hit = started.get(path) as Promise<Result<T>> | undefined;
  started.delete(path);
  return hit ?? api.call<T>("GET", path);
}

/**
 * The editor's post, asked for beside `me` on an edit route (the post body is the editor's LCP).
 * Through `api.post`, so the mock answers it too; the editor reads it once with `postOnce`.
 */
export function startPost(api: Api, id: number): void {
  started.set(`post:${id}`, api.post(id));
}

/**
 * Drops every early post answer but `id`'s: the screen moved elsewhere, or `me` failed (a retry
 * must ask again, not reuse an answer from before), so no later open reads a boot-time copy.
 */
export function keepPost(id: number | undefined): void {
  for (const k of [...started.keys()]) if (k.startsWith("post:") && k !== `post:${id}`) started.delete(k);
}

/** The early answer for post `id` if one was started, else a new GET. */
export function postOnce(api: Api, id: number): Promise<Result<Post>> {
  const hit = started.get(`post:${id}`) as Promise<Result<Post>> | undefined;
  started.delete(`post:${id}`);
  return hit ?? api.post(id);
}

/** The server's reserved name for the active theme on the two read routes (never a real theme name). */
export const ACTIVE_THEME = "_active";

/** The installed theme or plugin list in the UI language (descriptions are translated); read by Appearance and Plugins. */
export const listPath = (kind: "themes" | "plugins"): string => `/api/v1/${kind}?lang=${encodeURIComponent(lang())}`;

/** The active theme's two GETs (declarations, stored values); Appearance reads them with `getOnce`. */
export function activeThemePaths(): string[] {
  const base = `/api/v1/themes/${ACTIVE_THEME}`;
  return [`${base}/declarations?lang=${encodeURIComponent(lang())}`, `${base}/options`];
}

/** Appearance's three GETs at boot: the alias needs no answer from the theme list, so all run in parallel. */
export function startThemes(api: Api): void {
  startEarly(api, [...activeThemePaths(), listPath("themes")]);
}
