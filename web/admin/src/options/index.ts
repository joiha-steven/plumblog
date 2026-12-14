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
import { lang, loadArea, t } from "../i18n";
import { tabFromUrl, tabs } from "./tabs";
import { extRow } from "../ext-row";
import { afterPaint, chunkFailed, empty, failed, forbidden, loadingRows, sectionTop, withCode } from "../ui";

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
    { class: "sec cols", "aria-label": t("admin.options.themes") },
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
    h("div", { class: "sec cols", role: "alert" }, h("p", {}, name ? t("admin.options.unavailable", { name }) : t("admin.options.unavailable_bare")));

  // After a switch in the uploaded themes the section is drawn again; focus goes back to where the owner was.
  let refocus: string | undefined;
  const load = (): void => {
    const { top, below } = sectionTop(box, t("admin.settings.appearance"), t("admin.options.appearance_hint"));
    void (async () => {
      // The alias answers for the active theme without the theme list, so the two reads run side by
      // side (both started at boot): the list only names themes, and any theme that did not load.
      const [r, list] = await Promise.all([loadOptions(api, "", activeThemePaths() as [string, string]), getOnce<ThemeList>(api, listPath("themes"))]);
      if (!list.ok && list.error.code === "auth.forbidden") return box.replaceChildren(forbidden());
      // The list only names themes: when it fails the options still show, with the error and a Retry in its place.
      // Any other failed options read is the whole section's error, with one Retry for both reads.
      if (!r.ok && r.error.code !== "theme.unavailable") return box.replaceChildren(failed(r.error, load));
      const themes = (panel: HTMLElement): void => {
        // The uploaded themes: their own chunk, drawn under the list. A switch there changes the active theme, so the
        // whole section is read again (the Options tab's form belongs to the active theme).
        const uploaded = h("div");
        panel.append(themeSlot(list, () => api.call<ThemeList>("GET", listPath("themes"))), uploaded);
        // After the first large paint: its chunk and its list read would otherwise count against Appearance's LCP.
        afterPaint(() =>
          void Promise.all([import("../packages/index"), loadArea("packages")]).then(
            ([m]) => {
              m.mountPackages(uploaded, api, { kind: "theme", offline, focus: refocus, changed: (f) => ((refocus = f), load()) });
              refocus = undefined;
            },
            (e: unknown) => uploaded.replaceChildren(chunkFailed("uploaded themes", e, load, offline)),
          ),
        );
      };
      const settings = (panel: HTMLElement): void => {
        panel.replaceChildren(); // the loading rows `later` left
        // The form code: its own chunk, asked for with the menu's, not with this one.
        const form = import("./form");
        form.catch(() => undefined); // awaited below only when a form is drawn
        // The theme's form and the menus fail and retry apart; the form sits above the menus, its divider between them.
        const menuBox = h("div");
        // A bound theme that did not load: the default renders, but its options are not the owner's to edit.
        const one = (node: Node): void => void panel.append(node, menuBox);
        // The menus are the owner's choice, whatever the theme declares: they show even when the theme has no options.
        void import("./menu").then(
          (m) => m.mountMenus(menuBox, api, offline),
          (e: unknown) => menuBox.replaceChildren(chunkFailed("menus", e, load, offline)),
        );
        if (!r.ok) return one(unavailable(list.ok ? list.value.themes.find((x) => !x.available)?.name : undefined));
        if (r.decls.options.length === 0) return one(empty({ icon: "settings", title: t("admin.options.no_options"), hint: t("admin.options.no_options_hint") }));
        const path = `/api/v1/themes/${enc(r.decls.name)}`;
        const wait = loadingRows(3);
        // The menus join below the form once it is drawn: put under its loading rows, they would jump down when the taller form replaced them (CLS).
        panel.append(wait);
        // The form chunk, or one it loads (extra.ts), may be gone: the panel says so, the list stays.
        void form
          .then(async ({ optionsForm }) => wait.replaceWith(h("div", { class: "sec cols" }, h("h3", { class: "grp" }, t("admin.options.customize")), await optionsForm({ api, path, decls: r.decls, stored: r.stored, offline, prefix: "app", nested: true, afterSave }))))
          .catch((e: unknown) => wait.replaceWith(chunkFailed("settings form", e, load, offline)))
          .finally(() => panel.append(menuBox));
      };
      // The hidden tab's chunks and reads wait for the theme list's paint (#229), loading rows
      // standing in for a tap before then; a link to this tab fills it at once.
      const later = (panel: HTMLElement): void => {
        if (tabFromUrl(["installed", "options"]) === "options") return settings(panel);
        panel.append(loadingRows(3));
        afterPaint(() => settings(panel));
      };
      below(
        ...tabs(top, t("admin.settings.appearance"), "th", [
          { key: "installed", label: t("admin.options.tab_installed"), fill: themes },
          { key: "options", label: t("admin.options.tab_options"), fill: later },
        ]),
      );
    })().catch((e: unknown) => box.replaceChildren(chunkFailed("settings form", e, load, offline)));
  };
  load();
}
