/** The Stats screen's frame: the header and the lazy chunk (screen.ts) that draws it. Writers see it too; only the owner is pointed to Plugins. */

import type { Api, Me } from "../api/client";
import { PERMISSION_ROLES } from "../api/model.gen";
import { type Child, h } from "../dom";
import { loadArea, t } from "../i18n";
import { chunkFailed, head, loadingRows } from "../ui";
import { loadSheet } from "../sheet";

export function statsScreen(me: Me, api: Api, post?: number): Child[] {
  const body = h("div", { class: "stats" });
  const load = (): void => {
    const wait = loadingRows(3);
    wait.classList.add("flush");
    body.replaceChildren(wait);
    Promise.all([import("./screen"), loadArea("stats"), loadSheet("stats")]).then(
      ([m]) => m.mountStats(body, api, { owner: PERMISSION_ROLES["plugin.manage"].includes(me.role), post }),
      (e: unknown) => {
        body.replaceChildren(chunkFailed("stats", e, load, () => !navigator.onLine));
      },
    );
  };
  load();
  return [head(t("admin.nav.stats")), body];
}
