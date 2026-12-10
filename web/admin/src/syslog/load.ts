/** The System log screen's frame: the Settings header, the lock for writers, and the lazy chunk (screen.ts). */

import type { Api, Me } from "../api/client";
import { PERMISSION_ROLES } from "../api/model.gen";
import { type Child, h } from "../dom";
import { loadArea, t } from "../i18n";
import { HREF } from "../router";
import { loadSheet } from "../sheet";
import { chunkFailed, empty, head, loadingRows } from "../ui";

export function syslogScreen(me: Me, api: Api): Child[] {
  if (!PERMISSION_ROLES["syslog.view"].includes(me.role)) {
    // A writer never reaches the API: the lock is drawn before anything is asked.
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
  const find = h("div", { class: "find" });
  // Same box as the Settings sections: the chunk draws the section list and the log inside it.
  const body = h("div", { class: "settings-box" });
  const load = (): void => {
    body.replaceChildren(loadingRows());
    // settings.ts is loaded here, not imported by screen.ts: a static import would pull it into a
    // shared chunk and add a hop to every Settings section's load.
    Promise.all([import("./screen"), import("../settings"), loadArea("syslog"), loadArea("settings"), loadSheet("settings"), loadSheet("syslog")]).then(
      ([m, s]) => m.mountSyslog({ find, body, api, nav: s.settingsNav(me.role, "log") }),
      (e: unknown) => {
        body.replaceChildren(chunkFailed("system log", e, load, () => !navigator.onLine));
      },
    );
  };
  load();
  return [head(t("admin.nav.settings"), find), body];
}
