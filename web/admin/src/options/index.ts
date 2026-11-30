/**
 * Settings > Appearance: a form generated from the active theme's option declarations (form.ts).
 * Its own lazy chunk, loaded by settings.ts, and kept under one TCP window (see plugins.ts):
 * Plugins lives apart. Nothing here knows a theme.
 */

import type { Api, ApiError } from "../api/client";
import type { OptionDeclarations, ThemeList } from "../api/model.gen";
import { h } from "../dom";
import { activeThemePaths, getOnce, listPath } from "../early";
import { lang, t } from "../i18n";
import { chunkFailed, empty, failed, forbidden, sectionTop } from "../ui";
import { themeSlot } from "./ext";
import { optionsForm } from "./form";

// The Plugins screen reaches the form code through this chunk, as its own chunk is kept small.
export { explain, optionsForm } from "./form";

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
      below(themes, h("div", { class: "sec" }, h("h3", { class: "grp" }, t("admin.options.customize")), await optionsForm({ api, path, decls: r.decls, stored: r.stored, offline, prefix: "app", nested: true, afterSave })));
    })().catch((e: unknown) => box.replaceChildren(chunkFailed("settings form", e, load, offline)));
  };
  load();
}
