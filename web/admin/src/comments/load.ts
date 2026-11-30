/** The Comments screen's frame: the header, the lock for a role without `comment.moderate`, and the lazy chunk (screen.ts). */

import type { Api, Me } from "../api/client";
import { type Child, h } from "../dom";
import { loadArea, t } from "../i18n";
import { HREF } from "../router";
import { empty, failed, head, loadingRows } from "../ui";
import { canModerate } from "./logic";

export function lock(): HTMLElement {
  return empty({
    icon: "lock",
    title: t("admin.comments.no_permission_title"),
    hint: t("admin.comments.no_permission_hint"),
    action: h("a", { class: "btn", href: HREF.posts }, t("admin.state.back_to_posts")),
    full: true,
  });
}

export function commentsScreen(me: Me, api: Api): Child[] {
  const title = t("admin.nav.comments");
  // Without the permission the API is never asked: the lock is drawn first.
  if (!canModerate(me.role)) return [head(title), lock()];
  const body = h("div", { class: "cmt-box" });
  const load = (): void => {
    body.replaceChildren(loadingRows());
    Promise.all([import("./screen"), loadArea("comments")]).then(
      ([m]) => m.mountComments(body, api, { offline: () => !navigator.onLine }),
      (e: unknown) => {
        // A chunk that failed to load (offline, new deploy): say so instead of a blank screen.
        console.error("admin: comments failed to load", e);
        body.replaceChildren(failed({ code: "network", status: 0 }, load));
      },
    );
  };
  load();
  return [head(title), body];
}
