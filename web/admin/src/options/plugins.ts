/**
 * Settings > Plugins: the plugin list and each plugin's options form. Apart from index.ts so that
 * Appearance, the page people open far more often, does not download this code: its chunk stays
 * small enough to arrive in one round trip on a slow link. The form code is reached through the
 * index chunk, loaded beside this one.
 */

import type { Api } from "../api/client";
import type { PluginInfo, PluginList } from "../api/model.gen";
import { h } from "../dom";
import { getOnce, listPath } from "../early";
import { t } from "../i18n";
import { seg } from "../seg";
import { chunkFailed, empty, extRow, failed, forbidden, loadingRows, sectionTop, withCode } from "../ui";

const core = (): Promise<typeof import("./index")> => import("./index");

const enc = encodeURIComponent;

export function mountPlugins(box: HTMLElement, api: Api, offline: () => boolean): void {
  const load = (): void => {
    // The heading settings.ts drew stays; only what is under it changes.
    const { below } = sectionTop(box, t("admin.settings.plugins"), t("admin.options.plugins_hint"));
    void getOnce<PluginList>(api, listPath("plugins")).then((r) => {
      if (!r.ok) return box.replaceChildren(r.error.code === "auth.forbidden" ? forbidden() : failed(r.error, load));
      if (r.value.plugins.length === 0) {
        return below(empty({ icon: "settings", title: t("admin.options.plugins_none"), hint: t("admin.options.plugins_none_hint") }), pluginsHint());
      }
      below(...pluginList(api, r.value.plugins, offline));
    });
  };
  load();
}

const pluginsHint = (): HTMLElement => h("p", { class: "hint" }, ...withCode((a) => t("admin.options.plugins_add", a), { folder: "plugins/", command: "blog deploy" }));

function pluginList(api: Api, plugins: PluginInfo[], offline: () => boolean): HTMLElement[] {
  const switches: { sw: HTMLInputElement; busy: boolean; p: PluginInfo }[] = [];
  const rows = plugins.map((p) => {
    const state = h("span", { id: `plg-state-${p.name}` });
    const err = h("span", { class: "err", role: "alert" });
    err.hidden = true;
    const sw = h("input", { class: "sw", type: "checkbox", role: "switch", checked: p.enabled, "aria-labelledby": `plg-${p.name}`, "aria-describedby": state.id });
    const me = { sw, busy: false, p };
    switches.push(me);
    const paint = (): void => {
      state.textContent = !p.available ? t("admin.options.plugin_removed") : p.enabled ? t("admin.options.on") : p.disabled_reason ? t("admin.options.plugin_reason", { reason: p.disabled_reason }) : t("admin.options.off");
    };
    paint();
    sw.addEventListener("change", () => {
      void (async () => {
        const want = sw.checked;
        me.busy = true;
        err.hidden = true;
        follow();
        const r = await api.call<undefined>("PUT", `/api/v1/plugins/${enc(p.name)}`, { enabled: want });
        me.busy = false;
        if (r.ok) {
          p.enabled = want;
          p.disabled_reason = null;
        } else {
          sw.checked = !want;
          // The reason lives in the form chunk; if that is gone too, the plain line still says it.
          const why = await core().then((c) => c.explain(r.error), (e: unknown) => (console.error("admin: plugin form code failed to load", e), ""));
          err.textContent = `${t("admin.options.plugin_failed", { name: p.name })} ${why}`.trim();
          err.hidden = false;
        }
        paint();
        follow();
      })();
    });
    return extRow({ id: `plg-${p.name}`, name: p.name, version: p.version, description: p.description, author: p.author, state, extra: err, end: h("label", { class: "sw-hit" }, sw) });
  });
  // A switch cannot be flipped while its write is out or the connection is down.
  let seen = false;
  const follow = (): void => {
    if (list.isConnected) seen = true;
    else if (seen) {
      removeEventListener("online", follow);
      removeEventListener("offline", follow);
      return;
    }
    // A plugin removed from the build can be switched off if it is stored on, never back on (the API answers 404).
    for (const s of switches) s.sw.disabled = s.busy || offline() || (!s.p.available && !s.p.enabled);
  };
  addEventListener("online", follow);
  addEventListener("offline", follow);

  const list = h("section", { class: "sec", "aria-label": t("admin.settings.plugins") }, h("div", { class: "pk-list", role: "list" }, ...rows), pluginsHint());
  const panel = h("div", { role: "group" });
  const cache = new Map<string, HTMLElement>();
  const show = (name: string): void => {
    panel.setAttribute("aria-label", t("admin.options.plugin_options", { name }));
    const shown = cache.get(name);
    if (shown) return panel.replaceChildren(shown);
    panel.replaceChildren(loadingRows(3));
    const fail = (e: unknown): void => {
      if (panel.getAttribute("aria-label") === t("admin.options.plugin_options", { name })) panel.replaceChildren(chunkFailed("plugin options", e, () => show(name), offline));
    };
    void core().then(({ loadOptions, optionsForm }) => loadOptions(api, `/api/v1/plugins/${enc(name)}`).then(async (r) => {
      let node: HTMLElement;
      if (!r.ok) node = r.error.code === "store.not_found" ? h("p", { class: "hint" }, t("admin.options.plugin_missing")) : failed(r.error, () => show(name));
      else if (r.decls.options.length === 0) node = h("p", { class: "hint" }, t("admin.options.plugin_no_options"));
      else node = await optionsForm({ api, path: `/api/v1/plugins/${enc(name)}`, decls: r.decls, stored: r.stored, offline, prefix: `plg-${name}` });
      // Only a form is kept: a failure is tried again on the next visit.
      if (r.ok) cache.set(name, node);
      if (panel.getAttribute("aria-label") === t("admin.options.plugin_options", { name })) panel.replaceChildren(node);
    })).catch(fail);
  };
  // A plugin removed from the build has no declarations to show.
  const names = plugins.filter((p) => p.available).map((p) => p.name);
  const first = names[0] ?? "";
  if (first) show(first);
  follow();
  const picker = names.length > 1 ? seg(t("admin.options.plugin_pick"), names, first, (n) => n, show) : null;
  return [list, picker ? h("div", { class: "sec" }, picker) : null, first ? panel : null].filter((x): x is HTMLElement => x !== null);
}
