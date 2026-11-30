/**
 * Settings > Appearance: a form generated from the active theme's option declarations (form.ts).
 * Its own lazy chunk, loaded by settings.ts, and kept under one TCP window (see plugins.ts):
 * Plugins lives apart, and the form code is its own chunk, asked for when this one runs: the theme
 * list (the page's largest paint) is drawn without it. Nothing here knows a theme.
 */

import type { Api, ApiError, Result } from "../api/client";
import type { OptionDeclarations, ThemeInfo, ThemeList } from "../api/model.gen";
import { h } from "../dom";
import { activeThemePaths, getOnce, listPath } from "../early";
import { lang, t } from "../i18n";
import { chunkFailed, empty, extRow, failed, forbidden, loadingRows, sectionTop, withCode } from "../ui";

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
const themeList = (themes: ThemeInfo[]): HTMLElement =>
  h(
    "section",
    { class: "sec", "aria-label": t("admin.options.themes") },
    h("h3", { class: "grp" }, t("admin.options.themes")),
    h("div", { class: "pk-list", role: "list" }, ...themes.map(themeRow)),
    h("p", { class: "hint" }, ...withCode((a) => t("admin.options.themes_add", a), { command: "blog theme push <folder>" })),
  );

/** The theme list, or its error with a Retry that asks for the list alone (the page's other content does not wait on it). */
function themeSlot(first: Result<ThemeList>, again: () => Promise<Result<ThemeList>>): HTMLElement {
  const slot = h("div");
  const paint = (r: Result<ThemeList>): void => slot.replaceChildren(r.ok ? themeList(r.value.themes) : failed(r.error, retry));
  // The error stays until the answer replaces it.
  const retry = (): void => void again().then(paint);
  paint(first);
  return slot;
}

const enc = encodeURIComponent;

/** Declarations and stored values of one theme or plugin, or the error that stopped either. */
export async function loadOptions(api: Api, path: string, [declarations, values] = [`${path}/declarations?lang=${enc(lang())}`, `${path}/options`]): Promise<{ ok: true; decls: OptionDeclarations; stored: Record<string, unknown> } | { ok: false; error: ApiError }> {
  const [d, s] = await Promise.all([getOnce<OptionDeclarations>(api, declarations), getOnce<{ options: Record<string, unknown> }>(api, values)]);
  if (!d.ok) return d;
  if (!s.ok) return s;
  return { ok: true, decls: d.value, stored: s.value.options ?? {} };
}

// --- Appearance ---

/** `afterSave`: settings.ts redraws the PNG icons, which carry the theme's colors (its chunk has that code, this one stays small). */
export function mountAppearance(box: HTMLElement, api: Api, offline: () => boolean, afterSave?: (status: HTMLElement) => void): void {
  const unavailable = (name?: string): HTMLElement =>
    h("div", { class: "sec", role: "alert" }, h("h2", {}, t("admin.settings.appearance")), h("p", {}, name ? t("admin.options.unavailable", { name }) : t("admin.options.unavailable_bare")));

  const load = (): void => {
    const { below } = sectionTop(box, t("admin.settings.appearance"), t("admin.options.appearance_hint"));
    void (async () => {
      // The alias answers for the active theme without the theme list, so the two reads run side by
      // side (both started at boot): the list only names themes, and any theme that did not load.
      // The form code: its own chunk, kept off the largest paint's path (measured: fetched beside
      // this one at boot it delayed the theme list on a slow link).
      const form = import("./form");
      form.catch(() => undefined); // awaited below only when a form is drawn
      const [r, list] = await Promise.all([loadOptions(api, "", activeThemePaths() as [string, string]), getOnce<ThemeList>(api, listPath("themes"))]);
      if (!list.ok && list.error.code === "auth.forbidden") return box.replaceChildren(forbidden());
      // The list only names themes: when it fails the form still shows, with the error and a Retry in its place.
      const themes = themeSlot(list, () => api.call<ThemeList>("GET", listPath("themes")));
      // A bound theme that did not load: the default renders, but its options are not the owner's to edit.
      if (!r.ok && r.error.code === "theme.unavailable") {
        return box.replaceChildren(unavailable(list.ok ? list.value.themes.find((x) => !x.available)?.name : undefined), themes);
      }
      if (!r.ok) return box.replaceChildren(failed(r.error, load));
      const path = `/api/v1/themes/${enc(r.decls.name)}`;
      if (r.decls.options.length === 0) {
        return below(themes, empty({ icon: "settings", title: t("admin.options.no_options"), hint: t("admin.options.no_options_hint") }));
      }
      below(themes, loadingRows(3));
      const { optionsForm } = await form;
      below(themes, h("div", { class: "sec" }, h("h3", { class: "grp" }, t("admin.options.customize")), await optionsForm({ api, path, decls: r.decls, stored: r.stored, offline, prefix: "app", nested: true, afterSave })));
    })().catch((e: unknown) => box.replaceChildren(chunkFailed("settings form", e, load, offline)));
  };
  load();
}
