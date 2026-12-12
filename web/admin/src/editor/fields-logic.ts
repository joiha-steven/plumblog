/**
 * Pure parts of the settings panel's post fields (fields.ts): the excerpt's placeholder and its
 * height in whole lines. Tested by admin-test. Tag matching lives with the tag picker (tags/logic.ts).
 */

/** The excerpt field's placeholder: the server's automatic excerpt, else a generic line (a new post, an empty body). */
export const excerptPlaceholder = (auto: string, generic: string): string => (auto.trim() ? auto : generic);

/**
 * Lines the excerpt field shows for content `contentPx` tall at `linePx` per line: whole lines,
 * 3 to 8. `scrollHeight` is rounded to a whole pixel, so up to 1 px over is not another line.
 */
export const excerptLines = (contentPx: number, linePx: number): number => Math.min(8, Math.max(3, Math.ceil((contentPx - 1) / linePx)));
