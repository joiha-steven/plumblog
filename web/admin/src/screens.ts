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
import { pagesList, postsList } from "./lists";
import { HREF, type Screen } from "./router";
import { statsScreen } from "./stats/load";
import { syslogScreen } from "./syslog/load";
import { afterPaint, chunkFailed, empty, head, loadingRows } from "./ui";

/** In the header the label folds away on phones (`.new-label`); in an empty state it stays. */
const newPost = (folding: boolean): HTMLElement =>
  h(
    "a",
    { class: "btn primary", href: HREF.new, "aria-label": folding ? t("admin.posts.new") : null },
    icon("plus"),
    folding ? h("span", { class: "new-label" }, t("admin.posts.new")) : t("admin.posts.new"),
  );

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

const mediaBox = (me: Me, api: Api): HTMLElement =>
  lazyBox("media", "media library", async (box) => {
    // The first page of "All" is asked for while the chunk downloads, not after it. Written out
    // here (queryFor("all", null), PAGE in media/query.ts) so the shell imports nothing from media;
    // a filtered view drops this answer and asks for its own once the chunk runs.
    const first = api.media({ limit: 24 });
    const [{ mountMedia }] = await Promise.all([import("./media/index"), loadArea("media")]);
    box.replaceChildren();
    mountMedia(box, me, api, box.previousElementSibling as HTMLElement, first);
  });

/** Tags and series share one chunk: the same list, rename, merge and delete. */
const taxonomyBox = (kind: "tags" | "series", api: Api, owner: boolean): HTMLElement =>
  lazyBox("taxa", kind, async (box) => {
    const [{ mountTaxonomy }] = await Promise.all([import("./taxonomy/index"), loadArea("taxonomy"), loadArea("tags")]);
    box.replaceChildren();
    mountTaxonomy(box, kind, api, owner);
  });

/** Settings lives in its own chunk: the shell never carries it. */
function settingsBox(me: Me, api: Api, section: string | undefined): HTMLElement {
  const box = h("div", { class: "settings-box" });
  const load = (): void => {
    box.replaceChildren(loadingRows(3));
    Promise.all([import("./settings"), loadArea("settings")]).then(
      ([m]) => m.mountSettings(box, api, { role: me.role, userId: me.id, me, section, offline: () => !navigator.onLine, head: box.previousElementSibling as HTMLElement }),
      (e: unknown) => {
        box.replaceChildren(chunkFailed("settings", e, load, () => !navigator.onLine));
      },
    );
  };
  load();
  return box;
}

/**
 * Where Posts warns that the weekly backup failed or fell behind (backup/index.ts, its own chunk, after the
 * first paint). Empty in every other case, so a healthy site pays one small read and nothing moves.
 */
function backupSlot(me: Me, api: Api): HTMLElement {
  const slot = h("div");
  slot.hidden = true;
  if (PERMISSION_ROLES["plugin.manage"].includes(me.role)) {
    afterPaint(() => void Promise.all([import("./backup/index"), loadArea("backup")]).then(([m]) => m.mountBanner(slot, api)).catch((e: unknown) => console.error("admin: the backup warning did not load", e)));
  }
  return slot;
}

export function screen(name: Screen, me: Me, api: Api, section?: string, id?: number): Child[] {
  const owner = me.role === "owner";
  switch (name) {
    case "posts":
    case "pages": {
      // The search field is the header's rightmost control; the list fills it.
      const find = h("div", { class: "find q" });
      return name === "posts"
        ? [head(t("admin.nav.posts"), newPost(true), find), backupSlot(me, api), postsList(api, { user: me.id, find, newPost: () => newPost(false), owner })]
        : [head(t("admin.nav.pages"), find), pagesList(api, find)];
    }
    case "tags":
    case "series":
      return [head(name === "tags" ? t("admin.nav.tags") : t("admin.nav.series")), taxonomyBox(name, api, owner)];
    case "media":
      // The chunk puts Upload in the header (the box's previous sibling), where every screen keeps its main create action.
      return [head(t("admin.nav.media")), mediaBox(me, api)];
    case "comments":
      return commentsScreen(me, api);
    case "stats":
      return statsScreen(me, api, id);
    case "syslog":
      return syslogScreen(me, api);
    case "settings":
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
      return [head(t("admin.nav.settings")), settingsBox(me, api, section)];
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
