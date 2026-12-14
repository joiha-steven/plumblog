/**
 * Turning two-step sign-in on: password, then the QR code and setup key with a first code, then
 * the recovery codes (shown once). `slot` is the panel area of the section; `finished` runs
 * when the writer closes the codes, and `cancel` when they drop out before.
 */

import type { Api, Me } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";
import { toast } from "../ui";
import { field } from "./fields";
import { type TwoStepSetup, twoStepCall } from "./flows";
import { codesPanel, panelForm, qrSvg, secretRow } from "./two-step-parts";

export interface SetupOptions {
  api: Api;
  me: Me;
  slot: HTMLElement;
  cancel: () => void;
  finished: () => void;
}

/** The code field every step that takes a code uses. */
export const codeField = (id: string, label: string, hint?: string): ReturnType<typeof field> =>
  field({ id, label, autocomplete: "one-time-code", ...(hint ? { hint } : {}), mono: true, compact: true });

/** Step one: the password. */
export function startSetup(o: SetupOptions): void {
  const pw = field({ id: "ts-setup-password", label: t("admin.auth.password"), type: "password", autocomplete: "current-password", compact: true });
  const form = panelForm({
    lead: [h("strong", {}, t("admin.account.two_step_setup_title")), h("p", { class: "hint" }, t("admin.account.two_step_setup_hint"))],
    pw,
    submit: t("admin.account.two_step_continue"),
    busy: t("admin.account.two_step_continue_busy"),
    run: () => twoStepCall<TwoStepSetup>(o.api, "setup", {}, { login: o.me.login, password: pw.input.value }),
    done: (v) => void scan(o, v as TwoStepSetup),
    cancel: o.cancel,
  });
  o.slot.replaceChildren(form);
  pw.input.focus();
}

/** Step two: scan or type the key, then prove it works with a code. */
async function scan(o: SetupOptions, s: TwoStepSetup): Promise<void> {
  // Drawn here, not by the Worker: the encoder is its own chunk, fetched only when this step shows.
  const qr = await import("./qr").then((m) => m.qrPath(s.uri), (e: unknown) => (console.error("admin two-step: the QR encoder did not load", e), null));
  if (!qr) {
    console.error("admin two-step: the setup URI cannot be drawn as a QR code", s.uri.length);
    toast(t("admin.auth.err_bad_response"), 5000);
    return o.cancel();
  }
  const code = codeField("ts-enable-code", t("admin.account.two_step_code"), t("admin.account.two_step_code_hint"));
  code.input.setAttribute("inputmode", "numeric");
  const form = panelForm({
    lead: [h("strong", {}, t("admin.account.two_step_scan_title")), h("p", { class: "hint" }, t("admin.account.two_step_scan_hint")), h("div", { class: "ts-scan" }, qrSvg(qr), secretRow(s.secret))],
    code,
    after: [h("p", { class: "hint" }, t("admin.account.two_step_signs_out"))],
    submit: t("admin.account.two_step_enable"),
    busy: t("admin.account.two_step_enable_busy"),
    run: () => twoStepCall<{ recovery_codes: string[] }>(o.api, "enable", { code: code.input.value.trim() }),
    done: (v) => (toast(t("admin.account.two_step_toast_on")), o.slot.replaceChildren(codesPanel((v as { recovery_codes: string[] }).recovery_codes, o.finished))),
    cancel: o.cancel,
  });
  o.slot.replaceChildren(form);
  code.input.focus();
}
