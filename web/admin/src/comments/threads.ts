/** The threads view's pure parts, kept out of logic.ts: that file is in the admin shell (the lock needs it), this one only in the comments chunk. */

import type { QueueItem } from "./logic";

/** How the queue is read: one row per comment, or whole threads (a reply under its parent). */
export type View = "flat" | "threads";

/** The view in `?view=`; anything else is flat. */
export const viewOf = (search: string): View => (new URLSearchParams(search).get("view") === "threads" ? "threads" : "flat");

/** The queue path for `view`: the flat path as is, threads with `view=threads`. */
export const viewPath = (path: string, view: View): string => (view === "threads" ? `${path}&view=threads` : path);

/** Where a new reply goes in a threads list: just after the last row of its thread (the end when the thread is not shown). */
export function replySlot(rows: readonly QueueItem[], reply: QueueItem): number {
  const root = reply.parent_id ?? reply.id;
  let at = -1;
  rows.forEach((c, i) => {
    if (c.id === root || c.parent_id === root) at = i;
  });
  return at < 0 ? rows.length : at + 1;
}
