/**
 * Settings > Plugins: the plugin list and each plugin's options form. Apart from index.ts so that
 * Appearance, the page people open far more often, does not download this code: its chunk stays
 * small enough to arrive in one round trip on a slow link. The form code (form.ts) and the options
 * reader (index.ts) are loaded when a plugin's options are first opened.
 */

import type { Api } from "../api/client";
import type { PluginInfo, PluginList } from "../api/model.gen";
import { h } from "../dom";
import { getOnce, listPath } from "../early";
import { answerInRow, busyText, deployFailure, offReason, retryKey, serverBlock, wantsToken } from "../packages/server";
import { loadArea, t } from "../i18n";
import { seg } from "../seg";
import { tabs } from "./tabs";
import { extRow } from "../ext-row";
import { afterPaint, chunkFailed, empty, failed, forbidden, loadingRows, sectionTop, withCode } from "../ui";

/** The form code and the options reader, each in its own chunk (loaded on first use, then cached). */
const core = () => Promise.all([import("./index"), import("./form")]).then(([i, f]) => ({ loadOptions: i.loadOptions, optionsForm: f.optionsForm, explain: f.explain }));

const enc = encodeURIComponent;

/** `canManage`: the signed-in role holds plugin.manage; without it the list is read-only and no options form is drawn. */
export function mountPlugins(box: HTMLElement, api: Api, offline: () => boolean, canManage = true): void {
  // After a switch in the uploaded plugins the section is drawn again, so the switch list shows the plugin that just
  // became active; focus goes back to where the owner was.
  let refocus: string | undefined;
  // Set once the uploaded plugins are drawn: their Remove follows the switches above.
  let follows = (): void => undefined;
  // The switch list, drawn again from what the server says now.
  let reshow = (): void => undefined;
  const load = (): void => {
    // The uploaded plugins: their own chunk, drawn under the list, only for a role that can manage them (others get a 403 there).
    const uploaded = h("div");
    const mountUploaded = (plugins: PluginInfo[]): void => {
      if (!canManage) return;
      // After the first large paint, as Appearance does: the chunk and its list read stay out of the way of the LCP.
      afterPaint(() =>
        void Promise.all([import("../packages/index"), loadArea("packages")]).then(
          ([m]) => {
            const switched = (name: string): boolean => plugins.some((p) => p.name === name && p.enabled);
            const recheck = async (name: string): Promise<boolean | undefined> => {
              const now = await api.call<PluginList>("GET", listPath("plugins"));
              const row = now.ok ? now.value.plugins.find((p) => p.name === name) : undefined;
              const mine = plugins.find((p) => p.name === name);
              if (row && mine) Object.assign(mine, row);
              reshow();
              return now.ok ? Boolean(row?.enabled) : undefined;
            };
            follows = m.mountPackages(uploaded, api, { kind: "plugin", offline, switched, recheck, focus: refocus, changed: (f) => ((refocus = f), load()) });
            refocus = undefined;
          },
          (e: unknown) => uploaded.replaceChildren(chunkFailed("uploaded plugins", e, load, offline)),
        ),
      );
    };
    // The heading settings.ts drew stays; only what is under it changes.
    const { top, below } = sectionTop(box, t("admin.settings.plugins"), t("admin.options.plugins_hint"));
    void getOnce<PluginList>(api, listPath("plugins")).then((r) => {
      if (!r.ok) return box.replaceChildren(r.error.code === "auth.forbidden" ? forbidden() : failed(r.error, load));
      if (r.value.plugins.length === 0) {
        mountUploaded([]);
        return below(empty({ icon: "settings", title: t("admin.options.plugins_none"), hint: t("admin.options.plugins_none_hint") }), pluginsHint(), uploaded);
      }
      const list = pluginList(api, r.value.plugins, offline, canManage, () => follows());
      reshow = list.reshow;
      // Without plugin.manage there is nothing to set: the list alone, no tabs.
      if (!canManage) return below(list);
      mountUploaded(r.value.plugins);
      below(
        ...tabs(top, t("admin.settings.plugins"), "pk", [
          { key: "installed", label: t("admin.options.tab_installed"), fill: (p) => p.append(list, uploaded) },
          { key: "options", label: t("admin.options.tab_options"), fill: (p) => p.append(...pluginSettings(api, r.value.plugins, offline)) },
        ]),
      );
    });
  };
  load();
}

/**
 * The weekly backup's status line on its row (backup/index.ts, its own chunk), drawn after the first paint
 * and again after each switch; empty while the plugin is off. Null for any other plugin.
 */
function backupNote(api: Api, p: PluginInfo, canManage: boolean): ((() => void) & { el: HTMLElement }) | null {
  if (p.name !== "weekly-backup" || !canManage) return null;
  const el = h("div", { "aria-live": "polite" });
  el.hidden = true;
  const draw = (): void => {
    if (!p.enabled) {
      el.hidden = true;
      el.replaceChildren();
      return;
    }
    void Promise.all([import("../backup/index"), loadArea("backup")]).then(([m]) => m.mountNote(el, api)).catch((e: unknown) => console.error("admin: the backup status code failed to load", e));
  };
  afterPaint(draw);
  return Object.assign(draw, { el });
}

const pluginsHint = (): HTMLElement => h("p", { class: "hint" }, ...withCode((a) => t("admin.options.plugins_add", a), { folder: "plugins/", command: "blog deploy" }));

interface Switch {
  sw: HTMLInputElement;
  busy: boolean;
  p: PluginInfo;
}

/** The background part's line under the row: why it does not run, that it is being deployed, or when it starts. */
function serverLine({ p, busy }: Switch): string {
  const s = p.server;
  if (!s) return "";
  if (s.locked) return t("admin.options.server_paid");
  if (s.problem) return s.problem === "api" ? t("admin.options.server_api") : t("admin.options.server_invalid");
  if (busy) return busyText();
  return s.first && !p.enabled ? t("admin.options.server_after_on") : "";
}

/**
 * A switch-off that stood while its redeploy failed (decision 2026-12-14-plugin-off-always-works): the plugin no longer
 * runs, as the blog sends nothing to a part that is off, but the background Worker keeps its code until a deploy works.
 * Said once, in `err`: as the error, with Retry (which redeploys only) in `slot`; or plainly when the token prompt
 * goes there, which shows the refusal itself.
 */
function offLeft(api: Api, slot: HTMLElement, err: HTMLElement, name: string, offline: () => boolean, code: string, token?: string): void {
  const again = (pasted?: string): void => {
    slot.replaceChildren();
    void api.call<unknown>("POST", "/api/v1/plugins/jobs/deploy", pasted ? { token: pasted } : {}).then(
      (r) => (r.ok ? (err.hidden = true) : offLeft(api, slot, err, name, offline, r.error.code, pasted)),
      (e: unknown) => (console.error("admin: the plugin Worker redeploy failed unexpectedly", e), offLeft(api, slot, err, name, offline, "internal", pasted)),
    );
  };
  const say = (tone: "auth-alert" | "hint", ...words: string[]): void => {
    err.className = tone;
    err.textContent = words.filter(Boolean).join(" ");
    err.hidden = false;
  };
  const off = t("admin.options.plugin_off_left", { name });
  const failed = (): void => (say("auth-alert", off, offReason(code)), retryKey(slot, () => again(token)));
  if (!wantsToken(code)) return failed();
  say("hint", off);
  void answerInRow(slot, api, code, offline, again, token)?.catch((e: unknown) => (console.error("admin: the token prompt failed to load", e), failed()));
}

/** One plugin's row with its switch; `follow` sets every switch's disabled state again. */
function pluginRow(api: Api, me: Switch, offline: () => boolean, canManage: boolean, follow: () => void): HTMLElement {
  const { p, sw } = me;
  // Only the exceptional states get a line; on/off is the switch itself.
  const state = h("div", { class: "pk-meta", id: `pks-${p.name}` });
  const err = h("div", { class: "err", role: "alert" });
  err.hidden = true;
  // Where a change that needs the Cloudflare token asks for it.
  const prompt = h("div", { class: "pk-token" });
  const note = backupNote(api, p, canManage);
  const paint = (): void => {
    // disabled_reason is free text from storage: never shown, only its presence.
    // A missing Worker binding (plugin.toml `requires`) keeps it inactive even when on.
    const line = !p.available
      ? t("admin.options.plugin_removed")
      : p.missing.length
        ? t("admin.options.plugin_inactive")
        : !p.enabled && p.disabled_reason
          ? t("admin.options.plugin_auto_off")
          : "";
    const lines = [line, serverLine(me)].filter(Boolean);
    state.replaceChildren(...lines.map((text) => h("span", {}, text)));
    state.hidden = !lines.length;
    if (lines.length) sw.setAttribute("aria-describedby", state.id);
    else sw.removeAttribute("aria-describedby");
  };
  paint();
  const change = async (want: boolean, token?: string): Promise<void> => {
    me.busy = true;
    sw.checked = want;
    err.hidden = true;
    err.className = "err";
    prompt.replaceChildren();
    follow();
    paint();
    const r = await api.call<{ redeploy?: { error?: string } } | undefined>("PUT", `/api/v1/plugins/${enc(p.name)}`, { enabled: want, ...(token ? { token } : {}) });
    me.busy = false;
    if (r.ok) {
      p.enabled = want;
      p.disabled_reason = null;
      // The jobs Worker exists now, so the line about the first install goes.
      if (p.server && want) p.server.first = false;
      note?.();
      const left = r.value?.redeploy?.error;
      if (left) offLeft(api, prompt, err, p.title ?? p.name, offline, left, token);
    } else {
      // The server may have kept part of it (a disable stays off while its marker is still to
      // remove): show the row as it now reports, or the old state if that cannot be read.
      const now = await api.call<PluginList>("GET", listPath("plugins"));
      const row = now.ok ? now.value.plugins.find((x) => x.name === p.name) : undefined;
      if (row) Object.assign(p, row);
      sw.checked = row ? row.enabled : !want;
      const inRow = p.server ? answerInRow(prompt, api, r.error.code, offline, (pasted) => void change(want, pasted), token) : null;
      if (inRow) {
        await inRow.catch((e: unknown) => {
          console.error("admin: the token prompt failed to load", e);
          err.textContent = deployFailure(r.error.code);
          err.hidden = false;
        });
      } else {
        // The reason lives in the form chunk; if that is gone too, the plain line still says it.
        // A failed redeploy of the background part is undone by the server: said as that, not as a Cloudflare error.
        const why = p.server && r.error.code.startsWith("update.") ? deployFailure(r.error.code) : await core().then((c) => c.explain(r.error), (e: unknown) => (console.error("admin: plugin form code failed to load", e), ""));
        const lead = r.error.code === "plugin.cleanup_pending" ? "" : t("admin.options.plugin_failed", { name: p.title ?? p.name });
        err.textContent = `${lead} ${why}`.trim();
        err.hidden = false;
      }
    }
    paint();
    follow();
  };
  // Someone else's code: said and asked before the switch goes on. Until the yes it shows what it is, off.
  const consent = (): void => {
    sw.checked = false;
    void Promise.all([import("../packages/consent"), loadArea("packages")]).then(
      ([m]) => m.askSwitchOn(hit, p.title ?? p.name, p.server !== null, () => void change(true), () => sw.focus()),
      (e: unknown) => {
        console.error("admin: the question before an uploaded plugin runs failed to load", e);
        err.textContent = t("admin.options.plugin_failed", { name: p.title ?? p.name });
        err.hidden = false;
      },
    );
  };
  const hit = h("label", { class: "sw-hit" }, sw);
  sw.addEventListener("change", () => (sw.checked && p.uploaded ? consent() : void change(sw.checked)));
  const about = p.server ? serverBlock(p.server, p.server.browser_hosts) : null;
  const extra = note || about ? h("div", {}, about, note?.el, err, about ? prompt : null) : err;
  // A plugin gone from the build has nothing to switch on; one still on there keeps its switch, so it can always be
  // switched off (decision 2026-12-14-plugin-off-always-works).
  const end = p.available || p.enabled ? hit : null;
  return extRow({ id: `pkn-${p.name}`, name: p.title ?? p.name, ident: p.name, version: p.version, description: p.description, author: p.author, state, extra, end });
}

function pluginList(api: Api, plugins: PluginInfo[], offline: () => boolean, canManage: boolean, moved: () => void): HTMLElement & { reshow: () => void } {
  const switches: Switch[] = plugins.map((p) => ({
    // Named by the plugin alone: its name line also carries the version, which read as "Stats0.1.0".
    sw: h("input", { class: "sw", type: "checkbox", role: "switch", checked: p.enabled, "aria-label": p.title ?? p.name }),
    busy: false,
    p,
  }));
  // A switch cannot be flipped while its write is out or the connection is down.
  let seen = false;
  const follow = (): void => {
    if (list.isConnected) seen = true;
    else if (seen) {
      removeEventListener("online", follow);
      removeEventListener("offline", follow);
      return;
    }
    for (const s of switches) s.sw.disabled = !canManage || s.busy || offline() || (Boolean(s.p.server?.locked) && !s.p.enabled) || (!s.p.available && !s.p.enabled);
    moved();
  };
  const rows = switches.map((me) => pluginRow(api, me, offline, canManage, follow));
  addEventListener("online", follow);
  addEventListener("offline", follow);

  const list = h("section", { class: "sec cols", "aria-label": t("admin.settings.plugins") }, h("div", { class: "pk-list", role: "list" }, ...rows), canManage ? pluginsHint() : h("p", { class: "hint" }, t("admin.options.plugins_owner_only")));
  follow();
  const reshow = (): void => {
    for (const s of switches) s.sw.checked = s.p.enabled;
    follow();
  };
  return Object.assign(list, { reshow });
}

/** The Options tab: a picker over the plugins and the chosen one's options form. */
function pluginSettings(api: Api, plugins: PluginInfo[], offline: () => boolean): HTMLElement[] {
  // A plugin removed from the build has no declarations to show.
  const names = plugins.filter((p) => p.available).map((p) => p.name);
  const first = names[0];
  if (first === undefined) return [empty({ icon: "settings", title: t("admin.options.plugin_options_none"), hint: t("admin.options.plugin_options_none_hint") })];
  // The owner reads names, not ids; a plugin without a title shows its id.
  const title = new Map(plugins.map((p) => [p.name, p.title ?? p.name]));
  const label = (name: string): string => t("admin.options.plugin_options", { name: title.get(name) ?? name });
  const panel = h("div", { role: "group" });
  const cache = new Map<string, HTMLElement>();
  const show = (name: string): void => {
    panel.setAttribute("aria-label", label(name));
    const shown = cache.get(name);
    if (shown) return panel.replaceChildren(shown);
    panel.replaceChildren(loadingRows(3));
    const fail = (e: unknown): void => {
      if (panel.getAttribute("aria-label") === label(name)) panel.replaceChildren(chunkFailed("plugin options", e, () => show(name), offline));
    };
    void core().then(({ loadOptions, optionsForm }) => loadOptions(api, `/api/v1/plugins/${enc(name)}`).then(async (r) => {
      let node: HTMLElement;
      if (!r.ok) node = r.error.code === "store.not_found" ? h("p", { class: "hint" }, t("admin.options.plugin_missing")) : failed(r.error, () => show(name));
      else if (r.decls.options.length === 0) node = h("p", { class: "hint" }, t("admin.options.plugin_no_options"));
      else node = await optionsForm({ api, path: `/api/v1/plugins/${enc(name)}`, decls: r.decls, stored: r.stored, offline, prefix: `plg-${name}` });
      // Only a form is kept: a failure is tried again on the next visit.
      if (r.ok) cache.set(name, node);
      if (panel.getAttribute("aria-label") === label(name)) panel.replaceChildren(node);
    })).catch(fail);
  };
  // The tab is hidden on load: its chunks and reads wait for the first paint, off the LCP path.
  // A pick made before then wins (it sets the label first).
  panel.replaceChildren(loadingRows(3));
  afterPaint(() => {
    if (!panel.hasAttribute("aria-label")) show(first);
  });
  if (names.length === 1) return [panel];
  const picker = seg(t("admin.options.plugin_pick"), names, first, (n) => title.get(n) ?? n, show);
  // One key per bundled plugin: more than a phone row holds, so they wrap (components.css `.seg.wrap`).
  picker.classList.add("wrap");
  return [h("div", { class: "sec cols" }, picker), panel];
}
