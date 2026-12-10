/** The Comments screen's frame: the header, the lock for a role without `comment.moderate`, and the lazy chunk (screen.ts). */

import type { Api, Me } from "../api/client";
import { type Child, h } from "../dom";
import { loadArea, t } from "../i18n";
import { HREF } from "../router";
import { chunkFailed, empty, head, loadingRows } from "../ui";
import { canModerate, havePending } from "./logic";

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
    // The count module is its own chunk (out of the shell) that the screen imports: asked beside it, not after it.
    Promise.all([import("./screen"), import("./pending"), loadArea("comments")]).then(
      ([m, p]) => {
        havePending(p); // the nav drawn when the writer leaves paints its count at once
        m.mountComments(body, api, { offline: () => !navigator.onLine });
      },
      (e: unknown) => {
        body.replaceChildren(chunkFailed("comments", e, load, () => !navigator.onLine));
      },
    );
  };
  load();
  return [head(title), body];
}
