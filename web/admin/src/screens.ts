/**
 * The screens of the admin shell. The posts and pages lists are in lists.ts; the media library
 * (media/) and the account page (auth/) are lazy chunks.
 */

import type { Api, Me } from "./api/client";
import { PERMISSION_ROLES } from "./api/model.gen";
import { type Child, h } from "./dom";
import { icon } from "./icons";
import { loadArea, t } from "./i18n";
import { commentsScreen } from "./comments/load";
import { startEarly } from "./early";
import { pagesList, postsList } from "./lists";
import { HREF, type Screen, go } from "./router";
import { syslogScreen } from "./syslog/load";
import { chunkFailed, empty, head, loadingRows, rowMenu } from "./ui";

/** In the header the label folds away on phones (`.new-label`); in an empty state it stays. */
const newPost = (folding: boolean): HTMLElement =>
  h(
    "a",
    { class: "btn primary", href: HREF.new, "aria-label": folding ? t("admin.posts.new") : null },
    icon("plus"),
    folding ? h("span", { class: "new-label" }, t("admin.posts.new")) : t("admin.posts.new"),
  );

/**
 * Tags and Series where the sidebar's block is hidden (below 1100 px): a menu beside "New post",
 * so they are one tap away on every width and never mixed into the status filters.
 */
function postsMenu(): HTMLElement {
  const btn = rowMenu(t("admin.posts.more"), [
    [t("admin.nav.all_tags"), () => go(HREF.tags)],
    [t("admin.nav.manage_series"), () => go(HREF.series)],
  ]);
  btn.classList.add("rail-only");
  return btn;
}

/** A screen that lives in its own chunk, which the shell never carries; `mount` loads it into the box. */
function lazyBox(cls: string, what: string, mount: (box: HTMLElement) => Promise<void>): HTMLElement {
  const wait = (): HTMLElement => {
    const rows = loadingRows(2);
    rows.classList.add("flush");
    return rows;
  };
  const box = h("div", { class: cls }, wait());
  const load = (): void => {
    box.replaceChildren(wait());
    mount(box).catch((e: unknown) => {
      box.replaceChildren(chunkFailed(what, e, load, () => !navigator.onLine));
    });
  };
  load();
  return box;
}

const accountBox = (me: Me, api: Api): HTMLElement =>
  lazyBox("acct", "account page", async (box) => {
    const [m] = await Promise.all([import("./auth/account"), loadArea("account"), loadArea("auth")]);
    await m.mountAccount(box, me, api);
  });

const mediaBox = (me: Me, api: Api, top: HTMLElement): HTMLElement =>
  lazyBox("media", "media library", async (box) => {
    // The first page of "All" is asked for while the chunk downloads, not after it. Written out
    // here (queryFor("all", null), PAGE in media/query.ts) so the shell imports nothing from media;
    // a filtered view asks once the chunk runs.
    const first = new URLSearchParams(location.search).has("show") ? undefined : api.media({ limit: 24 });
    const [{ mountMedia }] = await Promise.all([import("./media/index"), loadArea("media")]);
    box.replaceChildren();
    mountMedia(box, me, api, top, first);
  });

/** Tags and series share one chunk: the same list, rename, merge and delete. */
const taxonomyBox = (kind: "tags" | "series", api: Api): HTMLElement =>
  lazyBox("taxa", kind, async (box) => {
    const [{ mountTaxonomy }] = await Promise.all([import("./taxonomy/index"), loadArea("taxonomy"), loadArea("tags")]);
    box.replaceChildren();
    mountTaxonomy(box, kind, api);
  });

/** Settings lives in its own chunk: the shell never carries it. */
function settingsBox(me: Me, api: Api, section: string | undefined, top: HTMLElement): HTMLElement {
  const box = h("div", { class: "settings-box" });
  const load = (): void => {
    box.replaceChildren(loadingRows(3));
    // General's values and its image part beside the Settings chunk, not after it runs: each hop
    // after the chunk was a round trip before the form's first paint (Lighthouse mobile LCP).
    if ((section ?? "general") === "general") {
      startEarly(api, ["/api/v1/settings"]);
      void import("./settings-image").catch(() => undefined);
    }
    Promise.all([import("./settings"), loadArea("settings")]).then(
      ([m]) => m.mountSettings(box, api, { role: me.role, userId: me.id, section, offline: () => !navigator.onLine, head: top }),
      (e: unknown) => {
        box.replaceChildren(chunkFailed("settings", e, load, () => !navigator.onLine));
      },
    );
  };
  load();
  return box;
}

export function screen(name: Screen, me: Me, api: Api, section?: string): Child[] {
  switch (name) {
    case "posts":
      return [head(t("admin.nav.posts"), postsMenu(), newPost(true)), postsList(api, { user: me.id, newPost: () => newPost(false) })];
    case "tags":
    case "series":
      return [head(name === "tags" ? t("admin.nav.tags") : t("admin.nav.manage_series")), taxonomyBox(name, api)];
    case "pages":
      return [head(t("admin.nav.pages")), pagesList(api)];
    case "media": {
      // The chunk puts Upload in the header, where every screen keeps its main create action.
      const top = head(t("admin.nav.media"));
      return [top, mediaBox(me, api, top)];
    }
    case "comments":
      return commentsScreen(me, api);
    case "syslog":
      return syslogScreen(me, api);
    case "settings": {
      if (!PERMISSION_ROLES["settings.manage"].includes(me.role)) {
        return [
          head(t("admin.nav.settings")),
          empty({
            icon: "lock",
            title: t("admin.state.no_permission_title"),
            hint: t("admin.state.no_permission_hint"),
            action: h("a", { class: "btn", href: HREF.posts }, t("admin.state.back_to_posts")),
            full: true,
          }),
        ];
      }
      const top = head(t("admin.nav.settings"));
      return [top, settingsBox(me, api, section, top)];
    }
    case "account":
      return [head(t("admin.account.title")), accountBox(me, api)];
    case "new":
    case "edit":
    case "signin":
    case "setup":
    case "invite":
    case "reset":
      // Drawn by the editor chunk and the sign-in chunk (main.ts); never reached.
      return [];
    case "missing":
      return [
        head(t("admin.state.not_found_title")),
        empty({
          icon: "compass",
          title: t("admin.state.not_found_title"),
          hint: t("admin.state.not_found_hint"),
          action: h("a", { class: "btn", href: HREF.posts }, t("admin.state.back_to_posts")),
          full: true,
        }),
      ];
  }
}
