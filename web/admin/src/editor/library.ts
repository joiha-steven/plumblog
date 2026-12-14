/**
 * The library popover: upload a new picture, or pick an item already in the library: a picture
 * (the cover takes only those) or, for the editor, also a file or video. Only the content lives
 * here; the caller opens it and inserts what is chosen (index.ts).
 */

import type { Api, ApiError, MediaItem } from "../api/client";
import { h } from "../dom";
import { icon } from "../icons";
import { t } from "../i18n";
import { errorHint } from "../ui";
import { nameOf, sizedSrc } from "../media/logic";

export interface LibraryOptions {
  api: Api;
  /** The `media.upload` permission: without it the Upload choice is not offered. */
  canUpload: boolean;
  onUpload: () => void;
  onPick: (m: MediaItem) => void;
  /** What the grid lists: pictures only (the cover), or every kind (the editor). Default: pictures. */
  kinds?: "pictures" | "all";
  /** Extensions (upper case) to list out of every kind, each shown whole: the logo's, with SVG (stored as a file). */
  types?: readonly string[];
}

/** The type label of a stored name: its extension, as the server wrote it (`guide.pdf` is `PDF`). */
export const labelOf = (src: string): string => nameOf(src).replace(/^.*\./, "").toUpperCase();

const PAGE = 12;
/** A tile is 72 CSS px wide; at 2x the smallest stored size (480) is plenty. */
const THUMB_PX = 144;

export function libraryContent(o: LibraryOptions): HTMLElement {
  let cursor: string | null = null;
  const grid = h("div", { class: "covers scroll", role: "group", "aria-label": t("admin.editor.pic.library") });
  const tail = h("div", { class: "lib-tail" });
  const root = h("div", { class: "libpop" });
  const upload = h("button", { type: "button", class: "btn", onclick: o.onUpload }, t("admin.editor.pic.upload"));
  const heading = h("p", { class: "label" }, t("admin.editor.pic.library"));
  root.append(...(o.canUpload ? [upload] : []), heading, grid, tail);

  const tile = (m: MediaItem): HTMLElement => {
    const name = nameOf(m.src);
    const label = m.alt || name;
    if (!o.types && (m.kind === "file" || m.kind === "video")) return h("button", { type: "button", "aria-label": t("admin.editor.pic.item_label", { name: label, type: labelOf(m.src) }), title: label, onclick: () => o.onPick(m) }, h("span", { class: "lib-file" }, icon(m.kind === "video" ? "video" : "posts"), h("b", {}, labelOf(m.src))));
    return h(
      "button",
      { type: "button", "aria-label": label, title: label, onclick: () => o.onPick(m) },
      // A stored size, not the original (which can be megabytes for a 72 px tile); `loading` before `src`, which starts the load.
      h("img", { loading: "lazy", src: m.kind === "file" ? m.src : sizedSrc(m, THUMB_PX), width: m.width ?? 4, height: m.height ?? 3, alt: "", ...(o.types ? { class: "lib-whole" } : {}) }),
    );
  };
  // Fixed-size tiles, so the popover does not jump when the pictures arrive.
  const placeholders = (): HTMLElement[] => Array.from({ length: 6 }, () => h("span", { class: "lib-ph", "aria-hidden": "true" }));

  const failure = (err: ApiError, retry: () => void): HTMLElement => {
    const net = err.code === "network";
    return h(
      "div",
      { class: "lib-msg", role: "alert" },
      h("p", {}, net ? t("admin.state.network_hint") : errorHint(err)),
      h("button", { type: "button", class: "btn quiet", onclick: retry }, t("admin.state.retry")),
    );
  };

  const load = async (): Promise<void> => {
    const first = cursor === null && grid.childElementCount === 0;
    const holders = first ? placeholders() : [];
    if (first) {
      grid.append(...holders);
      tail.replaceChildren(h("span", { class: "sr", role: "status" }, t("admin.state.loading")));
    } else {
      tail.replaceChildren(h("button", { type: "button", class: "btn quiet", disabled: true, "aria-busy": "true" }, t("admin.list.loading_more")));
    }
    const q = o.kinds === "all" || o.types ? { limit: PAGE } : { limit: PAGE, kind: "picture" };
    const fits = (m: MediaItem): boolean => !o.types || o.types.includes(labelOf(m.src));
    let r = await o.api.media(cursor === null ? q : { ...q, cursor });
    // A page can hold none of the types asked for: go on until one does or the library ends.
    while (o.types && r.ok && r.value.next_cursor !== null && !r.value.media.some(fits)) r = await o.api.media({ ...q, cursor: r.value.next_cursor });
    for (const p of holders) p.remove();
    if (!r.ok) {
      console.error(`editor: the picture library did not load (${r.error.code})`);
      tail.replaceChildren(failure(r.error, () => void load()));
      return;
    }
    grid.append(...r.value.media.filter(fits).map(tile));
    cursor = r.value.next_cursor;
    if (!grid.childElementCount) {
      grid.hidden = heading.hidden = true;
      tail.replaceChildren(h("p", { class: "lib-msg" }, (o.kinds === "all" ? t("admin.editor.pic.empty_all") : t("admin.editor.pic.empty"))));
    } else if (cursor !== null) {
      tail.replaceChildren(h("button", { type: "button", class: "btn quiet", onclick: () => void load() }, t("admin.list.more")));
    } else {
      tail.replaceChildren();
    }
  };
  void load();
  return root;
}
