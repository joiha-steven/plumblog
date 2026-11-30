/**
 * Settings > Appearance: a form generated from the active theme's option declarations (form.ts).
 * Its own lazy chunk, loaded by settings.ts, and kept under one TCP window (see plugins.ts):
 * Plugins lives apart. Nothing here knows a theme.
 */

import type { Api, ApiError } from "../api/client";
import type { OptionDeclarations, ThemeList } from "../api/model.gen";
import { h } from "../dom";
import { activeThemePaths, getOnce } from "../early";
import { lang, t } from "../i18n";
import { seg } from "../seg";
import { empty, failed, loadingRows, secHeader } from "../ui";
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

export function mountAppearance(box: HTMLElement, api: Api, offline: () => boolean): void {
  const unavailable = (name: string): HTMLElement =>
    h("div", { class: "sec", role: "alert" }, h("h2", {}, t("admin.settings.appearance")), h("p", {}, t("admin.options.unavailable", { name })));

  const load = (): void => {
    // The heading and intro need no data. settings.ts already drew them: keep that very node, since
    // a new equal-size element drawn later would become the LCP and wait on the two dependent
    // requests (themes, then its declarations). The theme line joins when known.
    const early = box.firstElementChild?.matches("header.sec") ? box.firstElementChild : null;
    const top = early ?? secHeader(t("admin.settings.appearance"), t("admin.options.appearance_hint"));
    if (!early) box.replaceChildren(top, loadingRows(3));
    /** Everything under the kept heading is replaced; the heading itself is not. */
    const below = (...nodes: Node[]): void => {
      while (top.nextSibling) top.nextSibling.remove();
      top.after(...nodes);
    };
    void (async () => {
      // The alias answers for the active theme without the theme list: one request fewer, and no
      // answer to wait for before the next (the list is only read to name a theme that did not load).
      const r = await loadOptions(api, "", activeThemePaths() as [string, string]);
      if (!r.ok) {
        if (r.error.code !== "theme.unavailable") return box.replaceChildren(failed(r.error, load));
        // A bound theme that did not load: the default renders, but its options are not the owner's to edit.
        const list = await api.call<ThemeList>("GET", "/api/v1/themes");
        return box.replaceChildren(unavailable(list.ok ? (list.value.themes.find((x) => !x.available)?.name ?? "") : ""));
      }
      const path = `/api/v1/themes/${enc(r.decls.name)}`;
      const v = r.decls.version;
      top.append(h("p", { class: "hint" }, v ? t("admin.options.theme_line", { name: r.decls.name, version: v }) : t("admin.options.theme_line_bare", { name: r.decls.name })));
      if (r.decls.options.length === 0) {
        return below(empty({ icon: "settings", title: t("admin.options.no_options"), hint: t("admin.options.no_options_hint") }));
      }
      below(await optionsForm({ api, path, decls: r.decls, stored: r.stored, offline, prefix: "app" }));
    })();
  };
  load();
}
