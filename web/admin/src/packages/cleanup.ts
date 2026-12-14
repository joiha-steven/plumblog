/**
 * After a plugin with a background part is removed, the jobs deploy takes that part off Cloudflare. The plugin is
 * already gone whatever this answers, so every failure keeps a way to run it again.
 */

import type { Api } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";
import { answerInRow, busyText, deployFailure, retryLine } from "./server";

export interface Cleanup {
  api: Api;
  /** A `.pk-token` near the focus: progress, the token prompt and Try again are drawn here. */
  slot: HTMLElement;
  id: string;
  offline: () => boolean;
  /** Turns the block's buttons off and returns what turns them on again. */
  lock: () => () => void;
  done: () => void;
}

export function clearBackground(c: Cleanup, token?: string): void {
  const again = (pasted?: string): void => clearBackground(c, pasted);
  const failed = (): void => retryLine(c.slot, t("admin.packages.removed_deploy_failed", { id: c.id }), () => again(token));
  if (c.offline()) return retryLine(c.slot, t("admin.state.network_title"), () => again(token));
  c.slot.replaceChildren(h("p", { class: "hint" }, busyText()));
  const unlock = c.lock();
  void c.api
    .call("POST", "/api/v1/plugins/jobs/deploy", token ? { token } : {})
    .then((x) => {
      unlock();
      c.slot.replaceChildren();
      if (x.ok) return c.done();
      console.error(`admin packages: the jobs deploy after removing ${c.id} failed: ${x.error.code} (${x.error.status})`);
      // The plugin is gone already; say what has to be switched on before trying again.
      if (x.error.code === "update.admin_disabled") return retryLine(c.slot, deployFailure(x.error.code), () => again(token));
      return answerInRow(c.slot, c.api, x.error.code, c.offline, again, token) ?? failed();
    })
    .catch((e: unknown) => {
      console.error("admin packages: the jobs deploy after a remove failed unexpectedly", e);
      unlock();
      failed();
    });
}
