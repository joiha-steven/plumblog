/**
 * The sidebar's posts sub-items (status counts) and most used tags, and the data behind them,
 * shared with the posts list's filter row. Both come from bounded server reads (each count
 * stops at `cap`, tags at `capped`; docs/ARCHITECTURE.md, Admin and editor), are kept for the
 * page's life and fetched again after a change to posts or tags (`watch`), never per screen.
 */

import type { Api, ApiError, Result } from "./api/client";
import type { PostCounts, PostStatus, TagTop, TagUse } from "./api/model.gen";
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
  tags?: TagTop | undefined;
  tagsErr?: ApiError | undefined;
}

let api: Api | undefined;
let state: State = {};
const loading = { counts: false, tags: false };
/** What is held is out of date: asked again, shown until the answer replaces it (no flash of blanks). */
const stale = { counts: false, tags: false };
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

/** Asks for what is missing: counts always (the filter row shows them too), tags only where the sidebar shows them. */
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
  if (wide() && (stale.tags || (!state.tags && !state.tagsErr)) && !loading.tags) {
    loading.tags = true;
    stale.tags = false;
    void a.call<TagTop>("GET", "/api/v1/tags/top").then((r: Result<TagTop>) => {
      loading.tags = false;
      if (r.ok) state = { ...state, tags: r.value, tagsErr: undefined };
      else {
        console.error(`admin sidebar: top tags failed: ${r.error.code} (${r.error.status})`);
        state = { ...state, tagsErr: r.error };
      }
      redraw();
      if (stale.tags) ensure();
    }).catch((e: unknown) => {
      console.error("admin sidebar: top tags failed", e);
      loading.tags = false;
      state = { ...state, tagsErr: { code: "network", status: 0 } };
      redraw();
    });
  }
}

/** Drops what is held and asks again shortly, once for a burst of changes. */
export function refreshNav(): void {
  clearTimeout(refetch);
  refetch = setTimeout(() => {
    stale.counts = true;
    stale.tags = true;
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
    call: <T>(method: Parameters<Api["call"]>[0], path: string, body?: Parameters<Api["call"]>[2]) =>
      after(a.call<T>(method, path, body), method !== "GET" && (/^\/api\/v1\/tags(\/|$)/.test(path) || (/^\/api\/v1\/posts\/\d+(\/(trash|restore))?$/.test(path) && (method !== "PATCH" || touches(body))))),
  };
  if (typeof matchMedia === "function") matchMedia(WIDE).addEventListener("change", () => ensure());
  addEventListener("online", () => {
    if (state.countsErr || state.tagsErr) refreshNav();
  });
  return watched;
}

/** The posts list's filter, read from the address. */
export function navFilter(search = location.search): { status: string | null; tag: number | null } {
  const q = new URLSearchParams(search);
  const tag = Number(q.get("tag"));
  return { status: q.get("status"), tag: Number.isInteger(tag) && tag > 0 ? tag : null };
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
export function sideNav(screen: Screen): { subs: HTMLElement; tags: HTMLElement } {
  const onPosts = screen === "posts";
  const subs = h("div", { class: "nav-subs" });
  const tags = h("div", { class: "side-tags-box" });
  const draw = (): void => {
    const f = onPosts ? navFilter() : { status: null, tag: null };
    const c = state.counts;
    subs.replaceChildren(
      // Every status, Trash too, before and after the counts: the list never grows or shrinks, so nothing below moves.
      ...SUB_STATUSES.map((s) =>
        h(
          "a",
          { class: "sub", href: listHref({ status: s }), "aria-current": f.status === s && f.tag === null ? "page" : null },
          h("span", { class: `dot ${s}` }),
          h("span", { class: "lbl" }, s === "trashed" ? t("admin.nav.trash") : statusName(s)),
          // A hidden space: label and count are separate boxes, read as "Drafts 13".
          h("span", { class: "sr" }, " "),
          h("span", { class: "count" }, c ? countOf(c, s) : ""),
        ),
      ),
    );
    tags.replaceChildren(...tagList(f.tag, screen));
    // "Posts" itself (drawn by the shell just before the sub-items) is current only unfiltered.
    const posts = subs.previousElementSibling;
    if (onPosts && posts) {
      if (f.status === null && f.tag === null) posts.setAttribute("aria-current", "page");
      else posts.removeAttribute("aria-current");
    }
  };
  draw();
  ensure();
  onNavData(draw, () => subs.isConnected);
  return { subs, tags };
}

/** The management screens, last in the block: one entry each, always there for a signed-in writer. */
function manageLinks(screen: Screen): HTMLElement[] {
  return (["tags", "series"] as const).map((to) =>
    h("a", { href: HREF[to], "aria-current": screen === to ? "page" : null }, h("span", { class: "lbl" }, to === "tags" ? t("admin.nav.all_tags") : t("admin.nav.manage_series"))),
  );
}

function tagList(current: number | null, screen: Screen): HTMLElement[] {
  const group = (...items: HTMLElement[]) => h("div", { class: "nav side-tags", role: "group", "aria-labelledby": "side-tags-cap" }, ...items);
  const cap = h("div", { class: "cap", id: "side-tags-cap" }, t("admin.nav.tags"));
  if (state.tagsErr) {
    return [
      cap,
      h("div", { class: "side-note hint", role: "status" }, t("admin.nav.tags_failed"), h("br"), h("button", { class: "linkbtn flush-start", type: "button", onclick: refreshNav }, t("admin.state.retry"))),
      group(...manageLinks(screen)),
    ];
  }
  const top = state.tags;
  // Loading: nothing yet, so the block appears once, whole.
  if (!top) return [];
  return [
    cap,
    group(
      ...top.tags.map((tg) =>
        h(
          "a",
          { href: listHref({ tag: String(tg.id) }), title: t("admin.nav.tag_name", { name: tg.name }), "aria-current": current === tg.id ? "page" : null },
          h("span", { class: "lbl" }, t("admin.nav.tag_name", { name: tg.name })),
          h("span", { class: "sr" }, " "),
          h("span", { class: "count" }, countText(tg.posts, tg.capped)),
        ),
      ),
      ...manageLinks(screen),
    ),
  ];
}

/** A removable chip naming the tag the list is filtered by. */
/** `shown`: runs once the name is in place (the caller keeps the chip in view). */
export function tagChip(id: number, clear: () => void, shown: () => void = () => undefined): HTMLElement {
  const known = state.tags?.tags.find((tg) => tg.id === id);
  const name = h("span", {}, known ? t("admin.nav.tag_name", { name: known.name }) : "");
  const chip = h(
    "span",
    // Hidden, not absent, until its name is in: it holds its place and nothing moves when it shows.
    { class: known ? "tag" : "tag is-pending" },
    name,
    h("button", { class: "ib", type: "button", "aria-label": t("admin.list.tag_clear"), title: t("admin.list.tag_clear"), onclick: clear }, icon("close")),
  );
  const show = (): void => {
    chip.classList.remove("is-pending");
    shown();
  };
  if (known || !api) setTimeout(show);
  else {
    void api.call<Tag>("GET", `/api/v1/tags/${id}`).then((r) => {
      if (!r.ok) {
        // A deleted or unknown tag (or no answer): no chip; the list says what it found.
        console.error(`admin list: tag ${id} failed: ${r.error.code} (${r.error.status})`);
        chip.remove();
        return;
      }
      name.textContent = t("admin.nav.tag_name", { name: r.value.name });
      show();
    }).catch((e: unknown) => {
      // Still hidden and pending otherwise: no chip, the list says what it found.
      console.error(`admin list: tag ${id} failed`, e);
      chip.remove();
    });
  }
  return chip;
}
