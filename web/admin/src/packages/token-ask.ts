/**
 * A change that redeploys a plugin's background part needs the Cloudflare token when the blog holds none, or the held
 * one is refused: the one-click update's own token field and wording, in the row, then the same change sent again.
 */

import type { Api } from "../api/client";
import type { UpdateStatus } from "../api/model.gen";
import { h } from "../dom";
import { t } from "../i18n";
import { tokenPanel } from "../update/token";
import { errorText } from "../update/view";

/**
 * Puts the prompt into `slot` (a `.pk-token`; any other open one closes, as its field has one id). `code` is the server's
 * refusal; `resend` makes the change again with the pasted token, or without one when the blog remembers it.
 */
export async function askToken(slot: HTMLElement, api: Api, code: string, offline: () => boolean, resend: (token?: string) => void): Promise<void> {
  const status = await api.call<UpdateStatus>("GET", "/api/v1/update");
  if (!status.ok) console.error(`admin plugins: reading the update status failed: ${status.error.code} (${status.error.status})`);
  // Who is signed in: keeping the token asks them to confirm it's them, with their login.
  const me = await api.me();
  if (!me.ok) {
    console.error(`admin plugins: reading the signed-in user failed: ${me.error.code} (${me.error.status})`);
    slot.replaceChildren(h("p", { class: "auth-alert", role: "alert" }, errorText(me.error.code)));
    return;
  }
  const panel = tokenPanel(api, { remembered: status.ok && status.value.remember_token, me: me.value, offline });
  const why = errorText(code);
  const go = h("button", { class: "btn primary", type: "button" }, t("admin.options.server_continue"));
  const stay = h("button", { class: "btn", type: "button", onclick: () => slot.replaceChildren() }, t("admin.common.cancel"));
  go.addEventListener("click", () => {
    if (offline()) return;
    if (panel.missing()) return;
    const token = panel.read();
    slot.replaceChildren();
    resend(token || undefined);
  });
  for (const other of document.querySelectorAll(".pk-token")) other.replaceChildren();
  // With a remembered token there is no field to hang the reason on.
  const note = panel.remembered() ? h("p", { class: "auth-alert", role: "alert" }, why) : null;
  slot.replaceChildren(...[note, panel.el, h("div", { class: "btn-row end" }, stay, go)].filter((e): e is HTMLElement => e !== null));
  if (!note) panel.ask(why);
}
