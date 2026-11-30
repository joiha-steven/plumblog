/**
 * The editor's starting state from the stored draft and the server copy (drafts.ts keeps the
 * storage; this lives apart so the admin shell, which lists and clears drafts, does not carry
 * the post-field comparison of meta.ts). Loaded by index.ts only.
 */

import type { Post } from "../api/model.gen";
import type { Draft, EdState } from "./drafts";
// .ts: tests load this module in node as is.
import { type Fields, NO_FIELDS, type Text, applyMeta, fieldsOf, sameText, textOf } from "./meta.ts";

/**
 * A stored draft's whole text: its fields are the server copy's (`post`, or a new post's
 * defaults) with the draft's changes on top, the same base the editor saved them against.
 */
export const draftText = (d: Pick<Draft, "title" | "body" | "meta">, post: Post | undefined): Text => [d.title, d.body, draftFields(d, post)];
export const draftFields = (d: Pick<Draft, "meta"> | undefined, post: Post | undefined): Fields => applyMeta(post ? fieldsOf(post) : NO_FIELDS, d?.meta);

/**
 * The draft is the writer's latest text (fields included), unless the server copy moved on since
 * the version the draft started from (its `updated_at` for drafts that do not know the version):
 * then both exist, nothing is sent (`hold`) and the writer chooses (never a silent pick).
 */
export function startState(key: string, local: Draft | undefined, post: Post | undefined): { st: EdState; fromLocal: boolean; serverMoved: boolean } {
  const same = local !== undefined && post !== undefined && sameText(draftText(local, post), textOf(post));
  const fromLocal = local !== undefined && !same;
  const serverMoved =
    fromLocal && post !== undefined && (local.version === undefined ? local.base !== post.updated_at : local.version !== post.version);
  const st: EdState = {
    key,
    base: fromLocal ? local.base : (post?.updated_at ?? null),
    // Until the writer picks, the draft keeps the version it started from, so a reload still
    // sees the server copy as moved and asks again (only the pick, index.ts adopt, changes it).
    version: serverMoved ? local?.version : post?.version,
    rev: local?.rev ?? 0,
    paused: false,
    hold: serverMoved,
    server: post && textOf(post),
    q: Promise.resolve(),
  };
  return { st, fromLocal, serverMoved };
}
