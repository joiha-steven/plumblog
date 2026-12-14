/**
 * Pieces of the account's two-step section (two-step.ts, two-step-setup.ts): the form every
 * step shares, the QR code as SVG, the setup key and the recovery code list. Every failure ends
 * as one plain message in the form's alert region.
 */

import type { ApiError, Result } from "../api/client";
import { type Child, h } from "../dom";
import { t } from "../i18n";
import { type Field, message } from "./fields";

const SVG = "http://www.w3.org/2000/svg";

/** The one message for a failure of a two-step call. */
function explain(e: ApiError): string {
  switch (e.code) {
    case "auth.invalid_credentials":
      return t("admin.account.err_wrong_password");
    case "auth.reauth_required":
      return t("admin.account.err_reauth");
    case "store.conflict":
      return t("admin.account.err_two_step_conflict");
    case "input.invalid":
      return t("admin.auth.err_two_step_wrong");
    default:
      return message(e, false) ?? t("admin.auth.err_bad_response");
  }
}

export interface PanelOptions {
  /** Above the fields: a title and a hint. */
  lead: Child[];
  /** The password field, when the step asks for it; the code field likewise. */
  pw?: Field;
  code?: Field;
  /** Between the fields and the buttons. */
  after?: Child[];
  submit: string;
  busy: string;
  danger?: boolean;
  run: () => Promise<Result<unknown>>;
  done: (value: unknown) => void;
  cancel: () => void;
}

/** A quiet panel (as "Add a passkey") with up to two fields, that runs one call and names its failure. */
export function panelForm(o: PanelOptions): HTMLFormElement {
  const alert = h("div", { class: "auth-alert", role: "alert", tabindex: "-1" });
  const cancel = h("button", { class: "btn", type: "button", onclick: o.cancel }, t("admin.common.cancel"));
  const submit = h("button", { class: o.danger ? "btn danger" : "btn primary", type: "submit" }, o.submit);
  const say = (text: string | undefined, at?: HTMLInputElement): void => {
    alert.textContent = text ?? "";
    at?.setAttribute("aria-invalid", "true");
    if (text) alert.focus();
  };
  let busy = false;
  async function go(): Promise<void> {
    if (busy) return;
    say(undefined);
    if (o.pw && !o.pw.input.value) return say(t("admin.account.err_password_empty"), o.pw.input);
    if (o.code && !o.code.input.value.trim()) return say(t("admin.auth.err_two_step_empty"), o.code.input);
    busy = true;
    form.setAttribute("aria-busy", "true");
    submit.disabled = cancel.disabled = true;
    submit.textContent = o.busy;
    const r = await o.run();
    busy = false;
    form.setAttribute("aria-busy", "false");
    submit.disabled = cancel.disabled = false;
    submit.textContent = o.submit;
    if (r.ok) return o.done(r.value);
    const { code } = r.error;
    const at = code === "auth.invalid_credentials" ? o.pw?.input : code === "auth.two_step_wrong" || code === "input.invalid" ? o.code?.input : undefined;
    say(explain(r.error), at);
    at?.select();
  }
  const form = h(
    "form",
    { class: "acct-panel", novalidate: true, onsubmit: (e: Event) => (e.preventDefault(), void go()) },
    ...o.lead,
    ...(o.pw ? [o.pw.el] : []),
    ...(o.code ? [o.code.el] : []),
    ...(o.after ?? []),
    alert,
    h("div", { class: "btn-row end" }, cancel, submit),
  );
  return form;
}

/** A button that copies `text`; `status` says whether it worked (a refused clipboard selects nothing, the text stays on screen). */
export function copyButton(label: string, text: () => string, status: HTMLElement): HTMLButtonElement {
  return h(
    "button",
    {
      class: "btn",
      type: "button",
      onclick: () => {
        void navigator.clipboard.writeText(text()).then(
          () => (status.textContent = t("admin.account.two_step_copied")),
          (e: unknown) => {
            console.error("admin two-step: the clipboard refused the text", e);
            status.textContent = t("admin.account.two_step_copy_failed");
          },
        );
      },
    },
    label,
  );
}

/** The QR code as SVG: ink on a light square in both themes (a scanner needs dark on light). Built with DOM calls, never markup. */
export function qrSvg(qr: { size: number; path: string }): SVGSVGElement {
  const svg = document.createElementNS(SVG, "svg");
  svg.setAttribute("class", "qr");
  svg.setAttribute("viewBox", `0 0 ${qr.size} ${qr.size}`);
  svg.setAttribute("role", "img");
  svg.setAttribute("aria-label", t("admin.account.two_step_qr"));
  svg.setAttribute("shape-rendering", "crispEdges");
  const path = document.createElementNS(SVG, "path");
  path.setAttribute("d", qr.path);
  svg.append(path);
  return svg;
}

/** The setup key in groups of four, with its Copy button. */
export function secretRow(secret: string): HTMLElement {
  const status = h("p", { class: "hint", role: "status" });
  const grouped = secret.replace(/(.{4})(?=.)/g, "$1 ");
  return h(
    "div",
    { class: "ts-secret" },
    h("span", { class: "label", id: "ts-secret-l" }, t("admin.account.two_step_secret")),
    h("div", { class: "copyrow" }, h("code", { class: "ts-key", "aria-labelledby": "ts-secret-l" }, grouped), copyButton(t("admin.account.two_step_copy"), () => secret, status)),
    status,
  );
}

/** The ten recovery codes, shown once, with Copy all and Done. */
export function codesPanel(codes: string[], done: () => void): HTMLElement {
  const status = h("p", { class: "hint", role: "status" });
  const doneBtn = h("button", { class: "btn primary", type: "button", onclick: done }, t("admin.account.two_step_done"));
  const panel = h(
    "div",
    { class: "acct-panel", role: "group", "aria-labelledby": "ts-codes-h" },
    h("strong", { id: "ts-codes-h" }, t("admin.account.two_step_codes_title")),
    h("p", { class: "hint" }, t("admin.account.two_step_codes_hint")),
    h("ul", { class: "ts-codes" }, ...codes.map((c) => h("li", {}, c))),
    status,
    h("div", { class: "btn-row end" }, copyButton(t("admin.account.two_step_copy_all"), () => codes.join("\n"), status), doneBtn),
  );
  queueMicrotask(() => doneBtn.focus());
  return panel;
}
