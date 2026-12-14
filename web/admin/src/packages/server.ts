/**
 * A plugin's background part, as the owner is told before and after install (decision 2026-12-13-plugin-worker): that it
 * runs in the background, when, what it may read, which outside sites it connects to, and why it cannot run.
 * The facts are what the author's manifest says; every host is shown as text.
 */

import type { Api } from "../api/client";
import type { PluginServerFacts } from "../api/model.gen";
import { h } from "../dom";
import { loadArea, t } from "../i18n";

function when(event: string): string | null {
  switch (event) {
    case "hourly":
      return t("admin.options.server_on_hourly");
    case "daily":
      return t("admin.options.server_on_daily");
    case "post.published":
      return t("admin.options.server_on_publish");
    case "post.updated":
      return t("admin.options.server_on_update");
    case "comment.approved":
      return t("admin.options.server_on_comment");
    default:
      return null;
  }
}

export function reads(permission: string): string | null {
  switch (permission) {
    case "posts.read":
      return t("admin.options.server_read_posts");
    case "comments.read":
      return t("admin.options.server_read_comments");
    default:
      return null;
  }
}

const said = (codes: string[], word: (code: string) => string | null): string => codes.map(word).filter((w): w is string => w !== null).join(", ");

/** The outside sites a plugin connects to, from its background part and from readers' browsers. */
function hostLines(server: string[], browser: string[]): string[] {
  const out: string[] = [];
  if (server.length) out.push(t("admin.options.server_hosts", { hosts: server.join(", ") }));
  if (browser.length) out.push(t("admin.options.server_browser_hosts", { hosts: browser.join(", ") }));
  return out.length ? out : [t("admin.options.server_hosts_none")];
}

/** The block under a plugin's name: the label, then one line each for when, what it reads and where it connects. */
export function serverBlock(s: PluginServerFacts, browserHosts: string[]): HTMLElement {
  const times = said(s.events, when);
  const what = said(s.permissions, reads);
  const lines = [
    times ? t("admin.options.server_events", { when: times }) : null,
    what ? t("admin.options.server_reads", { what }) : t("admin.options.server_reads_nothing"),
    ...hostLines(s.hosts, browserHosts),
  ];
  return h("div", { class: "pk-server" }, h("strong", {}, t("admin.options.server_background")), ...lines.map((line) => (line ? h("p", {}, line) : null)));
}

/** The line while a change redeploys a background part: several seconds with nothing else to see. */
export const busyText = (): string => t("admin.options.server_setting_up");

/** A failed redeploy, which the server undid. */
export function deployFailure(code: string): string {
  if (code === "update.run_busy") return t("admin.options.server_busy");
  if (code === "update.admin_disabled") return t("admin.options.server_admin_off");
  return stoppedPartway(code) ? t("admin.options.server_partial") : t("admin.options.server_failed");
}

/** A redeploy that changed some things on Cloudflare before it failed: running it again finishes it. */
const stoppedPartway = (code: string): boolean => code === "update.partial";

/**
 * What to add to "the plugin is off" about a redeploy that failed after the switch-off stood: only what says more than
 * that and is still true, so never "nothing changed".
 */
export function offReason(code: string): string {
  if (code === "update.run_busy") return t("admin.options.server_busy_retry");
  return code === "update.admin_disabled" ? t("admin.options.server_admin_off") : "";
}

const retryRow = (slot: HTMLElement, again: () => void): HTMLElement =>
  h("div", { class: "btn-row end" }, h("button", { class: "btn", type: "button", onclick: () => (slot.replaceChildren(), again()) }, t("admin.state.retry")));

/** A button alone in the slot, for a row that already says what went wrong. */
export const retryKey = (slot: HTMLElement, again: () => void): void => slot.replaceChildren(retryRow(slot, again));

/** Says so in the row's `.pk-token` slot, with a button that makes the same change again. */
export function retryLine(slot: HTMLElement, text: string, again: () => void): void {
  slot.replaceChildren(h("p", { class: "auth-alert", role: "alert" }, text), retryRow(slot, again));
}

/** Whether the refusal is one a pasted token answers (token-ask.ts). */
export const wantsToken = (code: string): boolean => /^update\.(token_missing|token_invalid|token_rejected|account_mismatch)$/.test(code);

/**
 * A refused redeploy answered in the row's `.pk-token` slot: Try again after one that stopped partway, the token prompt
 * (token-ask.ts, loaded on the first refusal) for a token refusal; `again` makes the same change with `sent`, or with the
 * token pasted now. Null when it is neither.
 */
export function answerInRow(slot: HTMLElement, api: Api, code: string, offline: () => boolean, again: (token?: string) => void, sent?: string): Promise<void> | null {
  if (stoppedPartway(code)) return Promise.resolve(retryLine(slot, deployFailure(code), () => again(sent)));
  if (!wantsToken(code)) return null;
  // account, auth: keeping the token asks the owner to confirm it is them (update/token.ts).
  return Promise.all([import("./token-ask"), loadArea("update"), loadArea("account"), loadArea("auth")]).then(([m]) => m.askToken(slot, api, code, offline, again));
}
