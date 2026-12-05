/**
 * The posts and pages lists: status filter and search kept in the URL, paging with "Load more",
 * and the strip of drafts that exist only in this browser. Screens: screens.ts; data: api.posts.
 */

import type { Api, ApiError, Result } from "./api/client";
import type { PostKind, PostListQuery, PostPage, PostStatus, PostSummary } from "./api/model.gen";
import { h } from "./dom";
import { icon } from "./icons";
import { type DraftEntry, listDrafts } from "./editor/drafts";
import { lang, t } from "./i18n";
import { HREF, editHref } from "./router";
import { countOf, countsSettled, currentCounts, liveCount, missCounts, navFilter, onNavData, syncNav, tagChip, takeCounts } from "./sidenav";
import { empty, failed, limitText, loadingRows, toast } from "./ui";

export const FILTERS = ["all", "draft", "scheduled", "published", "trashed"] as const;
export type Filter = (typeof FILTERS)[number];

/** Rows asked per request, and the rows a load aims to add. */
const PAGE = 20;
/** "All" cannot ask the API to leave trash out, so a page can come back short: a load keeps
 * asking for more, at most this many extra times, before it hands the rest to "Load more". */
const MAX_EXTRA = 5;
/** Drafts kept on this device that the posts list shows. */
const STRIP = 3;
/** Most characters of a search: the API's `MAX_POST_SEARCH`. */
export const Q_MAX = 100;
/** Typing waits this long before it asks again. */
const DEBOUNCE_MS = 300;
/** Typing asks only from this many characters: one or two letters expand to every word they
 * start (near a second at 15k posts), so they are searched on Enter only (Vietnamese has many
 * two-letter words). */
const MIN_TYPED = 3;
/** Below this width the header shows a search key that opens the field across it (the CSS
 * breakpoint of `.q-toggle`). */
const NARROW = "(max-width: 599px)";

/** The first request a list makes for a filter and search, before any "Load more". */
const firstQuery = (kind: PostKind, filter: Filter, tag: number | null = null, q = ""): PostListQuery => ({
  kind,
  limit: PAGE,
  ...(filter === "all" ? {} : { status: filter }),
  ...(tag === null ? {} : { tag }),
  ...(q === "" ? {} : { q }),
});

/** A first page asked for at boot, used once by the list that asks the same. */
let early: { key: string; page: Promise<Result<PostPage>> } | undefined;

/**
 * Starts the list's first request at boot, beside the signed-in check, instead of after it:
 * one round trip less before the rows show (the excerpts are the largest paint on phones).
 */
export function prefetch(api: Api, kind: PostKind, search: string): void {
  const q = kind === "post" ? firstQuery(kind, filterOf(search), navFilter(search).tag, searchOf(search)) : firstQuery(kind, "all", null, searchOf(search));
  early = { key: JSON.stringify(q), page: api.posts(q) };
}

/** The prefetched page when `q` is the request it made; each prefetch serves once. */
function ask(api: Api, q: PostListQuery): Promise<Result<PostPage>> {
  const hit = early?.key === JSON.stringify(q) ? early : undefined;
  early = undefined;
  return hit ? hit.page : api.posts(q);
}

/** The search in `?q=`, trimmed and capped; "" is none. */
export function searchOf(search: string): string {
  return (new URLSearchParams(search).get("q") ?? "").trim().slice(0, Q_MAX);
}

/** The filter in `?status=`; anything else is "all". */
export function filterOf(search: string): Filter {
  const s = new URLSearchParams(search).get("status");
  return FILTERS.find((f) => f === s) ?? "all";
}

const statusName = (s: PostStatus): string =>
  // i18n: admin.status.draft admin.status.scheduled admin.status.published admin.status.trashed
  t(`admin.status.${s}`);

const lower = (s: PostStatus): string =>
  // i18n: admin.list.lc.draft admin.list.lc.scheduled admin.list.lc.published admin.list.lc.trashed
  t(`admin.list.lc.${s}`);

const date = (ms: number, time = false): string =>
  new Intl.DateTimeFormat(lang(), time ? { dateStyle: "medium", timeStyle: "short" } : { dateStyle: "medium" }).format(ms);

/** "5 minutes ago" in the page language; a month or more ago reads as the date. */
export function ago(ms: number, now = Date.now()): string {
  const secs = Math.round((ms - now) / 1000);
  const abs = Math.abs(secs);
  const f = new Intl.RelativeTimeFormat(lang(), { numeric: "auto" });
  if (abs < 60) return f.format(0, "second");
  if (abs < 3600) return f.format(Math.round(secs / 60), "minute");
  if (abs < 86400) return f.format(Math.round(secs / 3600), "hour");
  if (abs < 30 * 86400) return f.format(Math.round(secs / 86400), "day");
  return date(ms);
}

/** The date column: a draft shows when it was last edited, the rest the date that matters. */
function whenOf(p: PostSummary): string {
  switch (p.status) {
    case "draft":
      return t("admin.list.edited", { when: ago(p.updated_at) });
    case "scheduled":
      return date(p.published_at ?? p.updated_at, true);
    case "published":
      return date(p.published_at ?? p.updated_at);
    case "trashed":
      return date(p.updated_at);
  }
}

/** Title / status / date / language, aligned so the eye can run down each column. */
function row(p: PostSummary): HTMLElement {
  return h(
    "a",
    { class: "row", href: editHref(p.id) },
    h("div", { class: "row-main" }, h("span", { class: "row-title", lang: p.lang }, p.title || t("admin.posts.untitled")), p.excerpt ? h("span", { class: "row-ex", lang: p.lang }, p.excerpt) : null),
    h("div", { class: "row-meta" }, h("span", {}, h("span", { class: `st ${p.status}` }, statusName(p.status))), h("span", { class: "row-date" }, whenOf(p))),
    h("div", { class: "row-lang" }, h("span", { class: "lang" }, p.lang)),
  );
}

/** A trashed row: the link to its editor, and beside it (not inside the link) a Restore button. */
function trashedRow(api: Api, p: PostSummary, gone: (el: HTMLElement) => void): HTMLElement {
  const wrap = h("div", { class: "row-act" });
  const btn = h(
    "button",
    {
      class: "btn",
      type: "button",
      "aria-label": t("admin.list.restore_named", { title: p.title || t("admin.posts.untitled") }),
      onclick: () => {
        // One request per row: a second click while it runs does nothing.
        if (btn.disabled) return;
        btn.disabled = true;
        btn.setAttribute("aria-busy", "true");
        void api.call<PostSummary>("POST", `/api/v1/posts/${p.id}/restore`).then((r) => {
          if (r.ok) {
            gone(wrap);
            toast(t("admin.editor.pub.restored"), 5000);
            return;
          }
          btn.disabled = false;
          btn.removeAttribute("aria-busy");
          // The client sends the writer to sign in on a 401; nothing else to say then.
          if (r.error.code === "auth.unauthenticated") return;
          console.error(`admin list: restoring post ${p.id} failed: ${r.error.code} (${r.error.status})`);
          toast(r.error.code === "network" ? t("admin.state.network_title") : (limitText(r.error) ?? t("admin.editor.pub.failed")), 6000);
        });
      },
    },
    t("admin.list.restore"),
  );
  wrap.append(row(p), btn);
  return wrap;
}

const colhead = (): HTMLElement =>
  h(
    "div",
    { class: "colhead cap", "aria-hidden": "true" },
    h("span", {}, t("admin.list.col_title")),
    h("span", {}, t("admin.list.col_status")),
    h("span", {}, t("admin.list.col_date")),
    h("span", {}, t("admin.list.col_lang")),
  );

/** The newest pager of each kind: an older one (a filter or search since replaced) drops its answers. */
const newest = new Map<PostKind, symbol>();

/**
 * One list of one kind and filter. It owns its loading, empty and error states; a new filter
 * or search is a new `pager`, and the old one's late answers and errors are dropped, so they
 * neither draw nor touch the sidebar counts. `found` hears the rows shown and whether more exist.
 */
function pager(
  api: Api,
  kind: PostKind,
  filter: Filter,
  emptyState: () => HTMLElement,
  tag: number | null = null,
  q = "",
  top?: { el: HTMLElement; hold: () => Promise<void> },
  found?: (n: number, more: boolean) => void,
): HTMLElement {
  const me = Symbol(kind);
  newest.set(kind, me);
  const stale = (): boolean => newest.get(kind) !== me;
  const box = h("div");
  const rowsEl = h("div", { class: "rows" });
  const tail = h("div", { class: "more" });
  const head = colhead();
  const more = h("button", { class: "btn", type: "button", onclick: () => void load(true) }, t("admin.list.more"));
  const rows: PostSummary[] = [];
  let cursor: string | null = null;

  // Something drawn above the rows (the kept-drafts strip) goes inside this box with them, so the box
  // that held the loading rows keeps its place and only its content changes.
  const lead = (): HTMLElement[] => (top ? [top.el] : []);
  let hold = top?.hold;
  /** `first`: the index of the first new row, which takes focus after "Load more". */
  const show = (err: ApiError | undefined, first?: number): void => {
    if (!rows.length) {
      box.replaceChildren(...lead(), err ? failed(err, () => void load(false)) : emptyState());
      return;
    }
    if (!box.contains(rowsEl)) box.replaceChildren(...lead(), head, rowsEl, tail);
    rowsEl.append(...rows.slice(rowsEl.childElementCount).map((p) => (filter === "trashed" ? trashedRow(api, p, gone) : row(p))));
    more.disabled = false;
    more.removeAttribute("aria-busy");
    more.textContent = t("admin.list.more");
    tail.replaceChildren(...(err ? [failed(err, () => void load(true))] : cursor !== null ? [more] : []));
    if (first !== undefined && first < rows.length) (rowsEl.children[first] as HTMLElement).focus();
    else if (err) tail.querySelector("button")?.focus();
  };

  /** A restored row leaves the list; focus moves to a neighbour's Restore so the keyboard keeps its place. */
  const gone = (el: HTMLElement): void => {
    const i = [...rowsEl.children].indexOf(el);
    if (i < 0) return;
    rows.splice(i, 1);
    el.remove();
    found?.(rows.length, cursor !== null);
    if (!rows.length) return show(undefined);
    (rowsEl.children[Math.min(i, rows.length - 1)]?.querySelector("button") as HTMLElement | null)?.focus();
  };

  const load = async (append: boolean): Promise<void> => {
    if (append) {
      more.disabled = true;
      more.setAttribute("aria-busy", "true");
      more.textContent = t("admin.list.loading_more");
      tail.replaceChildren(more);
    } else box.replaceChildren(loadingRows());
    const before = rows.length;
    let err: ApiError | undefined;
    let added = 0;
    for (let asked = 0; ; asked++) {
      const asking = { ...firstQuery(kind, filter, tag, q), ...(cursor === null ? {} : { cursor }) };
      const r = await ask(api, asking);
      if (stale()) return;
      if (!r.ok) {
        err = r.error;
        if (kind === "post") missCounts(err);
        break;
      }
      // A first page carries the per-status counts; the sidebar and filter row take them from here.
      if (kind === "post") takeCounts(r.value.counts);
      const keep = filter === "all" ? r.value.posts.filter((p) => p.status !== "trashed") : r.value.posts;
      rows.push(...keep);
      added += keep.length;
      cursor = r.value.next_cursor;
      if (cursor === null || added >= PAGE || asked >= MAX_EXTRA) break;
    }
    // Rows that appear with something else above them (the kept-drafts strip) wait for it once.
    if (!append && hold) await hold();
    hold = undefined;
    if (stale()) return;
    show(err, append ? before : undefined);
    if (!err) found?.(rows.length, cursor !== null);
  };

  void load(false);
  return box;
}

/**
 * The search field in the header slot `find` (the rightmost control). Typing asks again once it
 * pauses (from MIN_TYPED characters) and keeps the text in `?q=` (same history entry; Enter or
 * Clear adds one, as the system log does); `/` anywhere outside a field focuses it. Keys never act
 * during IME composition (Telex): Enter and Esc there belong to the input method. On phones a
 * search key stands in for the field and opens it across the header; Esc or Clear closes it again
 * and focus returns to the key. `run` draws the list for the new text.
 */
function searchField(find: HTMLElement, label: string, run: (q: string) => void): { clear: () => void } {
  let q = searchOf(location.search);
  const input = h("input", { class: "input", id: "list-q", type: "search", placeholder: label, maxlength: String(Q_MAX), autocomplete: "off", enterkeyhint: "search", value: q });
  const wipe = h("button", { class: "ib", type: "button", "aria-label": t("admin.list.search_clear"), hidden: q === "" }, icon("close"));
  const field = h("div", { class: "field q-field", id: "list-q-field" }, h("label", { class: "sr", for: "list-q" }, label), h("div", { class: "q-box" }, input, wipe));
  const key = h("button", { class: "ib q-toggle", type: "button", "aria-label": label, "aria-controls": "list-q-field", "aria-expanded": "false" }, icon("search"));
  const narrow = (): boolean => typeof matchMedia === "function" && matchMedia(NARROW).matches;
  const open = (on: boolean): void => {
    find.closest(".head")?.classList.toggle("q-open", on);
    key.setAttribute("aria-expanded", String(on));
  };
  let timer: ReturnType<typeof setTimeout> | undefined;
  const commit = (how: "push" | "replace"): void => {
    clearTimeout(timer);
    if (!input.isConnected) return; // the screen is gone (a timer fired late)
    wipe.hidden = input.value === "";
    const next = input.value.trim().slice(0, Q_MAX);
    if (next === q) return;
    q = next;
    const url = new URL(location.href);
    if (q === "") url.searchParams.delete("q");
    else url.searchParams.set("q", q);
    const path = url.pathname + url.search;
    // The router reads the same address on popstate and draws the list from it.
    if (path !== location.pathname + location.search) {
      if (how === "push") history.pushState(null, "", path);
      else history.replaceState(null, "", path);
    }
    run(q);
  };
  const clear = (): void => {
    input.value = "";
    commit("push");
    if (narrow()) {
      open(false);
      key.focus();
    } else input.focus();
  };
  input.addEventListener("input", () => {
    wipe.hidden = input.value === "";
    clearTimeout(timer);
    const typed = [...input.value.trim()].length;
    if (typed === 0 || typed >= MIN_TYPED) timer = setTimeout(() => commit("replace"), DEBOUNCE_MS);
  });
  input.addEventListener("keydown", (e) => {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === "Enter") {
      e.preventDefault();
      commit("push");
    } else if (e.key === "Escape" && (input.value !== "" || narrow())) {
      e.preventDefault();
      clear();
    }
  });
  wipe.addEventListener("click", clear);
  key.addEventListener("click", () => {
    open(true);
    input.focus();
  });
  const slash = (e: KeyboardEvent): void => {
    if (!input.isConnected) return document.removeEventListener("keydown", slash);
    if (e.key !== "/" || e.defaultPrevented || e.metaKey || e.ctrlKey || e.altKey) return;
    if ((e.target as Element | null)?.closest?.("input, textarea, select, [contenteditable]")) return;
    e.preventDefault();
    open(true);
    input.focus();
    input.select();
  };
  document.addEventListener("keydown", slash);
  find.replaceChildren(key, field);
  // A search in the address opens the field (the screen puts `find` in its header first).
  open(q !== "");
  return { clear };
}

/**
 * The line under the header while a search is on: how many rows match, in a polite live region so
 * a screen reader hears each new result. With none it is only heard: the empty state shows it.
 */
function matchLine(kind: PostKind): { el: HTMLElement; set: (q: string, n?: number, more?: boolean) => void } {
  const el = h("p", { class: "q-count", role: "status", "aria-live": "polite", hidden: true });
  const page = kind === "page";
  const say = (q: string, n: number, more: boolean): string =>
    n === 0
      ? page
        ? t("admin.pages.no_match", { q })
        : t("admin.list.no_match", { q })
      : more
        ? page
          ? t("admin.pages.matches_more", { count: n, q })
          : t("admin.list.matches_more", { count: n, q })
        : page
          ? t("admin.pages.matches", { count: n, q })
          : t("admin.list.matches", { count: n, q });
  return {
    el,
    // No count yet (a new search is loading): the line empties rather than show the old number.
    set: (q, n, more = false) => {
      el.hidden = q === "";
      el.classList.toggle("sr", n === 0);
      el.textContent = q === "" || n === undefined ? "" : say(q, n, more);
    },
  };
}

/** The empty state of a search: nothing matched, and a way back to the whole list. */
const noMatch = (title: string, clear: () => void): HTMLElement =>
  empty({ icon: "posts", title, hint: t("admin.list.no_match_hint"), action: h("button", { class: "btn", type: "button", onclick: clear }, t("admin.list.search_clear")) });

/** Where a kept draft opens: its post, or the editor with the draft id that finds it again. */
const draftHref = (d: DraftEntry): string => (d.post !== undefined ? editHref(d.post) : `${HREF.new}?draft=${d.newId ?? ""}`);

/** Drafts kept only in this browser, as the strip's content; none (or a failed read, logged) draws nothing. */
function deviceStrip(user: number, source: (user: number) => Promise<DraftEntry[]>): Promise<HTMLElement[]> {
  return source(user).then(
    (all) => {
      const kept = all.slice(0, STRIP);
      if (!kept.length) return [];
      const items = kept.map((d) =>
        h(
          "a",
          { class: "row", href: draftHref(d) },
          h("div", { class: "row-main" }, h("span", { class: "row-title" }, d.title || t("admin.posts.untitled")), h("span", { class: "row-ex" }, t("admin.list.device_kept", { when: ago(d.savedAt) }))),
        ),
      );
      return [h("h2", { class: "cap dev-label" }, t("admin.list.device_title")), h("div", { class: "rows" }, ...items)];
    },
    (e: unknown) => {
      console.error("admin: reading drafts kept on this device failed", e);
      return [];
    },
  );
}

export interface PostsOptions {
  user: number;
  /** The header slot the search field goes in. */
  find: HTMLElement;
  /** The "New post" button for the empty state. */
  newPost: () => HTMLElement;
  /** Where kept drafts come from; tests pass their own. */
  drafts?: (user: number) => Promise<DraftEntry[]>;
}

/** How long a drawn posts list waits for the kept-drafts read; a local read takes tens of ms, this only guards a stuck store. */
const LOCAL_WAIT_MS = 1000;

/** Posts, with the status filter and the strip of drafts kept on this device. */
export function postsList(api: Api, o: PostsOptions): HTMLElement {
  const root = h("div");
  // The strip sits under the filters, which show at once. The list draws it with its first rows, in
  // place of the loading rows, so nothing on screen is pushed. Only a read slower than the list's data
  // plus LOCAL_WAIT_MS (counted from the data, so a slow network cannot use it up) fills it late.
  const strip = h("section", { class: "device" });
  const read = deviceStrip(o.user, o.drafts ?? listDrafts);
  // Too late for the first rows: drawn when it comes.
  let late = false;
  void read.then((kids) => late && strip.replaceChildren(...kids));
  const hold = (): Promise<void> =>
    Promise.race([read, new Promise<null>((r) => setTimeout(r, LOCAL_WAIT_MS, null))]).then((kids) => {
      if (kids) strip.replaceChildren(...kids);
      else late = true;
    });
  const body = h("div");
  const buttons = new Map<Filter, HTMLButtonElement>();
  const nums = new Map<Filter, HTMLElement>();
  const names: Record<Filter, string> = {
    all: t("admin.list.all"),
    draft: statusName("draft"),
    scheduled: statusName("scheduled"),
    published: statusName("published"),
    trashed: t("admin.nav.trash"),
  };
  let q = "";
  const line = matchLine("post");
  const emptyFor = (f: Filter, tag: number | null): (() => HTMLElement) => () =>
    q !== ""
      ? noMatch(t("admin.list.no_match", { q }), search.clear)
      : tag !== null
      ? empty({ icon: "posts", title: t("admin.list.empty_tag") })
      : f === "all"
        ? empty({ icon: "posts", title: t("admin.posts.empty"), hint: t("admin.posts.empty_hint"), action: o.newPost() })
        : f === "trashed"
          ? empty({ icon: "posts", title: t("admin.list.empty_status", { status: t("admin.list.lc.trashed") }) })
          : empty({
              icon: "posts",
              title: t("admin.list.empty_status", { status: lower(f) }),
              hint: f === "scheduled" ? t("admin.list.empty_scheduled_hint") : t("admin.list.empty_hint"),
              action: o.newPost(),
            });
  const seg = h("div", { class: "seg", role: "group", "aria-label": t("admin.list.filter") });
  const filters = h("div", { class: "filters" }, seg);
  /** Counts beside each filter, from the sidebar's data; empty until they arrive. */
  const fillNums = (): void => {
    const c = currentCounts();
    for (const [f, el] of nums) el.textContent = !c ? "" : f === "all" ? liveCount(c) : countOf(c, f);
    // Counts that land after the row is drawn would widen every button and push the next ones
    // along (a layout shift on a slow load): the row keeps its place but shows once they settle.
    seg.classList.toggle("wait", !countsSettled());
  };
  const go = (f: Filter, tag: number | null): void => {
    const url = new URL(location.href);
    if (f === "all") url.searchParams.delete("status");
    else url.searchParams.set("status", f);
    if (tag === null) url.searchParams.delete("tag");
    else url.searchParams.set("tag", String(tag));
    const next = url.pathname + url.search;
    // A new history entry, so Back returns to the filter before; the router reads the same
    // address again on popstate and draws the list from it.
    if (next !== location.pathname + location.search) history.pushState(null, "", next);
    apply(f, tag);
    syncNav();
  };
  const apply = (f: Filter, tag: number | null): void => {
    for (const [k, b] of buttons) b.setAttribute("aria-pressed", String(k === f));
    q = searchOf(location.search);
    strip.hidden = f !== "all" || tag !== null || q !== "";
    // Wide screens filter from the sidebar; the row stays there only to show and clear a tag.
    filters.className = tag === null ? "filters rail-only" : "filters";
    // The tag last, so its name arriving later moves nothing (no layout shift); the row is
    // scrolled to its end so the filter in force is in view on a phone, where the row scrolls.
    filters.replaceChildren(seg, ...(tag === null ? [] : [tagChip(tag, () => go(f, null), () => (filters.scrollLeft = filters.scrollWidth))]));
    line.set(q);
    const shown = q;
    body.replaceChildren(pager(api, "post", f, emptyFor(f, tag), tag, q, strip.hidden ? undefined : { el: strip, hold }, (n, more) => line.set(shown, n, more)));
  };
  for (const f of FILTERS) {
    const n = h("span", { class: "n" });
    nums.set(f, n);
    buttons.set(f, h("button", { type: "button", "aria-pressed": "false", onclick: () => go(f, navFilter().tag) }, names[f], h("span", { class: "sr" }, " "), n));
  }
  const search = searchField(o.find, t("admin.list.search"), () => apply(filterOf(location.search), navFilter().tag));
  seg.append(...buttons.values());
  fillNums();
  onNavData(fillNums, () => seg.isConnected, true);
  root.append(filters, line.el, body);
  apply(filterOf(location.search), navFilter().tag);
  return root;
}

/** Pages: the same list and search, no filter, no "New page" until the editor can make one. */
export function pagesList(api: Api, find: HTMLElement): HTMLElement {
  const line = matchLine("page");
  const list = h("div");
  const box = h("div", {}, line.el, list);
  const draw = (q: string): void => {
    const none = (): HTMLElement => (q !== "" ? noMatch(t("admin.pages.no_match", { q }), search.clear) : empty({ icon: "pages", title: t("admin.pages.empty"), hint: t("admin.pages.empty_hint") }));
    line.set(q);
    list.replaceChildren(pager(api, "page", "all", none, null, q, undefined, (n, more) => line.set(q, n, more)));
  };
  const search = searchField(find, t("admin.pages.search"), draw);
  draw(searchOf(location.search));
  return box;
}
