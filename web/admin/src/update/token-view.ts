/**
 * Settings > Update: the stored token as the server lets the owner see it (`POST .../token/view`): its ends or only
 * its length, and one light per permission the blog needs. Read only on a press, after the owner confirms it's them;
 * nothing is kept past the screen, and it is dropped once the token is replaced or forgotten.
 */

import type { Api } from "../api/client";
import type { UpdateTokenNeed, UpdateTokenView } from "../api/model.gen";
import { h } from "../dom";
import { t } from "../i18n";
import { icon } from "../icons";
import { TOKEN_PATH, type TokenOptions, confirmCall } from "./token";

export interface TokenViewPart {
  button: HTMLButtonElement;
  el: HTMLElement;
  clear: () => void;
}

/** What uses a group, and what stops without it; a group this build does not know says only that the blog uses it. */
function words(group: string): { use: string; without: string | null } {
  if (group === "Workers Scripts Write") return { use: t("admin.update.perm_scripts_use"), without: t("admin.update.perm_scripts_missing") };
  if (group === "D1 Write") return { use: t("admin.update.perm_d1_use"), without: t("admin.update.perm_d1_missing") };
  if (group === "Workers R2 Storage Write") return { use: t("admin.update.perm_r2_use"), without: t("admin.update.perm_r2_missing") };
  if (group === "Turnstile Sites Write") return { use: t("admin.update.perm_turnstile_use"), without: t("admin.update.perm_turnstile_missing") };
  if (group === "Account Analytics Read") return { use: t("admin.update.perm_analytics_use"), without: t("admin.update.perm_analytics_missing") };
  if (group === "Account API Tokens Write") return { use: t("admin.update.perm_tokens_use"), without: t("admin.update.perm_tokens_missing") };
  return { use: t("admin.update.perm_other_use"), without: null };
}

/** The light: the state in words, its colour only beside them. Unknown is never shown as missing. */
function light(n: UpdateTokenNeed): HTMLElement {
  if (n.used === false) return h("span", { class: "st" }, t("admin.update.perm_unused"));
  if (n.present === true) return h("span", { class: "st published" }, t("admin.update.perm_ok"));
  if (n.present === false) return h("span", { class: n.required ? "st error" : "st scheduled" }, t("admin.update.perm_missing"));
  return h("span", { class: "st ic" }, icon("help"), t("admin.update.perm_unknown"));
}

function row(n: UpdateTokenNeed): HTMLElement {
  const w = words(n.group);
  const lost = n.used !== false && n.present === false && w.without !== null ? ` ${w.without}` : "";
  return h("li", { class: "upd-perm" }, h("div", { class: "upd-perm-head" }, h("strong", {}, n.group), light(n)), h("p", { class: "hint" }, w.use + lost));
}

function masked(v: UpdateTokenView): string {
  if (v.token_start !== null && v.token_end !== null) return t("admin.update.view_masked", { start: v.token_start, end: v.token_end });
  return t("admin.update.view_length", { length: String(v.token_length ?? 0) });
}

function shown(v: UpdateTokenView): HTMLElement[] {
  const hint = (text: string): HTMLElement => h("p", { class: "hint" }, text);
  const out: HTMLElement[] = [h("p", { class: "upd-masked" }, masked(v))];
  if (v.permissions_unread === "inactive") out.push(h("p", { class: "err", role: "alert" }, t("admin.update.view_inactive")));
  out.push(h("ul", { class: "upd-perms" }, ...v.needed.map(row)));
  if (v.permissions !== null && v.extra.length > 0) out.push(hint(t("admin.update.perm_extra", { names: v.extra.join(", ") })));
  if (v.list_needs_tokens_read) out.push(hint(t("admin.update.token_list_hidden")));
  // A token that is not active was not checked at all: the note about the checks would be noise.
  if (v.lights_read_only && v.permissions_unread !== "inactive") out.push(hint(t("admin.update.view_read_only")));
  return out;
}

/** `waiting`: the panel holds its other token buttons while this one is being answered. `gone`: nothing is stored. */
export function tokenView(api: Api, o: TokenOptions, waiting: (on: boolean) => void, gone: () => void): TokenViewPart {
  const button = h("button", { class: "btn", type: "button" }, t("admin.update.view_show"));
  const el = h("div", { class: "upd-view", role: "status" });
  button.addEventListener("click", () => {
    if (button.disabled || o.offline()) return;
    el.replaceChildren();
    confirmCall<UpdateTokenView>(api, o, {
      at: button,
      waiting,
      id: "upd-view",
      method: "POST",
      path: `${TOKEN_PATH}/view`,
      title: t("admin.update.view_title"),
      body: t("admin.update.view_body"),
      submit: t("admin.update.view_show"),
      busy: t("admin.update.view_busy"),
      fields: {},
      explain: (e) => (e.code === "update.needs_deploy" ? t("admin.update.view_needs_deploy") : e.code === "update.too_many_workers" ? t("admin.update.token_too_many") : undefined),
      ended: (v) => {
        if (!v.stored) return gone();
        el.replaceChildren(...shown(v));
        button.focus();
      },
    });
  });
  return { button, el, clear: () => el.replaceChildren() };
}
