/**
 * The post fields the settings panel sets (tags, series, cover, excerpt) and the word goal travel with the text:
 * kept in the local draft, sent by autosave or by Update, and compared like the text, so a
 * draft is dropped only once the server holds both (docs/ARCHITECTURE.md, Admin and editor).
 * Pure; shared by index.ts, drafts.ts, sync.ts and publish.ts.
 */

import type { Post, PostSummary } from "../api/model.gen";

export interface Fields {
  /** Tag ids; the server keeps them as a set, so order never counts. */
  tags: number[];
  series_id: number | null;
  cover_media_id: number | null;
  /** The written excerpt; "" means the automatic one. */
  excerpt: string;
  /** Words the writer aims for, set from the word count; null: none. */
  word_goal: number | null;
}

/** Only the fields the writer changed against the server copy (a draft's `meta`). */
export type Meta = Partial<Fields>;

/** The editor's whole content as the server would hold it: title, Markdown, fields. */
export type Text = [title: string, markdown: string, fields: Fields];

/** The largest word goal the server takes (crates/store MAX_WORD_GOAL). */
export const MAX_GOAL = 1_000_000;

/** A new post's fields. */
export const NO_FIELDS: Fields = { tags: [], series_id: null, cover_media_id: null, excerpt: "", word_goal: null };

export const fieldsOf = (p: Pick<PostSummary, "tags" | "series_id" | "cover_media_id" | "excerpt" | "excerpt_auto"> & { word_goal?: number | null }): Fields => ({
  tags: [...p.tags],
  series_id: p.series_id,
  cover_media_id: p.cover_media_id,
  excerpt: p.excerpt_auto ? "" : p.excerpt,
  // A list row has no goal (only the full post does).
  word_goal: p.word_goal ?? null,
});

export const textOf = (p: Post): Text => [p.title, p.markdown, fieldsOf(p)];

const sorted = (a: number[]): number[] => [...new Set(a)].sort((x, y) => x - y);
const sameTags = (a: number[], b: number[]): boolean => {
  const x = sorted(a);
  const y = sorted(b);
  return x.length === y.length && x.every((v, i) => v === y[i]);
};

/** The fields that differ, with `a`'s values. */
export function diffFields(a: Fields, b: Fields): Meta {
  const d: Meta = {};
  if (!sameTags(a.tags, b.tags)) d.tags = [...a.tags];
  if (a.series_id !== b.series_id) d.series_id = a.series_id;
  if (a.cover_media_id !== b.cover_media_id) d.cover_media_id = a.cover_media_id;
  if (a.excerpt !== b.excerpt) d.excerpt = a.excerpt;
  // Fields kept before goals existed have none: the same as no goal.
  if ((a.word_goal ?? null) !== (b.word_goal ?? null)) d.word_goal = a.word_goal ?? null;
  return d;
}

export const sameFields = (a: Fields, b: Fields): boolean => Object.keys(diffFields(a, b)).length === 0;

/** `base` with a draft's changes on top; anything malformed in a stored draft is ignored. */
export function applyMeta(base: Fields, meta: Meta | undefined): Fields {
  const f: Fields = { ...base, tags: [...base.tags] };
  if (!meta) return f;
  if (Array.isArray(meta.tags) && meta.tags.every(Number.isInteger)) f.tags = [...meta.tags];
  if (meta.series_id === null || Number.isInteger(meta.series_id)) f.series_id = meta.series_id ?? null;
  if (meta.cover_media_id === null || Number.isInteger(meta.cover_media_id)) f.cover_media_id = meta.cover_media_id ?? null;
  if (typeof meta.excerpt === "string") f.excerpt = meta.excerpt;
  if (meta.word_goal === null || (Number.isInteger(meta.word_goal) && (meta.word_goal ?? 0) >= 1 && (meta.word_goal ?? 0) <= MAX_GOAL)) f.word_goal = meta.word_goal ?? null;
  return f;
}

/** Whether the server copy `b` holds exactly the editor's `a`. */
export const sameText = (a: Text, b: Text | undefined): boolean => b !== undefined && a[0] === b[0] && a[1] === b[1] && sameFields(a[2], b[2]);

/**
 * What an update sends besides the text: only the fields that differ from the server copy it is
 * conditional on (the server keeps a written excerpt across new bodies).
 */
export const fieldsInput = (cur: Fields, server: Fields): Meta => diffFields(cur, server);

/** What a create sends besides the text: every field not at a new post's default. */
export const createFields = (cur: Fields): Meta => diffFields(cur, NO_FIELDS);
