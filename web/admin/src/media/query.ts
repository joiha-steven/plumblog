/** The library's filters and the list request (re-exported by logic.ts). screens.ts writes out the first "All" page's query itself, so the shell imports nothing from media. */

import type { MediaListQuery } from "../api/client";

export const FILTERS = ["all", "pictures", "files", "missing_alt", "unused"] as const;
export type Filter = (typeof FILTERS)[number];

/** Items asked per request; the grid is wide, so a page fills a few rows. */
export const PAGE = 24;

/** The filter in `?show=`; anything else is "all". */
export function filterOf(search: string): Filter {
  const s = new URLSearchParams(search).get("show");
  return FILTERS.find((f) => f === s) ?? "all";
}

/** The request for one page of a filter; `cursor` is the previous page's `next_cursor`. */
export function queryFor(filter: Filter, cursor: string | null): MediaListQuery {
  const q: MediaListQuery = { limit: PAGE };
  if (filter === "pictures") q.kind = "picture";
  else if (filter === "files") q.kind = "file,video";
  else if (filter === "missing_alt") {
    // A file has no picture to describe in the way the lamp means; only pictures and video are asked.
    q.missing_alt = true;
    q.kind = "picture,video";
  } else if (filter !== "all") q[filter] = true;
  if (cursor !== null) q.cursor = cursor;
  return q;
}
