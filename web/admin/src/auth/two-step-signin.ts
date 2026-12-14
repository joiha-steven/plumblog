/**
 * The sign-in card's second step for an account with two-step sign-in: one code field (an
 * authenticator code, or a recovery code after the toggle), Verify and Back. The challenge the
 * password step returned stays in this closure only. Every failure ends as one plain message in
 * the step's alert region.
 */

import type { Api } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";
import { signInTwoStep } from "./flows";
import { field, message } from "./fields";
import { safeNext } from "./next";

export interface StepOptions {
  api: Api;
  challenge: string;
  /** The page's `next` query, checked by `safeNext` before the redirect. */
  next: string | null;
  /** Back to the password form; `notice` is said there (the challenge ran out). */
  back: (notice?: string) => void;
}

/** The code step as a form, ready to take the place of the password form. */
export function twoStepForm(o: StepOptions): HTMLFormElement {
  const code = field({ id: "two-step-code", label: t("admin.auth.two_step_code"), autocomplete: "one-time-code", hint: t("admin.auth.two_step_hint"), mono: true });
  const { input } = code;
  input.setAttribute("inputmode", "numeric");
  const label = code.el.querySelector("label");
  const hint = code.el.querySelector(".hint");
  const alert = h("div", { class: "auth-alert", role: "alert", tabindex: "-1" });
  const submit = h("button", { class: "btn primary lg block", type: "submit" }, t("admin.auth.two_step_verify"));
  const toggle = h("button", { class: "btn quiet block", type: "button" }, t("admin.auth.two_step_use_recovery"));
  const back = h("button", { class: "btn lg block", type: "button", onclick: () => o.back() }, t("admin.auth.two_step_back"));

  const say = (text: string | undefined, invalid = false): void => {
    alert.textContent = text ?? "";
    if (invalid) input.setAttribute("aria-invalid", "true");
    if (text) alert.focus();
  };

  let recovery = false;
  toggle.addEventListener("click", () => {
    recovery = !recovery;
    if (label) label.textContent = recovery ? t("admin.auth.two_step_recovery_code") : t("admin.auth.two_step_code");
    if (hint) hint.textContent = recovery ? t("admin.auth.two_step_recovery_hint") : t("admin.auth.two_step_hint");
    toggle.textContent = recovery ? t("admin.auth.two_step_use_app") : t("admin.auth.two_step_use_recovery");
    input.setAttribute("inputmode", recovery ? "text" : "numeric");
    input.setAttribute("autocomplete", recovery ? "off" : "one-time-code");
    input.value = "";
    input.removeAttribute("aria-invalid");
    say(undefined);
    input.focus();
  });

  let busy = false;
  const setBusy = (on: boolean): void => {
    busy = on;
    for (const b of [submit, toggle, back]) b.disabled = on;
    form.setAttribute("aria-busy", String(on));
    submit.textContent = on ? t("admin.auth.two_step_busy") : t("admin.auth.two_step_verify");
  };

  async function go(): Promise<void> {
    if (busy) return;
    say(undefined);
    const value = input.value.trim();
    if (!value) return say(t("admin.auth.err_two_step_empty"), true);
    setBusy(true);
    const r = await signInTwoStep(o.api, o.challenge, value);
    if (r.ok) {
      // Stay busy: the page is about to change.
      location.assign(safeNext(o.next));
      return;
    }
    setBusy(false);
    if (r.error.code === "auth.two_step_expired") return o.back(t("admin.auth.err_two_step_expired"));
    // A code of the wrong shape is a wrong code to the writer.
    const wrong = r.error.code === "auth.two_step_wrong" || r.error.code === "input.invalid";
    say(wrong ? t("admin.auth.err_two_step_wrong") : (message(r.error, false) ?? t("admin.auth.err_bad_response")), wrong);
    if (wrong) input.select();
  }

  const form = h("form", { novalidate: true, onsubmit: (e: Event) => (e.preventDefault(), void go()) }, alert, code.el, submit, toggle, back);
  // After the card has swapped the forms.
  queueMicrotask(() => input.focus());
  return form;
}

export interface Swap {
  api: Api;
  next: string | null;
  /** The password form, which the code step replaces. */
  form: HTMLFormElement;
  clear: () => void;
  say: (text: string) => void;
  focus: () => void;
}

/**
 * If a sign-in answer is a two-step challenge, swaps the password form for the code step and says
 * so (true). Back, or an expired challenge, returns to the password form with the password cleared.
 */
export function swapForCodeStep(answer: unknown, s: Swap): boolean {
  const { two_step: on, challenge } = answer as { two_step?: boolean; challenge?: string };
  if (!on || !challenge) return false;
  const back = (notice?: string): void => {
    s.clear();
    step.replaceWith(s.form);
    if (notice) s.say(notice);
    else s.focus();
  };
  const step = twoStepForm({ api: s.api, challenge, next: s.next, back });
  s.form.replaceWith(step);
  return true;
}
