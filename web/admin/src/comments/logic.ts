/** The comments screen's pure parts: tabs, the request for a page, merging, actions per status, counts. No DOM. */

import type { CommentCounts, CommentQueueItem, CommentQueuePage, CommentStatus, PostStatus, Role } from "../api/model.gen";
import { PERMISSION_ROLES } from "../api/model.gen";

/** The tabs, in the order shown; Pending is the one a moderator comes for. */
export const TABS = ["pending", "approved", "spam", "trashed"] as const satisfies readonly CommentStatus[];
export type Tab = (typeof TABS)[number];

/** Rows asked per request. */
export const PAGE = 20;

/**
 * A queue row as the screen reads it. `post_url` is null while the post is not public (the title
 * is then shown without a link, with the post's status beside it).
 */
export type QueueItem = Omit<CommentQueueItem, "post_url" | "post_status"> & { post_url: string | null; post_status: PostStatus | null };
export type QueuePage = Omit<CommentQueuePage, "comments"> & { comments: QueueItem[] };

/** What a button does: a status to move to, or delete for good. */
export type Action = "approved" | "spam" | "trashed" | "delete";

/** The tab in `?status=`; anything else is Pending. */
export function tabOf(search: string): Tab {
  const s = new URLSearchParams(search).get("status");
  return TABS.find((x) => x === s) ?? "pending";
}

/** How the queue is read: one row per comment, or whole threads (a reply under its parent). */
export type View = "flat" | "threads";

/** The view in `?view=`; anything else is flat. */
export const viewOf = (search: string): View => (new URLSearchParams(search).get("view") === "threads" ? "threads" : "flat");

/** The path for one page of a tab; `cursor` is the previous page's `next_cursor`. */
export function queuePath(tab: Tab, cursor: string | null, view: View = "flat"): string {
  const q = new URLSearchParams({ status: tab, limit: String(PAGE) });
  if (view === "threads") q.set("view", "threads");
  if (cursor !== null) q.set("cursor", cursor);
  return `/api/v1/comments/queue?${q}`;
}

/** `rows` plus a page's rows, skipping any already shown (a row can slide across a page edge). */
export function mergePage(rows: readonly QueueItem[], page: QueuePage): QueueItem[] {
  const seen = new Set(rows.map((c) => c.id));
  return [...rows, ...page.comments.filter((c) => !seen.has(c.id))];
}

/**
 * The buttons offered per tab, first is the main one. Delete only where the comment is already
 * out of sight: spam and trash. An approved comment is hidden with Spam or Trash, never deleted outright.
 */
export function actionsFor(tab: Tab): readonly Action[] {
  switch (tab) {
    case "pending":
      return ["approved", "spam", "trashed"];
    case "approved":
      return ["spam", "trashed"];
    case "spam":
      return ["approved", "trashed", "delete"];
    case "trashed":
      return ["approved", "delete"];
  }
}

/** Where a new reply goes in a threads list: just after the last row of its thread (the end when the thread is not shown). */
export function replySlot(rows: readonly QueueItem[], reply: QueueItem): number {
  const root = reply.parent_id ?? reply.id;
  let at = -1;
  rows.forEach((c, i) => {
    if (c.id === root || c.parent_id === root) at = i;
  });
  return at < 0 ? rows.length : at + 1;
}

/** Whether `role` may moderate; the server decides in the end. */
export const canModerate = (role: Role): boolean => PERMISSION_ROLES["comment.moderate"].includes(role);

/** Whether a count sits at the server's cap, which means "that many or more", not an exact number. */
export const atCap = (n: number, cap: number): boolean => cap > 0 && n >= cap;

/** `over` (e.g. "999+") when `n` is at the cap, else the number. */
export const countText = (n: number, cap: number, over: string): string => (atCap(n, cap) ? over : String(n));

/**
 * The counts after one comment leaves `from` for `to` (`null`: it was deleted). Never below zero.
 * A count at the cap stays there: "or more" does not shrink or grow by one comment.
 */
export function moveCount(c: CommentCounts, from: Tab, to: Tab | null): CommentCounts {
  const next = { ...c };
  if (!atCap(c[from], c.cap)) next[from] = Math.max(0, c[from] - 1);
  if (to !== null && !atCap(c[to], c.cap)) next[to] += 1;
  return next;
}

/** The number the nav badge shows: nothing at zero or unknown, `over` at the cap. */
export const badgeText = (pending: number | undefined, cap = 0, over = ""): string => (!pending ? "" : countText(pending, cap, over));
