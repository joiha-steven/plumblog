/**
 * GETs a screen needs, started at boot beside `me` instead of after the screen's chunk has
 * loaded (the account page's lists: Lighthouse mobile LCP). Each answer serves one read.
 */
import type { Api, Result } from "./api/client";
import type { Post } from "./api/model.gen";
import { lang } from "./i18n";

const started = new Map<string, Promise<Result<unknown>>>();
/** Set by the first in-app navigation: from then on nothing is started early. */
let closed = false;

export function startEarly(api: Api, paths: readonly string[]): void {
  if (closed) return;
  for (const p of paths) started.set(p, api.call("GET", p));
}

/**
 * The boot screen's early answers are for that screen only: the first in-app navigation drops the
 * ones not read yet, and any started later (`me` answering after it), as `earlyPost` is dropped.
 * Kept, a later open of that screen would show the state from page load (an update applied or
 * dismissed in another tab meanwhile).
 */
export function dropEarly(): void {
  closed = true;
  started.clear();
}

/** The early answer for `path` if one was started, else a new GET. */
export function getOnce<T>(api: Api, path: string): Promise<Result<T>> {
  const hit = started.get(path) as Promise<Result<T>> | undefined;
  started.delete(path);
  return hit ?? api.call<T>("GET", path);
}

/**
 * The editor's post, asked for at boot beside `me` on an edit route (the post body is the
 * editor's LCP), and by main.ts `editor` on every open, through `api.post` so the mock answers it
 * too. Read once by `postOnce`; main.ts drops it when `me` fails or the screen is not that post's
 * editor, so a Try again or a later open asks again.
 */
export const earlyPost: { at?: [number, Promise<Result<Post>>] } = {};

/** The answer main.ts asked for (`earlyPost`), once; else a new GET. Shared by main.ts, frame.ts and index.ts, so all three read it the same way. */
export function postOnce(api: Api, id: number): Promise<Result<Post>> {
  const at = earlyPost.at;
  delete earlyPost.at;
  return at?.[0] === id ? at[1] : api.post(id);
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

/** The redirect list's first page: boot starts it when the admin opens on Redirects (getOnce). */
export const REDIRECTS_FIRST = "/api/v1/redirects?limit=50";
/** A tag or series list's first page, started at boot the same way. */
export const taxaFirst = (kind: "tags" | "series"): string => `/api/v1/${kind}?limit=50`;

/**
 * The active theme's type for the editor: the Worker's /admin/editor-type.css (variables and font
 * rules rebuilt from checked values) as a stylesheet after the admin's own, whose defaults it
 * replaces. Started at the route (main.ts) and awaited by the frame, so it runs beside the post
 * and adds no wait of its own. A new link at every open, its URL new too: a theme switch shows the
 * next time the editor opens, and in-app navigation needs no page load. A failure, or no answer in
 * 3 s, takes the link away again (a late sheet would move the text under the cursor) and leaves the
 * editor in the admin's own type, or in the last theme's, with a line in the console.
 */
let typeLoad: Promise<void> | undefined;
let atBoot = false;
let opens = 0;

/** `boot`: started before the route runs (a page load on an edit route); the route's own start then is that one. */
export function startEditorType(boot = false): void {
  if (!boot && atBoot) {
    atBoot = false;
    return;
  }
  atBoot = boot;
  const old = document.querySelector("link[data-editor-type]");
  const link = document.createElement("link");
  link.rel = "stylesheet";
  link.setAttribute("data-editor-type", "");
  link.href = `/admin/editor-type.css?${Date.now()}-${++opens}`;
  typeLoad = new Promise<void>((done) => {
    let over = false;
    const fail = (why: string): void => {
      over = true;
      link.remove();
      console.error(`editor: the theme's type did not load (${why}); the editor keeps the admin's own`);
      done();
    };
    link.onload = () => (over || old?.remove(), (over = true), done());
    link.onerror = () => fail(`${link.href} failed, see the network log`);
    setTimeout(() => over || fail("no answer in 3 s"), 3000);
    document.head.append(link);
  });
}

export const editorTypeReady = (): Promise<void> => {
  if (!typeLoad) startEditorType();
  return typeLoad as Promise<void>;
};
