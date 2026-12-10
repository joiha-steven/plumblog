/**
 * Settings > Update: the owner's switch "Allow updates from the admin" (`admin_updates`, off by default).
 * It is saved at once and alone, as a session-only setting; the server refuses a start while it is off.
 */

import type { Api } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";
import { toast } from "../ui";

export const ALLOW_PATH = "/api/v1/settings/admin_updates";

export interface AllowPanel {
  el: HTMLElement;
  /** The server's value, read again: the switch follows it. */
  set: (allowed: boolean) => void;
}

export interface AllowOptions {
  allowed: boolean;
  offline: () => boolean;
  /** The saved value changed: the screen draws again. */
  changed: (allowed: boolean) => void;
}

export function allowPanel(api: Api, o: AllowOptions): AllowPanel {
  let saved = o.allowed;
  let busy = false;
  const sw = h("input", { class: "sw", type: "checkbox", role: "switch", id: "upd-allow", "aria-describedby": "upd-allow-hint" });
  sw.checked = saved;
  const err = h("span", { class: "err", id: "upd-allow-err", hidden: true });
  const el = h(
    "div",
    { class: "field upd-allow" },
    h("div", { class: "lab between acts" }, h("label", { class: "opt", for: "upd-allow" }, t("admin.update.admin_label")), h("label", { class: "sw-hit", for: "upd-allow" }, sw)),
    h("span", { class: "hint", id: "upd-allow-hint" }, t("admin.update.admin_hint")),
    err,
  );
  const paint = (): void => {
    sw.disabled = busy || o.offline();
  };
  paint();
  addEventListener("online", paint);
  addEventListener("offline", paint);

  sw.addEventListener("change", () => {
    const want = sw.checked;
    err.hidden = true;
    if (busy || o.offline()) {
      sw.checked = saved;
      return;
    }
    busy = true;
    paint();
    void api.call<undefined>("PUT", ALLOW_PATH, { value: want }, true).then((r) => {
      busy = false;
      if (!r.ok) {
        console.error(`admin update: saving the switch failed: ${r.error.code} (${r.error.status})`);
        sw.checked = saved;
        err.textContent = r.error.code === "auth.forbidden" ? t("admin.update.err_forbidden") : t("admin.update.err_call", { code: r.error.code });
        err.hidden = false;
        paint();
        return;
      }
      saved = want;
      paint();
      toast(want ? t("admin.update.admin_on_toast") : t("admin.update.admin_off_toast"));
      o.changed(want);
    });
  });
  return {
    el,
    set: (v) => {
      saved = v;
      sw.checked = v;
    },
  };
}
