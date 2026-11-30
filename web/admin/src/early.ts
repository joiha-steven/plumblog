/**
 * GETs a screen needs, started at boot beside `me` instead of after the screen's chunk has
 * loaded (the account page's lists: Lighthouse mobile LCP). Each answer serves one read.
 */
import type { Api, Result } from "./api/client";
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

/** The server's reserved name for the active theme on the two read routes (never a real theme name). */
export const ACTIVE_THEME = "_active";

/** The active theme's two GETs (declarations, stored values); Appearance reads them with `getOnce`. */
export function activeThemePaths(): string[] {
  const base = `/api/v1/themes/${ACTIVE_THEME}`;
  return [`${base}/declarations?lang=${encodeURIComponent(lang())}`, `${base}/options`];
}

/** The active theme's options, started at boot: asking by the alias needs no answer from the theme list. */
export function startThemes(api: Api): void {
  startEarly(api, activeThemePaths());
}

/** The redirect list's first page: boot starts it when the admin opens on Redirects (getOnce). */
export const REDIRECTS_FIRST = "/api/v1/redirects?limit=50";
/** A tag or series list's first page, started at boot the same way. */
export const taxaFirst = (kind: "tags" | "series"): string => `/api/v1/${kind}?limit=50`;
