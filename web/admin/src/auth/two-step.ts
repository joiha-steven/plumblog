/**
 * The account page's "Two-step sign-in" section (its own chunk, loaded like tokens.ts): off, on,
 * and a passkey-only account where it does not apply. State comes from `two_step` in
 * GET /api/auth/me; every change ends by reading it again, so the screen shows what the server holds.
 */

import type { Api, Me } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";
import { failed, loadingRows, toast } from "../ui";
import { field } from "./fields";
import { type TwoStepState, twoStepCall } from "./flows";
import { codesPanel, panelForm } from "./two-step-parts";
import { codeField, startSetup } from "./two-step-setup";

/** At or under this many left, the line warns. */
const LOW = 3;

/** Someone with the password may be guessing codes: say so while it matters, from the first. */
function wrongLine(n: number): HTMLElement[] {
  return n > 0 ? [h("p", { class: "ts-wrong ts-warn" }, t("admin.account.two_step_wrong_since", { count: n }))] : [];
}

export function mountTwoStep(me: Me, api: Api): HTMLElement {
  const body = h("div", { class: "ts" });
  const section = h("section", { class: "sec", "aria-labelledby": "acct-two-step" }, h("h2", { id: "acct-two-step" }, t("admin.account.two_step")), body);

  async function load(): Promise<void> {
    body.replaceChildren(loadingRows(1));
    const r = await api.call<{ two_step?: TwoStepState }>("GET", "/api/auth/me");
    if (!r.ok) return body.replaceChildren(failed(r.error, () => void load()));
    // An older Worker has no two-step: the section has nothing to say.
    if (!r.value.two_step) {
      section.hidden = true;
      section.setAttribute("data-off", "");
      return;
    }
    draw(r.value.two_step);
  }

  function draw(s: TwoStepState): void {
    if (!s.has_password) return body.replaceChildren(h("p", { class: "hint" }, t("admin.account.two_step_no_password")));
    const slot = h("div", { class: "ts-slot" });
    const reload = (): void => void load();
    if (!s.on) {
      const turnOn = h("button", { class: "btn", type: "button", "aria-expanded": "false" }, t("admin.account.two_step_turn_on"));
      const close = (): void => {
        slot.replaceChildren();
        turnOn.setAttribute("aria-expanded", "false");
        turnOn.focus();
      };
      turnOn.addEventListener("click", () => {
        turnOn.setAttribute("aria-expanded", "true");
        startSetup({ api, me, slot, cancel: close, finished: reload });
      });
      return body.replaceChildren(h("p", { class: "hint" }, t("admin.account.two_step_hint")), h("div", { class: "btn-row" }, turnOn), slot);
    }
    const low = s.recovery_left <= LOW;
    const fresh = h("button", { class: "btn", type: "button", onclick: () => manage("recovery") }, t("admin.account.two_step_new_codes"));
    const off = h("button", { class: "btn danger", type: "button", onclick: () => manage("disable") }, t("admin.account.two_step_turn_off"));
    body.replaceChildren(
      h("p", { class: "ts-status" }, t("admin.account.two_step_on")),
      h("p", { class: `ts-left${low ? " ts-warn" : ""}` }, low ? t("admin.account.two_step_left_low", { count: s.recovery_left }) : t("admin.account.two_step_left", { count: s.recovery_left })),
      ...wrongLine(s.wrong_since_sign_in ?? 0),
      h("div", { class: "btn-row" }, fresh, off),
      slot,
    );

    /** New recovery codes or turning off: the password and a code, in a panel under the buttons. */
    function manage(kind: "recovery" | "disable"): void {
      const opener = kind === "recovery" ? fresh : off;
      const close = (): void => {
        slot.replaceChildren();
        opener.focus();
      };
      const pw = field({ id: `ts-${kind}-password`, label: t("admin.auth.password"), type: "password", autocomplete: "current-password", compact: true });
      const code = codeField(`ts-${kind}-code`, t("admin.account.two_step_manage_code"), t("admin.account.two_step_manage_code_hint"));
      code.input.setAttribute("autocomplete", "off");
      const recovery = kind === "recovery";
      const form = panelForm({
        lead: [h("strong", {}, recovery ? t("admin.account.two_step_new_codes_title") : t("admin.account.two_step_off_title")), h("p", { class: "hint" }, recovery ? t("admin.account.two_step_new_codes_hint") : t("admin.account.two_step_off_hint"))],
        pw,
        code,
        submit: recovery ? t("admin.account.two_step_new_codes_submit") : t("admin.account.two_step_off_submit"),
        busy: t("admin.account.two_step_busy"),
        danger: !recovery,
        run: () => twoStepCall(api, kind, { code: code.input.value.trim() }, { login: me.login, password: pw.input.value }),
        done: (v) => {
          if (recovery) return slot.replaceChildren(codesPanel((v as { recovery_codes: string[] }).recovery_codes, reload));
          toast(t("admin.account.two_step_toast_off"));
          reload();
        },
        cancel: close,
      });
      slot.replaceChildren(form);
      pw.input.focus();
    }
  }

  void load();
  return section;
}
