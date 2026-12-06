/**
 * The media library screen (a lazy chunk, like the editor and the account page): a grid of
 * the pictures and filters. This module is the first view only; the details card and viewer
 * (details.ts) and the upload part (uploader.ts) load right after the first page is drawn.
 * Data: api.media*; the pure parts are in logic.ts.
 */

import type { Api, ApiError, Me, MediaItem } from "../api/client";
import { h } from "../dom";
import { icon } from "../icons";
import { t } from "../i18n";
import { chunkFailed, closePop, empty, failed, toast } from "../ui";
import { canUpload, kindOf, mergePage, nameOf, sizedSrc, FIRST_TILES, TILE_PX } from "./logic";
import { FILTERS, type Filter, filterOf, queryFor } from "./query";
import { guardFileDrops } from "./drops";
import { lamp, metaOf } from "./shared";
import type { Ctx } from "./details";

const filterName = (f: Filter): string =>
  f === "all"
    ? t("admin.media.all")
    : f === "pictures"
      ? t("admin.media.pictures")
      : f === "files"
        ? t("admin.media.files")
        : f === "missing_alt"
          ? t("admin.media.no_alt")
          : t("admin.media.unused");

/** On phones and tablets the details replace the grid, so the grid's scroll place is kept by hand. */
const narrow = (): boolean => matchMedia("(max-width: 1099px)").matches;

/** Placeholder tiles while the first page loads. */
function loadingTiles(): HTMLElement {
  const tiles = Array.from({ length: 8 }, () => {
    return h("div", { class: "tile-w", "aria-hidden": "true" }, h("div", { class: "tile-ph" }), h("div", { class: "skel tile-line" }));
  });
  return h("div", { class: "grid", "aria-busy": "true" }, h("span", { class: "sr", role: "status" }, t("admin.state.loading")), ...tiles);
}

/**
 * `top`: the page header, where Upload goes (every screen keeps its main create action there).
 * `first`: the first page, already asked for by the shell while this chunk was loading.
 */
export function mountMedia(box: HTMLElement, me: Me, api: Api, top: HTMLElement, first?: ReturnType<Api["media"]>): void {
  let filter = filterOf(location.search);
  // The shell asked for the unfiltered first page; a filtered view needs a different one.
  let early = filter === "all" ? first : undefined;
  let items: MediaItem[] = [];
  let cursor: string | null = null;
  /** Bumped by every fresh load, so a late answer for an old filter is dropped. */
  let gen = 0;
  let selected: MediaItem | undefined;
  /** The main column's scroll before a phone opened the details, which replace the grid there. */
  let scrolled = 0;
  /** The "drop pictures here" line, for those who may upload. */
  let hint: HTMLElement | undefined;
  /** The "Make sizes" panel, mounted right after `tail` (hidden while it has nothing to say). */
  let sizes: HTMLElement | undefined;
  /** The body shows an empty state (none at all, or none for this filter). */
  let emptyView = false;
  /** Starts the "Make sizes" count; set when the upload part arrives, cleared once started (never set without `media.upload`). */
  let startBackfill: (() => void) | undefined;
  /**
   * Until the first tiles have decoded, the others wait for their source: on a phone's bandwidth the
   * page's other pictures would share it with the first tiles, one of which is the page's LCP.
   */
  let firstShown = false;
  /** The first page failed and shows Try again; an upload must not replace that. */
  let loadFailed = false;
  /** Pictures uploaded while the first page was loading (or after it failed); merged on top when a page lands. */
  let pending: MediaItem[] = [];

  const tiles = new Map<number, HTMLElement>();
  const body = h("div", { class: "media-body" });
  const tail = h("div", { class: "more" });
  // From 1100 px the details column is always there, so opening a picture (by a click, or by itself
  // when an upload is already in the library) never narrows the grid, nor does the first upload into
  // an empty library (#282); until then it says what it is for.
  const none = h("p", { class: "hint insp-none", hidden: true }, t("admin.media.pick_hint"));
  const inspector = h("aside", { class: "inspector", "aria-label": t("admin.nav.media") }, none);
  const main = h("div", { class: "media-main" });
  const layout = h("div", { class: "media-layout" }, main, inspector);
  const scroller = (): HTMLElement | null => box.closest<HTMLElement>(".main");

  // ---- filters --------------------------------------------------------------------------
  const buttons = new Map<Filter, HTMLButtonElement>();
  const pick = (f: Filter): void => {
    const url = new URL(location.href);
    if (f === "all") url.searchParams.delete("show");
    else url.searchParams.set("show", f);
    const next = url.pathname + url.search;
    // A new history entry, so Back returns to the filter before (the router redraws on popstate).
    if (next !== location.pathname + location.search) history.pushState(null, "", next);
    filter = f;
    for (const [k, b] of buttons) b.setAttribute("aria-pressed", String(k === f));
    deselect(false);
    void load(false);
  };
  for (const f of FILTERS) buttons.set(f, h("button", { type: "button", "aria-pressed": String(f === filter), onclick: () => pick(f) }, filterName(f)));
  const filters = h("div", { class: "filters" }, h("div", { class: "seg", role: "group", "aria-label": t("admin.media.filter") }, ...buttons.values()));
  const bar = h("div", { class: "media-bar" }, h("div", { class: "media-bar-f" }, filters));
  main.append(bar, body, tail);
  box.append(layout);

  // ---- upload (only for those the API lets add pictures; its module loads after the mount) ----
  // Kept here, small: a file dropped outside the drop target must never make the browser leave the admin.
  /** The upload part's sender once it is in; files dropped before that wait in `dropped`. */
  let send: ((files: File[]) => void) | undefined;
  const dropped: File[] = [];
  guardFileDrops(box, main, (files) => {
    if (send || !canUpload(me)) return;
    // Dropped before the upload module was in: started now, the files go once it is.
    dropped.push(...files);
    startUploader();
  });
  /** The upload part: started once the first view has painted, so its module is not counted in the page's LCP. */
  let uploader = false;
  /** Upload's stand-in in the header when the upload part did not load. */
  let retry: HTMLElement | undefined;
  const startUploader = (): void => {
    // Once: a failed first page that is tried again comes here a second time.
    if (uploader || !canUpload(me)) return;
    uploader = true;
    import("./uploader").then(
      ({ mountUploader }) => {
        if (!box.isConnected) return;
        retry?.remove();
        const up = mountUploader({ api, me, box, main, top, added: addNew, existing: showExisting, show: (m) => select(m), place: (el) => ((sizes = el), tail.after(el)), changed: () => placeHint() });
        hint = up.hint;
        startBackfill = up.startBackfill;
        send = up.add;
        if (dropped.length) send(dropped.splice(0));
        placeHint();
        // The first tiles may already be on screen: then nothing else is waiting to start it.
        if (firstShown) runBackfill();
      },
      (e: unknown) => {
        console.error("admin media: the upload part failed to load", e);
        toast(t("admin.state.network_title"));
        // The dropped files are lost (said by the toast); Upload stays in the header as a button that tries again, and
        // coming back online tries too.
        uploader = false;
        dropped.length = 0;
        retry ??= h("button", { type: "button", class: "btn primary up-retry", "aria-label": t("admin.media.up_unavailable"), title: t("admin.media.up_unavailable"), onclick: startUploader }, icon("upload"), h("span", { class: "new-label" }, t("admin.media.up_button")));
        top.append(retry);
      },
    );
  };
  window.addEventListener("online", function back() {
    if (!box.isConnected) return window.removeEventListener("online", back);
    if (retry?.isConnected) startUploader();
  });
  // Opened from inside the admin: no first-load paint to keep clear, so Upload comes with the screen.
  if (navigator.userActivation?.hasBeenActive) startUploader();

  function runBackfill(): void {
    const start = startBackfill;
    startBackfill = undefined;
    start?.();
  }

  /**
   * One order below the grid in every path: "Load more", the sizes panel, the drop hint. In an empty
   * view with no panel showing, the hint sits under the empty state instead, so the first tile does
   * not push it down (a layout shift); it comes back below as a new node. Moves it only when needed.
   */
  function placeHint(): void {
    if (!hint) return;
    if (emptyView && (!sizes || sizes.hidden)) {
      if (hint.parentElement !== body) body.append(hint);
      return;
    }
    const at = sizes?.isConnected ? sizes : tail;
    if (at.nextElementSibling !== hint) at.after(hint);
  }

  // ---- grid -----------------------------------------------------------------------------
  /** `first`: one of the tiles in view when the screen opens, so one of them is what the page is judged by (LCP); lazy loading would hold it back. */
  function tile(m: MediaItem, first = false): HTMLElement {
    const name = nameOf(m.src);
    const picture = m.kind === "picture";
    const open = h(
      "button",
      { type: "button", class: "tile", "aria-pressed": String(selected?.id === m.id), onclick: () => select(m) },
      h(
        "span",
        { class: "tile-img" },
        picture
          ? // `loading` before `src`: an image starts loading the moment it gets a source, detached or not.
            h("img", { ...(first ? { fetchpriority: "high" } : { loading: "lazy" }), ...(first || firstShown ? { src: sizedSrc(m, TILE_PX) } : { "data-src": sizedSrc(m, TILE_PX) }), width: m.width ?? 4, height: m.height ?? 3, alt: "" })
          : // A file or video has no picture: its type, drawn the same size as a picture so the grid keeps its rows.
            h("span", { class: "tile-file" }, icon(m.kind === "video" ? "video" : "posts"), h("b", {}, kindOf(m.mime))),
        m.alt === "" && m.kind !== "file" ? lamp("badge-na") : null,
      ),
      h("span", { class: "tile-txt" }, h("span", { class: "fname" }, name), h("span", { class: "fmeta" }, metaOf(m))),
    );
    // The full-screen viewer shows pictures; a file or video opens in its details.
    if (!picture) return h("div", { class: "tile-w" }, open);
    const peek = h(
      "button",
      { type: "button", class: "ib glass peek", "aria-label": t("admin.media.view", { name }), onclick: () => viewer(m, peek) },
      icon("eye"),
    );
    return h("div", { class: "tile-w" }, open, peek);
  }

  /** Draws what `items` and `cursor` hold; `err` is a failed "Load more". */
  function show(err?: ApiError, firstNew?: number): void {
    none.hidden = false;
    none.textContent = items.length ? t("admin.media.pick_hint") : t("admin.media.details_hint");
    emptyView = !items.length;
    if (!items.length) {
      tiles.clear();
      tail.replaceChildren();
      body.replaceChildren(emptyState());
      placeHint();
      return;
    }
    let grid = body.querySelector<HTMLElement>(".grid:not([aria-busy])");
    if (!grid) {
      grid = h("div", { class: "grid" });
      body.replaceChildren(grid);
      tiles.clear();
    }
    placeHint();
    for (const m of items) {
      if (tiles.has(m.id)) continue;
      const el = tile(m, grid.childElementCount < FIRST_TILES);
      tiles.set(m.id, el);
      grid.append(el);
    }
    const more = h("button", { class: "btn", type: "button", onclick: () => void load(true) }, t("admin.list.more"));
    tail.replaceChildren(...(err ? [failed(err, () => void load(true))] : cursor !== null ? [more] : []));
    if (firstNew !== undefined && firstNew < items.length) tiles.get(items[firstNew]?.id ?? -1)?.querySelector<HTMLElement>(".tile")?.focus();
    else if (err) tail.querySelector("button")?.focus();
  }

  /** A picture just uploaded goes to the top of the grid (every filter takes it: it is unused and has no description). */
  function addNew(m: MediaItem): void {
    if (items.some((x) => x.id === m.id) || pending.some((x) => x.id === m.id)) return;
    // The page in flight may not know it, and a failed one shows Try again, which stays: keep it for the next page.
    if (loadFailed || body.querySelector(".grid[aria-busy]")) return void pending.push(m);
    items.unshift(m);
    const grid = body.querySelector<HTMLElement>(".grid:not([aria-busy])");
    if (!grid) return show();
    const el = tile(m);
    tiles.set(m.id, el);
    grid.prepend(el);
  }

  /** The caller already had this picture: open it, instead of a second tile. On a phone the details replace the grid, so while other files are still sending they keep it. */
  function showExisting(m: MediaItem, busy: boolean): void {
    tiles.get(m.id)?.scrollIntoView({ block: "nearest" });
    if (!busy || !narrow()) select(m);
  }

  function emptyState(): HTMLElement {
    if (filter === "pictures") return empty({ icon: "media", title: t("admin.media.empty_pictures") });
    if (filter === "files") return empty({ icon: "media", title: t("admin.media.empty_files") });
    if (filter === "missing_alt") return empty({ icon: "media", title: t("admin.media.empty_alt") });
    if (filter === "unused") return empty({ icon: "media", title: t("admin.media.empty_unused") });
    return empty({ icon: "media", title: t("admin.media.empty"), hint: t("admin.media.empty_hint") });
  }

  async function load(append: boolean): Promise<void> {
    const mine = ++gen;
    if (append) {
      const more = tail.querySelector("button");
      if (more) {
        more.disabled = true;
        more.setAttribute("aria-busy", "true");
        more.textContent = t("admin.list.loading_more");
      }
    } else {
      items = [];
      cursor = null;
      loadFailed = false;
      tail.replaceChildren();
      body.replaceChildren(loadingTiles());
      // An empty view's hint was in the body: it waits, detached, until the page or its failure is drawn.
      emptyView = false;
    }
    // The very first load takes the page the shell already asked for; every later one asks.
    // Taken before the await: a filter clicked while it is on its way asks for its own page.
    const p = early ?? api.media(queryFor(filter, cursor));
    early = undefined;
    const r = await p;
    if (mine !== gen) return;
    if (!r.ok) {
      if (r.error.code === "auth.unauthenticated") return;
      console.error(`admin media: loading the library failed: ${r.error.code} (${r.error.status})`);
      if (!items.length) {
        loadFailed = true;
        body.replaceChildren(failed(r.error, () => void load(false)));
        placeHint();
        // Upload still works on a library that failed to list.
        afterPaint(startUploader);
      }
      else show(r.error);
      return;
    }
    const before = items.length;
    items = mergePage(items, r.value);
    if (!append && pending.length) {
      const known = new Set(items.map((x) => x.id));
      items = [...pending.filter((x) => !known.has(x.id)).reverse(), ...items];
      pending = [];
    }
    cursor = r.value.next_cursor;
    // show() adds the drop hint once the first page is drawn, below it, so it never moves anything on screen.
    show(undefined, append ? before : undefined);
    if (firstShown) return;
    // The other tiles' pictures, the details and upload modules, then the count (it walks the whole
    // library), once the first tiles are on screen: anything that starts before the page's largest
    // paint counts toward it in Lighthouse's estimate. The details come while the person looks at
    // the tiles, so a click is usually answered at once.
    const shown = Promise.all([...body.querySelectorAll<HTMLImageElement>(".tile img[fetchpriority]")].map((i) => i.decode().catch(() => undefined)));
    void shown.then(() =>
      afterPaint(() => {
        firstShown = true;
        for (const i of body.querySelectorAll<HTMLImageElement>(".tile img[data-src]")) {
          i.src = i.dataset.src ?? "";
          i.removeAttribute("data-src");
        }
        warm();
        startUploader();
        runBackfill();
      }),
    );
  }

  /**
   * Runs `fn` once, after the browser reports a largest paint inside the screen (or after 1 s, where
   * it reports none), as settings.ts does: a frame callback alone ran before Chrome's paint time.
   */
  let painted = false;
  function afterPaint(fn: () => void): void {
    if (painted) return fn();
    let done = false;
    let seen: PerformanceObserver | undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const go = (): void => {
      if (done) return;
      done = painted = true;
      seen?.disconnect();
      clearTimeout(timer);
      fn();
    };
    // A browser without paint timing has no LCP to keep clear: go on at once.
    // Past the first screen of an untouched load, Chrome reports no more largest paints (it stops at
    // the first click or key): waiting for one would only ever meet the timer.
    if (navigator.userActivation?.hasBeenActive || typeof PerformanceObserver === "undefined" || !PerformanceObserver.supportedEntryTypes?.includes("largest-contentful-paint")) return void setTimeout(go);
    timer = setTimeout(go, 1000);
    seen = new PerformanceObserver((list) => {
      if (list.getEntries().some((e) => box.contains((e as LargestContentfulPaint).element))) setTimeout(go);
    });
    seen.observe({ type: "largest-contentful-paint", buffered: true });
  }

  // ---- details (their module is started once the first page is drawn, or by the first click) ----
  const ctx: Ctx = {
    api,
    me,
    box,
    inspector,
    tail,
    tiles,
    buttons,
    items: () => items,
    cursor: () => cursor,
    filter: () => filter,
    selected: () => selected,
    deselect,
    tile: (m) => tile(m),
    show: () => show(),
  };
  let detailsP: Promise<typeof import("./details")> | undefined;
  const details = (): Promise<typeof import("./details")> => (detailsP ??= import("./details").catch((e: unknown) => ((detailsP = undefined), Promise.reject(e))));
  /** The module that has arrived, for a click that can be answered at once. */
  let ready: typeof import("./details") | undefined;
  const warm = (): void => void details().then((d) => (ready = d), () => undefined);
  /** Bumped by every select, so a late module draws only the card of the last click. */
  let picks = 0;

  function select(m: MediaItem): void {
    const sc = narrow() ? scroller() : null;
    if (!selected && sc) scrolled = sc.scrollTop;
    selected = m;
    for (const [id, el] of tiles) el.querySelector(".tile")?.setAttribute("aria-pressed", String(id === m.id));
    layout.classList.add("has-sel");
    const mine = ++picks;
    const paint = (d: typeof import("./details")): void => {
      if (mine !== picks || selected !== m) return;
      inspector.replaceChildren(d.card(ctx, m));
      inspector.querySelector<HTMLElement>(".insp-title b")?.focus({ preventScroll: true });
    };
    if (ready) paint(ready);
    else {
      inspector.replaceChildren(h("p", { class: "hint", role: "status" }, t("admin.state.loading")));
      const retry = (): void => select(m);
      details().then(paint, (e: unknown) => {
        if (mine === picks && selected === m) inspector.replaceChildren(chunkFailed("media details", e, retry, () => !navigator.onLine));
      });
    }
    if (sc) sc.scrollTop = 0;
  }

  /** The viewer; while its module is on the way, a second click does not open a second one. */
  let opening = false;
  function viewer(m: MediaItem, from: HTMLElement): void {
    if (ready) return ready.viewer(ctx, m, from);
    if (opening) return;
    opening = true;
    details().then(
      (d) => d.viewer(ctx, m, from),
      (e: unknown) => {
        console.error("admin media: the viewer failed to load", e);
        toast(t("admin.state.network_title"));
      },
    ).finally(() => (opening = false));
  }

  /** Closes the details; `refocus` returns focus to the picture's tile. */
  function deselect(refocus: boolean): void {
    const was = selected;
    if (!was) return;
    closePop(false);
    selected = undefined;
    layout.classList.remove("has-sel");
    inspector.replaceChildren(none);
    for (const el of tiles.values()) el.querySelector(".tile")?.setAttribute("aria-pressed", "false");
    const sc = narrow() ? scroller() : null;
    if (sc) sc.scrollTop = scrolled;
    if (refocus) tiles.get(was.id)?.querySelector<HTMLElement>(".tile")?.focus();
  }

  box.addEventListener("keydown", (e) => {
    // Unsaved words in the description are not thrown away by Esc.
    const typing = e.target instanceof HTMLTextAreaElement && e.target.value !== selected?.alt;
    if (e.key === "Escape" && selected && !e.defaultPrevented && !typing) {
      e.preventDefault();
      deselect(true);
    }
  });

  void load(false);
}
