/**
 * The Settings screen: a list of sections on the left (a strip of tabs on phones) and the
 * current section on the right. Its own lazy chunk, loaded by screens.ts on first use.
 * Adding a section: one line in `ENTRIES` (and a renderer in `SECTIONS` when this file draws it).
 */

// The save bar is imported by General (two chunks) and Appearance: a chunk of its own, which each of them used to ask for only once it had arrived, a round trip after itself. Named here it is asked for with the Settings chunk, which arrives first (#229).
import "./settings-savebar";
import { type Api, type Me } from "./api/client";
import { PERMISSION_ROLES, type Permission, type Role } from "./api/model.gen";
import { h } from "./dom";
import { loadArea, t } from "./i18n";
import { showImportLive } from "./import-live";
import { HREF } from "./router";
import { commentsSection, importSection, redirectsSection, updateSection, usersSection, webhooksSection } from "./settings-sections";
import { holdLeave } from "./settings-leave";
import { fadeEdges } from "./settings-tabs";
import { chunkFailed, failed, limitText, loadingRows, secHeader } from "./ui";

interface Entry {
  key: string;
  href: string;
  label: () => string;
  permission: Permission;
}

/** The section list. Entries drawn by other screens (they only link there) belong here too. */
const ENTRIES: readonly Entry[] = [
  { key: "general", href: HREF.settings, label: () => t("admin.settings.general"), permission: "settings.manage" },
  { key: "users", href: "/admin/settings/users", label: () => t("admin.settings.users"), permission: "user.manage" },
  { key: "appearance", href: "/admin/settings/appearance", label: () => t("admin.settings.appearance"), permission: "theme.manage" },
  { key: "plugins", href: "/admin/settings/plugins", label: () => t("admin.settings.plugins"), permission: "plugin.manage" },
  { key: "comments", href: "/admin/settings/comments", label: () => t("admin.settings.comments"), permission: "settings.manage" },
  { key: "webhooks", href: "/admin/settings/webhooks", label: () => t("admin.webhooks.title"), permission: "settings.manage" },
  { key: "redirects", href: "/admin/settings/redirects", label: () => t("admin.redirects.title"), permission: "settings.manage" },
  { key: "import", href: "/admin/settings/import", label: () => t("admin.import.nav"), permission: "settings.manage" },
  { key: "update", href: "/admin/settings/update", label: () => t("admin.update.title"), permission: "settings.manage" },
  { key: "log", href: HREF.syslog, label: () => t("admin.syslog.title"), permission: "syslog.view" },
];

export interface SettingsOptions {
  role: Role;
  /** The signed-in user: marked "you" in People, and their login stretches the password of a proof. */
  me: Me;
  /** Read at each use: a page that goes offline keeps its values but cannot save. */
  offline: () => boolean;
  /** The section id from the route; General when absent. */
  section?: string | undefined;
  /** The page header, where a section puts its main create action (People, Webhooks). */
  head: HTMLElement;
}

/** General's groups (heading ids set by its form) and their link text. */
const JUMPS: readonly (readonly [string, () => string])[] = [
  ["set-general", () => t("admin.settings.jump_site")],
  ["set-language", () => t("admin.settings.section_lang")],
  ["set-cf", () => t("admin.settings.section_cf")],
  ["set-privacy", () => t("admin.settings.section_privacy")],
];

/**
 * General's jump list, drawn under its entry with the section list: inserted once the form came,
 * it pushed the entries below it down at 1440 px (CLS). settings-jump.ts wires these links and
 * copies them into the row shown on top of the form on narrower screens.
 */
const jumpSub = (): HTMLElement =>
  h("nav", { class: "jump jump-sub", "aria-label": t("admin.settings.jump_label") }, ...JUMPS.map(([id, label]) => h("a", { href: `#${id}`, class: "sub" }, label())));

/** How far an import running in this tab is, beside its name; it goes on while the owner is elsewhere. */
function importState(): HTMLElement {
  const el = h("span", { class: "sub-n" });
  showImportLive(el);
  return el;
}

/** The section list for `role`, `active` marked current. Exported so a section drawn by another screen shows the same list. */
export function settingsNav(role: Role, active: string): HTMLElement {
  const nav = h(
    "nav",
    { class: "subnav tabs-fade", "aria-label": t("admin.settings.sections") },
    ...ENTRIES.filter((e) => PERMISSION_ROLES[e.permission].includes(role)).map((e) =>
      h("a", { href: e.href, "aria-current": e.key === active ? "page" : null }, h("span", {}, e.label()), e.key === "import" ? importState() : null),
    ),
  );
  // On phones the list is a scrolling strip: bring the open section's tab into view before the first
  // paint (instant, nearest), so a section at the end, like Redirects, never opens with its tab off-screen.
  const open = active === "general" ? nav.querySelector("[aria-current=page]") : null;
  open?.after(jumpSub());
  fadeEdges(nav);
  requestAnimationFrame(() => nav.querySelector<HTMLElement>("[aria-current=page]")?.scrollIntoView({ block: "nearest", inline: "center" }));
  return nav;
}

export function mountSettings(box: HTMLElement, api: Api, o: SettingsOptions): void {
  const active = o.section ?? "general";
  const nav = settingsNav(o.role, active);
  const content = h("div", { class: "settings-main" });
  const wrap = h("div", { class: "settings" }, nav, content);
  box.replaceChildren(wrap);
  holdLeave(wrap);
  if (active === "general") generalSection(content, api, o.offline, o.me, o.role);
  else if (active === "users") usersSection(content, api, o);
  else if (active === "comments") commentsSection(content, api, o);
  else if (active === "webhooks") webhooksSection(content, api, o);
  else if (active === "redirects") redirectsSection(content, api, o);
  else if (active === "import") importSection(content, api, o);
  else if (active === "update") updateSection(content, api, o);
  else if (active === "appearance" || active === "plugins") options(content, api, o.offline, active, o.role);
}

/** General's form is a chunk of its own: this page's first paint must not wait for it. */
function generalSection(content: HTMLElement, api: Api, offline: () => boolean, me: Me, role: Role): void {
  const load = (): void => {
    content.replaceChildren(loadingRows(3));
    Promise.all([import("./settings-general"), loadArea("general")])
      .then(([m]) => m.general(content, api, offline, me, role, icons))
      .catch((e: unknown) => content.replaceChildren(chunkFailed("settings general", e, load, offline)));
  };
  load();
}

/** Appearance and Plugins draw forms from declarations: a chunk of their own, loaded when asked for. */
function options(content: HTMLElement, api: Api, offline: () => boolean, which: "appearance" | "plugins", role: Role): void {
  const load = (): void => {
    // The heading and intro are the page's largest paint: draw them now, not once the chunk is in.
    const top = which === "appearance" ? secHeader(t("admin.settings.appearance"), t("admin.options.appearance_hint")) : secHeader(t("admin.settings.plugins"), t("admin.options.plugins_hint"));
    // As wide as the sections the chunk draws under it (docs/design.md, "Admin settings layout"), so nothing reflows.
    top.classList.add("cols");
    content.replaceChildren(top, loadingRows(3));
    const mount =
      which === "appearance"
        ? Promise.all([import("./options/index"), loadArea("options")]).then(([m]) => m.mountAppearance(content, api, offline, (status) => icons(api, status)))
        : Promise.all([import("./options/plugins"), loadArea("options")]).then(([m]) => m.mountPlugins(content, api, offline, PERMISSION_ROLES["plugin.manage"].includes(role)));
    mount.catch((e: unknown) => content.replaceChildren(chunkFailed("options", e, load, offline)));
  };
  load();
}

/**
 * Draws the PNG home screen icons of the owner's `site_icon` again when stale (it sits on the
 * theme's background), quietly: only a failure shows, in `status`, the form's status line.
 */
export function icons(api: Api, status: HTMLElement, beside?: (msg: string | undefined) => void): void {
  // Its own lazy chunk: it runs after the form is drawn, so it stays off the settings chunk that
  // the page's first paint waits for (one TCP window).
  void import("./settings-icons").then(
    (m) =>
      m.syncIcons(api).then((why) => {
        if (!status.isConnected) return;
        const msg = why === undefined ? undefined : "cross" in why ? t("admin.settings.icons_cross_origin") : ((why.err && limitText(why.err)) ?? t("admin.settings.icons_failed", { code: why.code }));
        // The Save line can sit below the fold on a phone, and the icon field is the likely cause;
        // a later success clears what an earlier failure put there.
        beside?.(msg);
        if (msg === undefined) return;
        status.className = "err";
        status.textContent = msg;
      }),
    // The next visit to Settings tries again; nothing on the page depends on it.
    (e: unknown) => console.error("admin settings: the icon code failed to load", e),
  );
}

