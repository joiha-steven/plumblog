/**
 * The posts list's strip of drafts kept on this device. Its own chunk, fetched beside the list's data and `drafts.ts` (it
 * takes the reader as an argument, so the two load in parallel, not one after the other): out of the shell, which every
 * page loads (#229).
 */

import { h } from "../dom";
import { t } from "../i18n";
import { HREF, editHref } from "../router";
import type { DraftEntry } from "./drafts";

/** Where a kept draft opens: its post, or the editor with the draft id that finds it again (the posts list's strip lives here, not in the shell: only this chunk is fetched beside the list's data). */
const draftHref = (d: DraftEntry): string => (d.post !== undefined ? editHref(d.post) : `${HREF.new}?draft=${d.newId ?? ""}`);

/** Drafts kept only in this browser, as the strip's content; none (or a failed read, logged) draws nothing. */
export function deviceStrip(user: number, source: (user: number) => Promise<DraftEntry[]>, ago: (ms: number) => string): Promise<HTMLElement[]> {
  return source(user).then(
    (all) => {
      const kept = all.slice(0, 3);
      if (!kept.length) return [];
      const items = kept.map((d) =>
        h(
          "a",
          { class: "row", href: draftHref(d) },
          h("div", { class: "row-main" }, h("span", { class: "row-title" }, d.title || t("admin.posts.untitled")), h("span", { class: "row-ex" }, t("admin.list.device_kept", { when: ago(d.savedAt) }))),
        ),
      );
      return [h("h2", { class: "cap dev-label" }, t("admin.list.device_title")), h("div", { class: "rows" }, ...items)];
    },
    (e: unknown) => {
      console.error("admin: reading drafts kept on this device failed", e);
      return [];
    },
  );
}
