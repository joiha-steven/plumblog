/** Installed themes and plugins as rows (Appearance, Plugins): in the options chunk, so their text stays out of the shell. */

import type { Result } from "../api/client";
import type { ThemeInfo, ThemeList } from "../api/model.gen";
import { type Child, h } from "../dom";
import { t } from "../i18n";
import { failed, withCode } from "../ui";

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

const themeRow = (x: ThemeInfo): HTMLElement =>
  extRow({
    id: `thn-${x.name}`,
    name: x.title ?? x.name,
    ident: x.name,
    version: x.version,
    description: x.description,
    author: x.author,
    state: x.available ? null : h("div", { class: "pk-meta" }, h("span", {}, t("admin.options.theme_unloaded"))),
    end: x.active ? h("span", { class: "usr-tag" }, t("admin.options.active")) : null,
  });

/** Every theme as a row; a trailing action (switching theme) fits in the row's end slot. */
export const themeList = (themes: ThemeInfo[]): HTMLElement =>
  h(
    "section",
    { class: "sec", "aria-label": t("admin.options.themes") },
    h("h3", { class: "grp" }, t("admin.options.themes")),
    h("div", { class: "pk-list", role: "list" }, ...themes.map(themeRow)),
    h("p", { class: "hint" }, ...withCode((a) => t("admin.options.themes_add", a), { command: "blog theme push <folder>" })),
  );

/** The theme list, or its error with a Retry that asks for the list alone (the page's other content does not wait on it). */
export function themeSlot(first: Result<ThemeList>, again: () => Promise<Result<ThemeList>>): HTMLElement {
  const slot = h("div");
  const paint = (r: Result<ThemeList>): void => slot.replaceChildren(r.ok ? themeList(r.value.themes) : failed(r.error, retry));
  // The error stays until the answer replaces it.
  const retry = (): void => void again().then(paint);
  paint(first);
  return slot;
}
