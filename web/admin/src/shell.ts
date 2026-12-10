/** The frame around every screen: sidebar, icon rail on tablets, glass bar on phones. */

import type { Me } from "./api/client";
import { PERMISSION_ROLES, ROLES, type Role } from "./api/model.gen";
import { h } from "./dom";
import { type IconName, icon } from "./icons";
import { t } from "./i18n";
import { canModerate } from "./comments/logic";
import { HREF, type Screen, inSettings } from "./router";
import { navFilter, postsCount, sideNav } from "./sidenav";
import { seg, versionLink } from "./seg";
import { THEMES, type ThemeChoice, applyTheme, storedTheme } from "./theme";
import { closePop, openPop } from "./ui";

const ROLE_KEY = "plumblog.admin.role";

/**
 * Remembered (a role name, nothing secret) so a failed account check can still draw the nav that role has;
 * `null` forgets it, on sign-out and whenever the sign-in page loads: the next person at this browser must never see this one's nav.
 */
export function rememberRole(role: Role | null): void {
  try {
    if (role) localStorage.setItem(ROLE_KEY, role);
    else localStorage.removeItem(ROLE_KEY);
  } catch {
    // Storage blocked: the minimal nav is shown when the check fails.
  }
}

/** Used only after the account check failed (never while it is loading), so a stale value cannot flash another person's nav. */
export function knownRole(): Role | undefined {
  try {
    const r = localStorage.getItem(ROLE_KEY);
    return ROLES.find((x) => x === r);
  } catch {
    return undefined;
  }
}

/**
 * Renders the frame and returns the element screens draw into. With `keep` (a route change) an
 * existing frame is kept and the new page waits hidden for `reveal`. `role` stands in for `me`
 * (the last known role) when the account check has not answered or failed.
 */
/** The pending-count module once it has loaded (main.ts, after the first paint): a nav drawn later paints its count at once. */
let pendingBadge: typeof import("./comments/pending") | undefined;
export const havePending = (m: typeof import("./comments/pending")): void => void (pendingBadge = m);

export function shell(root: HTMLElement, screen: Screen, site: string, me: Me | undefined, signOut?: (anchor: HTMLElement) => void, keep = false, role: Role | undefined = undefined): HTMLElement {
  const as = me?.role ?? role;
  const owner = as !== undefined && PERMISSION_ROLES["settings.manage"].includes(as);
  const filter = screen === "posts" ? navFilter() : { status: null, tag: null, series: null };
  // "Posts" is current on the unfiltered list and in the editor; a filtered list marks its sub-item or tag.
  const postsHere = (screen === "posts" && filter.status === null && filter.tag === null && filter.series === null) || screen === "new" || screen === "edit";
  // On phones the bar holds five keys: Pages and Settings move into the More sheet (`bar-more`).
  const link = (to: keyof typeof HREF, ic: IconName, label: string, ...extra: HTMLElement[]) =>
    h(
      "a",
      {
        href: HREF[to],
        "aria-current": (to === "posts" ? postsHere : screen === to || (to === "settings" && inSettings(screen))) ? "page" : null,
        class: to === "pages" || to === "settings" || to === "tags" || to === "series" ? "in-more" : null,
      },
      icon(ic),
      h("span", { class: "lbl" }, label),
      ...extra,
    );
  // The waiting count twice: beside the label on wide screens, and as a badge on the icon where the nav is compact (css picks one).
  const commentsLink = () => {
    const count = h("span", { class: "count", "data-pending": "" });
    const item = link("comments", "comments", t("admin.nav.comments"), count, h("span", { class: "nav-badge", "aria-hidden": "true", hidden: "" }));
    pendingBadge?.badge(count);
    return item;
  };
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
      : h("span", { class: "who" }, h("b", {}, t("admin.nav.me"))),
    h("span", { class: "me-lbl" }, t("admin.nav.me")),
  );
  const main = h("main", { class: "main", id: "main", tabindex: -1 });
  // A same-page link: the router leaves it alone, the browser moves focus to the main (tabindex -1).
  const skip = h("a", { class: "skip", href: "#main" }, t("admin.nav.skip"));
  // Phones only (css): the keys the bar has no room for, and the account menu, in one sheet. It is current when the screen is one of its entries.
  const inMore = screen === "pages" || screen === "tags" || screen === "series" || screen === "account" || inSettings(screen);
  const moreButton = h(
    "button",
    {
      class: "me bar-more",
      type: "button",
      "aria-haspopup": "dialog",
      "aria-expanded": "false",
      "aria-controls": "more-sheet",
      "aria-current": inMore ? "page" : null,
    },
    icon("more"),
    h("span", { class: "me-lbl" }, t("admin.nav.more")),
  );
  moreButton.addEventListener("click", () => {
    const sheet = openPop(moreButton, meMenu(me && signOut ? () => signOut(moreButton) : undefined, { screen, owner }), t("admin.nav.more"));
    if (sheet) sheet.id = "more-sheet";
  });
  const nav = h(
    "nav",
    { class: "side", "aria-label": t("admin.nav.main") },
    h("div", { class: "site" }, h("div", { class: "mark" }), h("div", { class: "site-id" }, h("span", {}, site), versionLink())),
    // A list (one item per entry, the status sub-items a list inside Posts); `li` adds no box, so the layout is the links'.
    // The roles are explicit: WebKit drops the list semantics of a `list-style: none` list whose items are `display: contents`.
    h(
      "ul",
      { class: "nav", role: "list" },
      ...[
        [link("posts", "posts", t("admin.nav.posts"), ...(me ? postsCount() : [])), side?.subs],
        link("pages", "pages", t("admin.nav.pages")),
        link("tags", "tag", t("admin.nav.tags")),
        link("series", "series", t("admin.nav.series")),
        // Content first (posts, pages, comments, media), then the site's own screens (Stats sits above Settings).
        as && canModerate(as) ? commentsLink() : null,
        link("media", "media", t("admin.nav.media")),
        link("stats", "stats", t("admin.nav.stats")),
        owner ? link("settings", "settings", t("admin.nav.settings")) : null,
      ].map((x) => (x ? h("li", { role: "listitem" }, x) : null)),
    ),
    h("div", { class: "spacer" }),
    h("ul", { class: "nav foot", role: "list" }, h("li", { role: "listitem" }, viewBlog())),
    meButton,
    moreButton,
  );
  railTitles(nav);
  const frame = root.firstElementChild;
  if (keep && frame instanceof HTMLElement && frame.classList.contains("shell")) {
    // A route change: the frame stays, the sidebar is redrawn in place (same task, so never seen
    // half-drawn), and the new page is built hidden beside the one on screen until it is ready
    // (`reveal`), so a page change never flashes the loading rows of data that comes in 100 ms.
    const old = frame.querySelector(":scope > .side");
    const had = old?.contains(document.activeElement) ? document.activeElement : null;
    old?.replaceWith(nav);
    if (!frame.querySelector(":scope > .skip")) frame.prepend(skip);
    // The redrawn sidebar keeps the keyboard where it was, or focus would fall to the page body.
    if (had) {
      const href = had.getAttribute("href");
      const same = [...nav.querySelectorAll<HTMLElement>("a, button")].find((e) => (href ? e.getAttribute("href") === href : e.className === had.className));
      (same ?? nav.querySelector<HTMLElement>('[aria-current="page"]'))?.focus({ preventScroll: true });
    }
    for (const m of frame.querySelectorAll(":scope > .main.arriving")) m.remove();
    const shown = frame.querySelector<HTMLElement>(":scope > .main");
    if (shown) {
      shown.removeAttribute("id");
      shown.inert = true;
      // Hidden from sight, clicks, the Tab key and screen readers until it is shown.
      main.inert = true;
      main.classList.add("arriving");
    }
    frame.append(main);
    return main;
  }
  root.replaceChildren(h("div", { class: "shell" }, skip, nav, main));
  return main;
}

/** Longest a page change keeps the old page: past it the new one shows with its loading rows. */
export const REVEAL_WAIT_MS = 600;

/**
 * Shows a page `shell` built hidden once nothing in it is loading (`aria-busy`), or after
 * REVEAL_WAIT_MS, removing the page it replaces; then `done` (focus the title). A page with
 * nothing to wait for is shown at once, in the same task.
 */
export function reveal(main: HTMLElement, done: () => void): void {
  if (!main.classList.contains("arriving")) {
    done();
    return;
  }
  let timer: ReturnType<typeof setTimeout> | undefined;
  let watch: MutationObserver | undefined;
  const show = (): void => {
    watch?.disconnect();
    clearTimeout(timer);
    // Dropped by a later route change before it was ready: that one shows instead.
    if (!main.isConnected || !main.classList.contains("arriving")) return;
    for (const m of main.parentElement?.querySelectorAll(":scope > .main") ?? []) if (m !== main) m.remove();
    main.classList.remove("arriving");
    main.inert = false;
    done();
  };
  const busy = (): boolean => main.querySelector('[aria-busy="true"]') !== null;
  if (!busy()) {
    show();
    return;
  }
  watch = new MutationObserver(() => {
    if (!busy()) show();
  });
  watch.observe(main, { childList: true, subtree: true, attributes: true, attributeFilter: ["aria-busy"] });
  timer = setTimeout(show, REVEAL_WAIT_MS);
}

/**
 * The public site in a new tab: a global link, so it sits with the account entry at the sidebar's foot
 * (on phones, where the bar has no room, it is in the account menu). The visible label stays short;
 * the accessible name says it opens a new tab.
 */
/** The tablet rail: the nav shows icons alone (components.css hides the labels from sight there). */
const RAIL = "(min-width: 600px) and (max-width: 1099px)";
let railWatched = false;

/**
 * On the rail, and only there, each nav link gets its name as a tooltip for a mouse pointer. Not at
 * full width, where the label is on screen and a title made screen readers say the name twice.
 */
function railTitles(nav: ParentNode): void {
  if (typeof matchMedia !== "function") return;
  const mq = matchMedia(RAIL);
  const apply = (n: ParentNode): void => {
    for (const a of n.querySelectorAll<HTMLElement>("ul.nav:not(.foot) > li > a")) {
      const label = a.querySelector(".lbl")?.textContent ?? "";
      if (mq.matches) a.title = label;
      else a.removeAttribute("title");
    }
  };
  apply(nav);
  // One listener for the page: the shell is drawn again on every screen, and each draw is in the document by the next change.
  if (railWatched) return;
  railWatched = true;
  mq.addEventListener("change", () => document.querySelectorAll(".side").forEach(apply));
}

function viewBlog(cls = ""): HTMLElement {
  return h(
    "a",
    { class: cls || null, href: "/", target: "_blank", rel: "noopener", "aria-label": t("admin.nav.view_blog_new_tab"), title: t("admin.nav.view_blog_new_tab") },
    icon("external"),
    h("span", { class: "lbl" }, t("admin.nav.view_blog")),
  );
}

function meMenu(signOut: (() => void) | undefined, more?: { screen: Screen; owner: boolean }): HTMLElement {
  const themeName = (v: ThemeChoice) =>
    // i18n: admin.theme.light admin.theme.dark admin.theme.system
    t(`admin.theme.${v}`);
  return h(
    "div",
    {},
    more ? h("a", { class: "menu-item", href: HREF.pages, "aria-current": more.screen === "pages" ? "page" : null }, icon("pages"), t("admin.nav.pages")) : null,
    more ? h("a", { class: "menu-item", href: HREF.tags, "aria-current": more.screen === "tags" ? "page" : null }, icon("tag"), t("admin.nav.tags")) : null,
    more ? h("a", { class: "menu-item", href: HREF.series, "aria-current": more.screen === "series" ? "page" : null }, icon("series"), t("admin.nav.series")) : null,
    more?.owner ? h("a", { class: "menu-item", href: HREF.settings, "aria-current": inSettings(more.screen) ? "page" : null }, icon("settings"), t("admin.nav.settings")) : null,
    signOut ? h("a", { class: "menu-item", href: HREF.account, "aria-current": location.pathname === HREF.account ? "page" : null }, icon("user"), t("admin.account.title")) : null,
    viewBlog("menu-item phone"),
    h("div", { class: "menu-sep" }),
    h("div", { class: "menu-head cap" }, t("admin.me.colors")),
    h("div", { class: "menu-pad" }, seg(t("admin.me.colors"), THEMES, storedTheme(), themeName, applyTheme)),
    signOut ? h("div", { class: "menu-sep" }) : null,
    signOut
      ? h("button", { class: "menu-item", type: "button", "data-act": "signout", onclick: () => (closePop(false), signOut()) }, t("admin.account.signout"))
      : null,
  );
}
