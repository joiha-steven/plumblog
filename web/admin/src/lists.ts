/**
 * The posts and pages lists: status filter and search kept in the URL, paging with "Load more",
 * and the strip of drafts that exist only in this browser. Screens: screens.ts; data: api.posts.
 */

import type { Api, ApiError, Result } from "./api/client";
import type { PostKind, PostListQuery, PostPage, PostStatus, PostSummary } from "./api/model.gen";
import { h } from "./dom";
import { icon } from "./icons";
import type { DraftEntry } from "./editor/drafts";
import { lang, loadArea, t } from "./i18n";
import { HREF, editHref } from "./router";
import { countOf, countsSettled, currentCounts, liveCount, missCounts, navFilter, onNavData, syncNav, tagChip, takeCounts } from "./sidenav";
import { readSaved } from "./onboarding-state";
import { afterPaint, empty, failed, limitText, loadingRows, toast } from "./ui";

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
/** The first request a list makes for a filter and search, before any "Load more". */
const firstQuery = (kind: PostKind, filter: Filter, tag: number | null = null, q = "", series: number | null = null): PostListQuery => ({
  kind,
  limit: PAGE,
  ...(filter === "all" ? {} : { status: filter }),
  ...(tag === null ? {} : { tag }),
  ...(series === null ? {} : { series }),
  ...(q === "" ? {} : { q }),
});

/** A first page asked for at boot, used once by the list that asks the same. */
let early: { key: string; page: Promise<Result<PostPage>> } | undefined;

/**
 * Starts the list's first request at boot, beside the signed-in check, instead of after it:
 * one round trip less before the rows show (the excerpts are the largest paint on phones).
 */
export function prefetch(api: Api, kind: PostKind, search: string): void {
  const q = kind === "post" ? firstQuery(kind, filterOf(search), navFilter(search).tag, searchOf(search), navFilter(search).series) : firstQuery(kind, "all", null, searchOf(search));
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

/** The site's time zone for dates, once zone.ts (its own small chunk) has read it; none: this browser's. */
let zone: string | undefined;

const date = (ms: number, time = false): string =>
  new Intl.DateTimeFormat(lang(), { dateStyle: "medium", ...(time && { timeStyle: "short" as const }), timeZone: zone }).format(ms);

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

/** The time a row's date column shows and whether with the clock; none for a draft, which shows its age. */
const stamp = (p: PostSummary): [number, boolean] | undefined => (p.status === "draft" ? undefined : [p.status === "trashed" ? p.updated_at : (p.published_at ?? p.updated_at), p.status === "scheduled"]);

/** Title / status / date / language, aligned so the eye can run down each column. */
function row(p: PostSummary): HTMLElement {
  // The date cell remembers its time, so it can be written again in the site's zone when that arrives late.
  const s = stamp(p);
  return h(
    "a",
    { class: "row", href: editHref(p.id) },
    h("div", { class: "row-main" }, h("span", { class: "row-title", lang: p.lang }, p.title || t("admin.posts.untitled")), p.excerpt ? h("span", { class: "row-ex", lang: p.lang }, p.excerpt) : null),
    h("div", { class: "row-meta" }, h("span", {}, h("span", { class: `st ${p.status}` }, statusName(p.status))), h("span", { class: "row-date", ...(s && { "data-at": String(s[0]), "data-time": s[1] ? "1" : "" }) }, s ? date(...s) : t("admin.list.edited", { when: ago(p.updated_at) }))),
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
        void api.call<PostSummary>("POST", `/api/v1/posts/${p.id}/restore`).catch((e: unknown) => {
          // The button must not stay busy for good when the call throws. This catch comes before the
          // success branch, so a throw in `gone` or `toast` there never shows "failed".
          console.error(`admin list: restoring post ${p.id} failed`, e);
          btn.disabled = false;
          btn.removeAttribute("aria-busy");
          toast(t("admin.editor.pub.failed"), 6000);
          return undefined;
        }).then((r) => {
          if (!r) return;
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
          const generic = r.error.code === "network" ? t("admin.state.network_title") : (limitText(r.error) ?? t("admin.editor.pub.failed"));
          // A refused address (off mode) has its own words, from the language chunk; retrying would change nothing.
          if (r.error.field !== "slug") return toast(generic, 6000);
          // If the chunk or its text cannot load (offline, a redeploy), the generic line still shows.
          void Promise.all([import("./langs"), loadArea("langs")])
            .then(([m]) => m.restoreRefusal(r.error))
            .catch(() => undefined)
            .then((why) => toast(why?.text ?? generic, 8000, why?.link));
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
  series: number | null = null,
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
    // The language chips come from a chunk of their own, after the rows; each row keeps their room meanwhile.
    afterPaint(() => void Promise.all([import("./langs"), loadArea("langs")]).then(([m]) => m.chipRows(rowsEl, rows), (e) => console.error(`admin list: the language chips did not load: ${e}`)));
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
      const asking = { ...firstQuery(kind, filter, tag, q, series), ...(cursor === null ? {} : { cursor }) };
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

/** The search code, once loaded: the field's behaviour and the texts of a search (list-search.ts). */
type Finder = typeof import("./list-search");
let finder: Finder | undefined;
let finding: Promise<Finder | undefined> | undefined;
let broke = false;
/** Loads it with its text. A failure is logged and forgotten (the next use asks again); the lists
 * then still answer a search, only without its count and no-match text. */
const findCode = (): Promise<Finder | undefined> =>
  (finding ??= Promise.all([import("./list-search"), loadArea("find")]).then(
    ([m]) => (finder = m),
    (e: unknown) => {
      finding = undefined;
      broke = true;
      console.error("admin: the search code failed to load", e);
      return undefined;
    },
  ));

/**
 * The search field in the header slot `find` (the rightmost control) and the line under the
 * header that says how many rows match. Only the box is drawn here: its behaviour loads from
 * list-search.ts when the field is first focused, the phone key or `/` is pressed, or a search is
 * in the address (the lists are the admin's first screen, so the shell stays small). `run` draws
 * the list for the address.
 */
function searchUi(kind: PostKind, find: HTMLElement, label: string, run: () => void) {
  const q = searchOf(location.search);
  const input = h("input", { class: "input", id: "list-q", type: "search", "aria-label": label, placeholder: label, value: q });
  const key = h("button", { class: "ib q-toggle", type: "button", "aria-label": label }, icon("search"));
  find.replaceChildren(key, h("div", { class: "field q-field q-box", id: "list-q-field" }, input));
  const line = h("p", { class: "q-count", role: "status", "aria-live": "polite", hidden: true });
  let clear = (): void => undefined;
  let want = false;
  let woke = false;
  const wake = (): void => {
    if (woke) return;
    woke = true;
    void findCode()
      .then((m) => (m ? (clear = m.wire({ find, input, key, max: Q_MAX }, run, want)) : (woke = false)))
      .catch((e: unknown) => {
        console.error("admin list: wiring the search failed", e);
        woke = false;
      });
  };
  find.addEventListener("focusin", wake);
  key.addEventListener("click", () => {
    want = true;
    wake();
  });
  // The first key anywhere may be `/`, which focuses the field once its code is here.
  document.addEventListener(
    "keydown",
    (e) => {
      want ||= e.key === "/";
      if (input.isConnected) wake();
    },
    { once: true },
  );
  if (q !== "") wake();
  return {
    line,
    /** The match line for `q`: none for no search, the count once known. */
    note: (q: string, n?: number, more?: boolean): void => finder?.note(line, kind, q, n, more),
    /** The empty state of a search, once the code is here (a search in force always has it). */
    none: (q: string): HTMLElement | undefined => finder?.noMatch(kind, q, clear),
  };
}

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
  /** The owner sees the first-run checklist above the list. */
  owner?: boolean;
  /** Where kept drafts come from; tests pass their own. */
  drafts?: (user: number) => Promise<DraftEntry[]>;
}

/** How long a drawn posts list waits for the kept-drafts read; a local read takes tens of ms, this only guards a stuck store. */
const LOCAL_WAIT_MS = 1000;

/** The drafts module is the editor's: fetched here, beside the list's data, not shipped in the shell. */
const readKeptDrafts = (user: number): Promise<DraftEntry[]> => import("./editor/drafts").then((m) => m.listDrafts(user));

/** Posts, with the status filter and the strip of drafts kept on this device. */
export function postsList(api: Api, o: PostsOptions): HTMLElement {
  const root = h("div");
  // The strip sits under the filters, which show at once. The list draws it with its first rows, in
  // place of the loading rows, so nothing on screen is pushed. Only a read slower than the list's data
  // plus LOCAL_WAIT_MS (counted from the data, so a slow network cannot use it up) fills it late.
  const strip = h("section", { class: "device" });
  const read = deviceStrip(o.user, o.drafts ?? readKeptDrafts);
  // Too late for the first rows: drawn when it comes.
  let late = false;
  void read.then((kids) => late && strip.replaceChildren(...kids)).catch((e: unknown) => console.error("admin list: drawing the kept drafts failed", e));
  // First-run checklist: its own chunk, fetched only while the owner has not hidden it. It joins the strip's
  // slot and is placed with the first rows, drawn as it will show; one that is late waits for the next visit
  // rather than push the list down.
  const slot = h("div");
  const lead = h("div", {}, slot, strip);
  type Card = ReturnType<(typeof import("./onboarding"))["onboarding"]>;
  const card: Promise<Card | null> =
    o.owner && !readSaved(o.user).hidden
      ? Promise.all([import("./onboarding"), loadArea("onboarding")])
          .then(([m]) => m.onboarding(api, { user: o.user, newPost: o.newPost, nav: { counts: currentCounts, onData: onNavData }, afterHide: () => seg.querySelector<HTMLElement>("button")?.focus() }))
          .then((c) => c.ready.then(() => c))
          .catch((e: unknown) => {
            console.error("admin list: the first-run checklist did not load", e);
            return null;
          })
      : Promise.resolve(null);
  const holdCard = (): Promise<void> =>
    Promise.race([card, new Promise<null>((r) => setTimeout(r, LOCAL_WAIT_MS, null))]).then((c) => {
      if (!c) return;
      slot.replaceChildren(c.el);
      c.live();
    });
  const holdStrip = (): Promise<void> =>
    Promise.race([read, new Promise<null>((r) => setTimeout(r, LOCAL_WAIT_MS, null))]).then((kids) => {
      if (kids) strip.replaceChildren(...kids);
      else late = true;
    }).catch((e: unknown) => {
      // The rows must still draw: this only gates them on a strip.
      console.error("admin list: drawing the kept drafts failed", e);
    });
  const hold = (): Promise<void> => Promise.all([holdStrip(), holdCard()]).then(() => undefined);
  // Dates read in the site's zone: nothing waits for it, and dates already drawn are redrawn when it arrives.
  afterPaint(() =>
    void import("./zone")
      .then(async (m) => {
        await m.loadSiteZone(api);
        zone = m.siteZone();
        for (const el of root.querySelectorAll<HTMLElement>(".row-date[data-at]")) el.textContent = date(Number(el.dataset["at"]), el.dataset["time"] === "1");
      })
      .catch(() => undefined),
  );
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
  const emptyFor = (f: Filter, tag: number | null, series: number | null = null): (() => HTMLElement) => () =>
    (q !== "" && ui.none(q)) ||
    (tag !== null || series !== null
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
            }));
  const seg = h("div", { class: "seg", role: "group", "aria-label": t("admin.list.filter") });
  const filters = h("div", { class: "filters rail-only" }, seg);
  /** Counts beside each filter, from the sidebar's data; empty until they arrive. */
  const fillNums = (): void => {
    const c = currentCounts();
    for (const [f, el] of nums) el.textContent = !c ? "" : f === "all" ? liveCount(c) : countOf(c, f);
    // Counts that land after the row is drawn would widen every button and push the next ones
    // along (a layout shift on a slow load): the row keeps its place but shows once they settle.
    seg.classList.toggle("wait", !countsSettled());
  };
  /** The tag filter, a type-to-search field that sits in the row beneath the status keys; its code loads on first sight. */
  const tagField = h("div", { class: "tagfind" });
  const tagRow = h("div", { class: "filters wrap tagrow" }, tagField);
  const mountTagFind = (): void => {
    void Promise.all([import("./tags/pick"), loadArea("tags")]).then(([m]) => {
      const p = m.mountTagPicker(tagField, {
        api,
        id: "list-tag",
        label: t("admin.tags.find"),
        placeholder: t("admin.tags.find_ph"),
        show: (name) => t("admin.nav.tag_name", { name }),
        clearOnPick: true,
        offline: () => !navigator.onLine,
        onChange: (tg) => {
          p.input.blur();
          go(filterOf(location.search), tg.id);
        },
      });
      p.input.classList.add("input", "with-icon");
      p.input.setAttribute("aria-label", t("admin.tags.find"));
      tagField.prepend(icon("tag"));
    }, (e: unknown) => console.error(`admin list: tag filter failed to load: ${String(e)}`));
  };
  mountTagFind();
  const go = (f: Filter, tag: number | null, series: number | null = navFilter().series): void => {
    const url = new URL(location.href);
    if (f === "all") url.searchParams.delete("status");
    else url.searchParams.set("status", f);
    if (tag === null) url.searchParams.delete("tag");
    else url.searchParams.set("tag", String(tag));
    if (series === null) url.searchParams.delete("series");
    else url.searchParams.set("series", String(series));
    const next = url.pathname + url.search;
    // A new history entry, so Back returns to the filter before; the router reads the same
    // address again on popstate and draws the list from it.
    if (next !== location.pathname + location.search) history.pushState(null, "", next);
    apply(f, tag);
    syncNav();
  };
  const apply = (f: Filter, tag: number | null): void => {
    const series = navFilter().series;
    for (const [k, b] of buttons) b.setAttribute("aria-pressed", String(k === f));
    q = searchOf(location.search);
    strip.hidden = f !== "all" || tag !== null || series !== null || q !== "";
    // Wide screens filter by status from the sidebar; the status keys stay only on narrower ones.
    filters.className = "filters rail-only";
    // The chips last, so a name arriving later moves nothing (no layout shift).
    const chips = [
      ...(tag === null ? [] : [tagChip(tag, () => go(f, null))]),
      ...(series === null ? [] : [tagChip(series, () => go(f, tag, null), undefined, "series")]),
    ];
    tagRow.replaceChildren(tagField, ...chips);
    // A search needs its code first (a page opened on one asks for it at once).
    if (q !== "" && !finder && !broke) return void findCode().then(() => apply(filterOf(location.search), navFilter().tag));
    ui.note(q);
    const shown = q;
    body.replaceChildren(pager(api, "post", f, emptyFor(f, tag, series), tag, q, strip.hidden ? undefined : { el: lead, hold }, (n, more) => ui.note(shown, n, more), series));
  };
  for (const f of FILTERS) {
    const n = h("span", { class: "n" });
    nums.set(f, n);
    buttons.set(f, h("button", { type: "button", "aria-pressed": "false", onclick: () => go(f, navFilter().tag) }, names[f], h("span", { class: "sr" }, " "), n));
  }
  const ui = searchUi("post", o.find, t("admin.list.search"), () => apply(filterOf(location.search), navFilter().tag));
  seg.append(...buttons.values());
  fillNums();
  onNavData(fillNums, () => seg.isConnected, true);
  root.append(filters, tagRow, ui.line, body);
  apply(filterOf(location.search), navFilter().tag);
  return root;
}

/** Pages: the same list and search, no filter, no "New page" until the editor can make one. */
export function pagesList(api: Api, find: HTMLElement): HTMLElement {
  const list = h("div");
  const draw = (): void => {
    const q = searchOf(location.search);
    if (q !== "" && !finder && !broke) return void findCode().then(draw);
    ui.note(q);
    const none = (): HTMLElement => (q !== "" && ui.none(q)) || empty({ icon: "pages", title: t("admin.pages.empty"), hint: t("admin.pages.empty_hint") });
    list.replaceChildren(pager(api, "page", "all", none, null, q, undefined, (n, more) => ui.note(q, n, more)));
  };
  const ui = searchUi("page", find, t("admin.pages.search"), draw);
  draw();
  return h("div", {}, ui.line, list);
}
