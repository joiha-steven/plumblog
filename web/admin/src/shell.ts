/** The frame around every screen: sidebar, icon rail on tablets, glass bar on phones. */

import type { Me } from "./api/client";
import { PERMISSION_ROLES } from "./api/model.gen";
import { h } from "./dom";
import { type IconName, icon } from "./icons";
import { t } from "./i18n";
import { canModerate } from "./comments/logic";
import { badge } from "./comments/pending";
import { HREF, type Screen, inSettings } from "./router";
import { navFilter, postsCount, sideNav } from "./sidenav";
import { langSwitch, seg } from "./seg";
import { THEMES, type ThemeChoice, applyTheme, storedTheme } from "./theme";
import { closePop, openPop } from "./ui";

/** Renders the frame and returns the element screens draw into. */
export function shell(root: HTMLElement, screen: Screen, site: string, me: Me | undefined, signOut?: (anchor: HTMLElement) => void): HTMLElement {
  const owner = me !== undefined && PERMISSION_ROLES["settings.manage"].includes(me.role);
  const filter = screen === "posts" ? navFilter() : { status: null, tag: null };
  // "Posts" is current on the unfiltered list and in the editor; a filtered list marks its sub-item or tag.
  const postsHere = (screen === "posts" && filter.status === null && filter.tag === null) || screen === "new" || screen === "edit";
  const link = (to: keyof typeof HREF, ic: IconName, label: string, ...extra: HTMLElement[]) =>
    h(
      "a",
      {
        href: HREF[to],
        "aria-current": (to === "posts" ? postsHere : screen === to || (to === "settings" && inSettings(screen))) ? "page" : null,
        // Tags and series: their sub-item is current; on the icon rail, where sub-items are hidden, Posts shows it.
        class: to === "posts" && (screen === "tags" || screen === "series") ? "in-sub" : null,
      },
      icon(ic),
      h("span", { class: "lbl" }, label),
      ...extra,
    );
  // Only a signed-in sidebar has counts and tags: the API needs the session.
  const side = me ? sideNav(screen) : undefined;
  const meButton = h(
    "button",
    {
      class: "me",
      type: "button",
      "aria-haspopup": "dialog",
      "aria-expanded": "false",
      // The visible name and role are the accessible name; the label only stands in before
      // the user is known (the phone label is hidden on wider screens).
      "aria-label": me ? null : t("admin.nav.account"),
      title: t("admin.nav.account"),
      onclick: () => openPop(meButton, meMenu(me && signOut ? () => signOut(meButton) : undefined), t("admin.nav.account")),
    },
    icon("user"),
    me
      ? h(
          "span",
          { class: "who" },
          h("b", {}, me.display_name),
          // i18n: admin.role.owner admin.role.writer
          h("span", {}, t(`admin.role.${me.role}`)),
        )
      : null,
    h("span", { class: "me-lbl" }, t("admin.nav.me")),
  );
  const main = h("main", { class: "main", id: "main" });
  root.replaceChildren(
    h(
      "div",
      { class: "shell" },
      h(
        "nav",
        { class: "side", "aria-label": t("admin.nav.main") },
        h("div", { class: "site" }, h("div", { class: "mark" }, icon("plum")), h("span", {}, site)),
        h(
          "div",
          { class: "nav" },
          link("posts", "posts", t("admin.nav.posts"), ...(me ? postsCount() : [])),
          side?.subs ?? null,
          link("pages", "pages", t("admin.nav.pages")),
          // Content first (posts, pages, comments, media), then the site's own screens (Analytics will sit above Settings).
          me && canModerate(me.role) ? link("comments", "comments", t("admin.nav.comments"), badge(h("span", { class: "count", "data-pending": "" }))) : null,
          link("media", "media", t("admin.nav.media")),
          owner ? link("settings", "settings", t("admin.nav.settings")) : null,
        ),
        side?.tags ?? null,
        h("div", { class: "spacer" }),
        meButton,
      ),
      main,
    ),
  );
  return main;
}

function meMenu(signOut: (() => void) | undefined): HTMLElement {
  const themeName = (v: ThemeChoice) =>
    // i18n: admin.theme.light admin.theme.dark admin.theme.system
    t(`admin.theme.${v}`);
  return h(
    "div",
    {},
    signOut ? h("a", { class: "menu-item", href: HREF.account, "aria-current": location.pathname === HREF.account ? "page" : null }, icon("user"), t("admin.account.title")) : null,
    signOut ? h("div", { class: "menu-sep" }) : null,
    h("div", { class: "menu-head cap" }, t("admin.me.colors")),
    h("div", { class: "menu-pad" }, seg(t("admin.me.colors"), THEMES, storedTheme(), themeName, applyTheme)),
    h("div", { class: "menu-head cap" }, t("admin.me.language")),
    h("div", { class: "menu-pad" }, langSwitch()),
    signOut ? h("div", { class: "menu-sep" }) : null,
    signOut
      ? h("button", { class: "menu-item", type: "button", "data-act": "signout", onclick: () => (closePop(false), signOut()) }, t("admin.account.signout"))
      : null,
  );
}
