/**
 * The row of an installed theme or plugin. Only Settings' lazy screens draw it, so it is kept out of ui.ts, which is in
 * the first load.
 */

import { type Child, h } from "./dom";
import { t } from "./i18n";

/**
 * One installed theme or plugin: the human name and version, the description, then the id and author on a
 * meta line; `state` (an exceptional state only) and `extra` follow. An optional trailing control sits on the name line.
 */
export function extRow(o: { id: string; name: string; ident: string; version: string | null; description: string | null; author: string | null; state?: HTMLElement | null; extra?: HTMLElement | null; end?: Child }): HTMLElement {
  return h(
    "div",
    { class: "pk ext", role: "listitem" },
    h(
      "div",
      { class: "pk-main" },
      h("div", { class: "pk-name", id: o.id }, o.name, o.version ? h("span", { class: "ext-ver" }, o.version) : null),
      o.description ? h("p", { class: "ext-desc" }, o.description) : null,
      // The id is shown only when the name line is something else (a package with no title shows its id there).
      o.ident !== o.name || o.author ? h("div", { class: "pk-meta" }, o.ident !== o.name ? h("span", { class: "ext-id" }, o.ident) : null, o.author ? h("span", {}, t("admin.options.by", { author: o.author })) : null) : null,
      o.state ?? null,
      o.extra ?? null,
    ),
    o.end ? h("div", { class: "pk-end" }, o.end) : null,
  );
}
