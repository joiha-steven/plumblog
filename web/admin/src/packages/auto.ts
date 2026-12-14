/**
 * The row's switch "Update patch versions automatically" (decision 2026-12-11-package-auto-update): the setting
 * `package_auto_update` holds the packages (`theme:<id>` / `plugin:<id>`) the daily run may update by itself, patch
 * versions only. It is saved at once and alone, as a session-only setting; the list's rows carry `auto_update: true` for
 * a switched-on package, so the switch always follows the server's list.
 */

import type { Api } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";
import { toast } from "../ui";

export const AUTO_PATH = "/api/v1/settings/package_auto_update";

export interface AutoRow {
  kind: string;
  id: string;
  status: string;
  auto_update?: boolean | null;
}

export interface AutoHooks<R extends AutoRow> {
  api: Api;
  offline: () => boolean;
  busy: () => boolean;
  /** Locks the block for this write; the returned function unlocks it. */
  lock: () => () => void;
  /** The block's rows now. */
  rows: () => R[];
  /** The rows with the saved switch applied. */
  done: (rows: R[]) => void;
  /** Whether the row's plugin has a background part that is switched on: its updates wait for a click. */
  background?: (r: R) => boolean;
}

const entry = (r: AutoRow): string => `${r.kind}:${r.id}`;

/** The switch for the row in use, or null for any other row (one switch per package). */
export function autoSwitch<R extends AutoRow>(r: R, x: AutoHooks<R>): HTMLElement | null {
  if (r.status !== "active") return null;
  const key = `auto-${r.kind}-${r.id.replace("/", "-")}`;
  const sw = h("input", { class: "sw", type: "checkbox", role: "switch", id: key, "aria-describedby": `${key}-hint` });
  sw.checked = r.auto_update === true;
  const err = h("span", { class: "err", hidden: true });
  sw.addEventListener("change", () => {
    const want = sw.checked;
    err.hidden = true;
    if (x.busy() || x.offline()) {
      sw.checked = !want;
      return;
    }
    const others = new Set(x.rows().filter((p) => p.auto_update === true && entry(p) !== entry(r)).map(entry));
    if (want) others.add(entry(r));
    const unlock = x.lock();
    void x.api
      .call<undefined>("PUT", AUTO_PATH, { value: [...others].sort() }, true)
      .then(
        (res) => {
          if (!res.ok) {
            console.error(`admin packages: saving the automatic update switch failed: ${res.error.code} (${res.error.status})`);
            sw.checked = !want;
            err.textContent = t("admin.packages.auto_err");
            err.hidden = false;
            return;
          }
          x.done(x.rows().map((p) => (entry(p) === entry(r) ? { ...p, auto_update: want || undefined } : p)));
          toast(want ? t("admin.packages.auto_on_toast", { id: r.id }) : t("admin.packages.auto_off_toast", { id: r.id }));
        },
        (e: unknown) => {
          console.error("admin packages: saving the automatic update switch failed unexpectedly", e);
          sw.checked = !want;
          err.textContent = t("admin.packages.auto_err");
          err.hidden = false;
        },
      )
      .finally(unlock);
  });
  return h(
    "div",
    { class: "field pk-auto" },
    h("div", { class: "lab between acts" }, h("label", { class: "opt", for: key }, t("admin.packages.auto_label")), h("label", { class: "sw-hit", for: key }, sw)),
    // Such a plugin's update redeploys the plugin Worker, which needs the owner's Cloudflare token: never by itself.
    h("span", { class: "hint", id: `${key}-hint` }, x.background?.(r) ? t("admin.packages.auto_hint_background") : t("admin.packages.auto_hint")),
    err,
  );
}
