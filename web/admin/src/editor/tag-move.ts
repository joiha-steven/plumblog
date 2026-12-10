/**
 * Moving a tag chip one place (fields.ts). Its own chunk, fetched on the first move: the order
 * keys and Alt + arrows call it, so a post that never reorders tags never loads it.
 */

import { t } from "../i18n";
import { announce, shift } from "../reorder";

export interface MoveCtx {
  tags: number[];
  names: Map<number, string>;
  well: HTMLElement;
  set: (tags: number[]) => void;
  redraw: () => void;
}

/** The primary tag is whichever is first; focus stays on the key that was used (or the first one that still works). */
export function moveTag(c: MoveCtx, id: number, d: -1 | 1): void {
  const to = shift(c.tags, c.tags.indexOf(id), d);
  if (!to) return;
  c.set(to);
  c.redraw();
  const keys = c.well.querySelectorAll<HTMLElement>(`.tag[data-id="${id}"] button:not(:disabled)`);
  (c.well.querySelector<HTMLElement>(`.tag[data-id="${id}"] button[data-d="${d}"]:not(:disabled)`) ?? keys[0])?.focus();
  announce(t("admin.editor.fields.tag_moved", { name: c.names.get(id) ?? t("admin.editor.fields.tag_unknown", { id: String(id) }), n: String(to.indexOf(id) + 1), m: String(to.length) }));
}
