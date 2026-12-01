/**
 * Small parts of the settings panel's post fields (fields.ts): the excerpt's placeholder, height
 * and length counter, and the text for a save refused over one field (sync.ts and publish.ts
 * share it). Tested by admin-test. Tag matching lives with the tag picker (tags/logic.ts).
 */

import type { ApiError } from "../api/client";
import { t } from "../i18n";

/** The server's cap on a written excerpt (MAX_EXCERPT in crates/worker/src/api/v1/posts.rs). */
export const EXCERPT_MAX = 1000;
/** The excerpt's length is shown from here on, so the cap never comes as a surprise. */
export const EXCERPT_COUNT_FROM = 900;

/**
 * What a save refused over one post field says, naming the field in plain words, or undefined
 * when the refusal is not about one of them (the caller's generic line). A series, cover or tag
 * deleted elsewhere is named by the Worker as `series_id`, `cover_media_id` or `tags`.
 */
export function fieldSaveError(e: ApiError): string | undefined {
  if (e.field === "tags") return t("admin.editor.fields.tags_gone");
  // While multilang is off a post may only be in the site's main language.
  if (e.code === "post.multilang_off") return t("error.post.multilang_off");
  if (e.code !== "input.invalid") return undefined;
  if (e.field === "series_id") return t("admin.editor.fields.save_series");
  if (e.field === "cover_media_id") return t("admin.editor.fields.save_cover");
  if (e.field === "excerpt") return t("admin.editor.fields.save_excerpt");
  return undefined;
}

/** The excerpt field's placeholder: the server's automatic excerpt, else a generic line (a new post, an empty body). */
export const excerptPlaceholder = (auto: string, generic: string): string => (auto.trim() ? auto : generic);

/**
 * Lines the excerpt field shows for content `contentPx` tall at `linePx` per line: whole lines,
 * 3 to 8. `scrollHeight` is rounded to a whole pixel, so up to 1 px over is not another line.
 */
export const excerptLines = (contentPx: number, linePx: number): number => Math.min(8, Math.max(3, Math.ceil((contentPx - 1) / linePx)));
