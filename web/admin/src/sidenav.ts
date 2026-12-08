/**
 * The sidebar's posts sub-items (status counts), and the data behind them, shared with the
 * posts list's filter row. A bounded server read (each count stops at `cap`; docs/ARCHITECTURE.md,
 * Admin and editor), kept for the page's life and fetched again after a change to posts or tags
 * (`watch`), never per screen.
 */

import type { Api, ApiError, Result } from "./api/client";
import type { PostCounts, PostStatus, TagUse } from "./api/model.gen";
import { h } from "./dom";
import { icon } from "./icons";
import { lang, t } from "./i18n";
import { HREF, type Screen } from "./router";

/** Where the sidebar shows labels, sub-items and tags; below it is the icon rail. */
const WIDE = "(min-width: 1100px)";

export const SUB_STATUSES = ["draft", "scheduled", "published", "trashed"] as const satisfies readonly PostStatus[];

/** A tag as `/api/v1/tags` answers it. */
export type Tag = Pick<TagUse, "id" | "slug" | "name">;

interface State {
  counts?: PostCounts | undefined;
  countsErr?: ApiError | undefined;
}

let api: Api | undefined;
let state: State = {};
const loading = { counts: false };
/** What is held is out of date: asked again, shown until the answer replaces it (no flash of blanks). */
const stale = { counts: false };
/** Filter rows on screen that show counts (below 1100 px nothing else does). */
const countViews = new Set<() => boolean>();
/** Redraws of whatever shows the data now (the sidebar, the filter row). */
const views = new Set<() => void>();
let refetch: ReturnType<typeof setTimeout> | undefined;

/** "12", or "1,000+" at the cap: the number is a lower bound there. */
export function countText(n: number, capped: boolean): string {
  const s = new Intl.NumberFormat(lang()).format(n);
  return capped ? t("admin.nav.at_least", { n: s }) : s;
}

export const countOf = (c: PostCounts, s: PostStatus): string => countText(c[s], c[s] >= c.cap);

/** Posts that are not in the trash: the top "Posts" item. */
export function liveCount(c: PostCounts): string {
  const n = c.draft + c.scheduled + c.published;
  return countText(n, c.draft >= c.cap || c.scheduled >= c.cap || c.published >= c.cap);
}

/** The counts from a posts page the list already asked for: no second request. */
export function takeCounts(c: PostCounts | null | undefined): void {
  if (!c) return;
  state = { ...state, counts: c, countsErr: undefined };
  redraw();
}

/** The list's own page failed, so no counts came with it: whoever waits on them stops waiting. */
export function missCounts(e: ApiError): void {
  if (state.counts) return;
  state = { ...state, countsErr: e };
  redraw();
}

export const currentCounts = (): PostCounts | undefined => state.counts;
/** The counts have arrived or failed: nothing more will change their width. */
export const countsSettled = (): boolean => !!state.counts || !!state.countsErr;

/** Redraws `fn` on new data until `alive` says its element left the page. */
export function onNavData(fn: () => void, alive: () => boolean, showsCounts = false): void {
  if (showsCounts) countViews.add(alive);
  const run = (): void => {
    if (!alive()) views.delete(run);
    else fn();
  };
  views.add(run);
}

function redraw(): void {
  for (const v of [...views]) v();
}

/** The list's filter changed in place (no route change): the sidebar marks the new item. */
export const syncNav = redraw;

const wide = (): boolean => typeof matchMedia === "function" && matchMedia(WIDE).matches;

/** Asks for what is missing: the counts, wherever a sidebar or filter row shows them. */
function ensure(): void {
  if (!api) return;
  const a = api;
  for (const alive of [...countViews]) if (!alive()) countViews.delete(alive);
  const needCounts = wide() || countViews.size > 0;
  if (needCounts && (stale.counts || (!state.counts && !state.countsErr)) && !loading.counts) {
    loading.counts = true;
    stale.counts = false;
    void a.posts({ kind: "post", limit: 1 }).then((r) => {
      loading.counts = false;
      if (r.ok && r.value.counts) state = { ...state, counts: r.value.counts, countsErr: undefined };
      else if (!r.ok) {
        console.error(`admin sidebar: post counts failed: ${r.error.code} (${r.error.status})`);
        state = { ...state, countsErr: r.error };
      }
      redraw();
      // A change landed while this was out: its answer may predate it, so ask again.
      if (stale.counts) ensure();
    }).catch((e: unknown) => {
      // Not left "loading" for good: the next change asks again, and the strip shows the failure.
      console.error("admin sidebar: post counts failed", e);
      loading.counts = false;
      state = { ...state, countsErr: { code: "network", status: 0 } };
      redraw();
    });
  }
}

/** Drops what is held and asks again shortly, once for a burst of changes. */
export function refreshNav(): void {
  clearTimeout(refetch);
  refetch = setTimeout(() => {
    stale.counts = true;
    ensure();
  }, 400);
}

/**
 * `api` whose writes to posts and tags refresh the counts: a create, publish, unpublish, trash,
 * restore or delete, or a change of a post's tags. Autosave (a PATCH of text alone) does not.
 */
export function watch(a: Api): Api {
  api = a;
  const after = <T>(p: Promise<Result<T>>, changes: boolean): Promise<Result<T>> =>
    changes
      ? p.then((r) => {
          if (r.ok) refreshNav();
          return r;
        })
      : p;
  const touches = (body: unknown): boolean => typeof body === "object" && body !== null && ("status" in body || "tags" in body);
  const watched: Api = {
    ...a,
    createPost: (input) => after(a.createPost(input), true),
    updatePost: (id, input) => after(a.updatePost(id, input), touches(input)),
    // Every argument passes through: dropping `once` or `headers` once sent the update probe without its version override.
    call: <T>(method: Parameters<Api["call"]>[0], path: string, body?: Parameters<Api["call"]>[2], once?: boolean, headers?: Record<string, string>) =>
      after(a.call<T>(method, path, body, once, headers), method !== "GET" && (/^\/api\/v1\/tags(\/|$)/.test(path) || (/^\/api\/v1\/posts\/\d+(\/(trash|restore))?$/.test(path) && (method !== "PATCH" || touches(body))))),
  };
  if (typeof matchMedia === "function") matchMedia(WIDE).addEventListener("change", () => ensure());
  addEventListener("online", () => {
    if (state.countsErr) refreshNav();
  });
  return watched;
}

/** The posts list's filter, read from the address. */
export function navFilter(search = location.search): { status: string | null; tag: number | null; series: number | null } {
  const q = new URLSearchParams(search);
  const id = (k: string): number | null => {
    const n = Number(q.get(k));
    return Number.isInteger(n) && n > 0 ? n : null;
  };
  return { status: q.get("status"), tag: id("tag"), series: id("series") };
}

const statusName = (s: PostStatus): string =>
  // i18n: admin.status.draft admin.status.scheduled admin.status.published admin.status.trashed
  t(`admin.status.${s}`);

const listHref = (q: Record<string, string>): string => {
  const s = new URLSearchParams(q).toString();
  return s ? `${HREF.posts}?${s}` : HREF.posts;
};

/** The count after "Posts" (with its hidden separator), kept in the sidebar shell so it is filled in place. */
export function postsCount(): HTMLElement[] {
  const el = h("span", { class: "count" });
  const fill = (): void => {
    el.textContent = state.counts ? liveCount(state.counts) : "";
  };
  fill();
  onNavData(fill, () => el.isConnected);
  return [h("span", { class: "sr" }, " "), el];
}

/**
 * The sub-items under "Posts" and the tag list, redrawn in place as data arrives. `onPosts`:
 * the posts list is the screen, so its filter marks the current item.
 */
export function sideNav(screen: Screen): { subs: HTMLElement } {
  const onPosts = screen === "posts";
  const subs = h("ul", { class: "nav-subs", role: "list" });
  const draw = (): void => {
    const f = onPosts ? navFilter() : { status: null, tag: null, series: null };
    const c = state.counts;
    subs.replaceChildren(
      // Every status, Trash too, before and after the counts: the list never grows or shrinks, so nothing below moves.
      ...SUB_STATUSES.map((s) =>
        h(
          "li",
          { role: "listitem" },
          h(
            "a",
            { class: "sub", href: listHref({ status: s }), "aria-current": f.status === s && f.tag === null && f.series === null ? "page" : null },
            h("span", { class: `dot ${s}` }),
            h("span", { class: "lbl" }, s === "trashed" ? t("admin.nav.trash") : statusName(s)),
            // A hidden space: label and count are separate boxes, read as "Drafts 13".
            h("span", { class: "sr" }, " "),
            h("span", { class: "count" }, c ? countOf(c, s) : ""),
          ),
        ),
      ),
    );
    // "Posts" itself (drawn by the shell just before the sub-items) is current only unfiltered.
    const posts = subs.previousElementSibling;
    if (onPosts && posts) {
      if (f.status === null && f.tag === null && f.series === null) posts.setAttribute("aria-current", "page");
      else posts.removeAttribute("aria-current");
    }
  };
  draw();
  ensure();
  onNavData(draw, () => subs.isConnected);
  return { subs };
}

/** A removable chip naming the tag (or series) the list is filtered by. */
/** `shown`: runs once the name is in place (the caller keeps the chip in view). */
export function tagChip(id: number, clear: () => void, shown: () => void = () => undefined, kind: "tags" | "series" = "tags"): HTMLElement {
  const name = h("span", {}, "");
  const clearLabel = kind === "series" ? t("admin.list.series_clear") : t("admin.list.tag_clear");
  const chip = h(
    "span",
    // Hidden, not absent, until its name is in: it holds its place and nothing moves when it shows.
    { class: "tag is-pending" },
    name,
    h("button", { class: "ib", type: "button", "aria-label": clearLabel, title: clearLabel, onclick: clear }, icon("close")),
  );
  const show = (): void => {
    chip.classList.remove("is-pending");
    shown();
  };
  if (!api) setTimeout(show);
  else {
    void api.call<{ name?: string; title?: string }>("GET", `/api/v1/${kind}/${id}`).then((r) => {
      if (!r.ok) {
        // A deleted or unknown tag (or no answer): no chip; the list says what it found.
        console.error(`admin list: tag ${id} failed: ${r.error.code} (${r.error.status})`);
        chip.remove();
        return;
      }
      name.textContent = kind === "series" ? (r.value.title ?? "") : t("admin.nav.tag_name", { name: r.value.name ?? "" });
      show();
    }).catch((e: unknown) => {
      // Still hidden and pending otherwise: no chip, the list says what it found.
      console.error(`admin list: tag ${id} failed`, e);
      chip.remove();
    });
  }
  return chip;
}
