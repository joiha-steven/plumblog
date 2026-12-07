/** The confirm popup of "Done, start over": clearing a finished run drops its restore point from this page (the system log keeps it), so it asks first. */

import type { Api } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";
import { closePop, openPop } from "../ui";
import { RUN_PATH } from "./run";
import type { Run } from "./types";
import { callText } from "./view";

/** `done` runs once the server dropped the run. */
export function confirmDismiss(api: Api, offline: () => boolean, anchor: HTMLElement, done: () => void): void {
  const stay = h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel"));
  const go = h("button", { class: "btn danger", type: "button" }, t("admin.update.dismiss_confirm"));
  const note = h("div", { class: "auth-alert", role: "alert" });
  go.addEventListener("click", () => {
    if (offline()) return;
    go.disabled = true;
    void api.call<Run>("POST", RUN_PATH, { action: "dismiss" }).then((r) => {
      go.disabled = false;
      if (!r.ok) {
        console.error(`admin update: dismiss failed: ${r.error.code} (${r.error.status})`);
        note.textContent = callText(r.error);
        return;
      }
      closePop(false);
      done();
    });
  });
  openPop(anchor, h("div", { class: "confirm" }, h("div", { class: "confirm-q" }, h("strong", {}, t("admin.update.dismiss_title")), h("p", { class: "hint" }, t("admin.update.dismiss_body"))), note, h("div", { class: "btn-row end" }, stay, go)), t("admin.update.dismiss_title"));
}
