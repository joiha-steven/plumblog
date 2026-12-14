/**
 * Form pieces the signed-out pages share with the account page and its tokens: a labelled field
 * and the one plain message for a failure. Apart from screens.ts so the account page does not
 * load the sign-in screens (their shared chunk cost the page's first paint a round trip).
 */

import type { ApiError } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";
import { limitText } from "../ui";

export type Kind = "signin" | "setup" | "invite" | "reset";

export interface Field {
  el: HTMLElement;
  input: HTMLInputElement;
}

/** `compact`: the admin's own field height (`--ctl`, like the selects beside it) instead of the sign-in screens' taller one. */
export function field(o: { id: string; label: string; type?: string; autocomplete: string; value?: string; hint?: string; mono?: boolean; compact?: boolean }): Field {
  const hintId = `${o.id}-hint`;
  const input = h("input", {
    class: `input${o.compact ? "" : " lg"}${o.mono ? " mono" : ""}`,
    id: o.id,
    name: o.id,
    type: o.type ?? "text",
    autocomplete: o.autocomplete,
    autocapitalize: "off",
    spellcheck: "false",
    required: true,
    "aria-describedby": o.hint ? hintId : null,
  });
  if (o.value) input.value = o.value;
  input.addEventListener("input", () => input.removeAttribute("aria-invalid"));
  const el = h("div", { class: "field" }, h("label", { for: o.id }, o.label), input, o.hint ? h("span", { class: "hint", id: hintId }, o.hint) : null);
  return { el, input };
}

export const chars = (s: string): number => [...s].length;

/** The one message for a failure, or undefined when nothing should be said (a dismissed prompt). */
export function message(e: ApiError, passkey: boolean, kind?: Kind): string | undefined {
  switch (e.code) {
    case "cancelled":
      return undefined;
    case "auth.invalid_credentials":
      return t("admin.auth.err_invalid_credentials");
    case "auth.locked":
    case "auth.turnstile_required":
      return t("admin.auth.err_locked");
    case "auth.two_step_wrong":
      return t("admin.auth.err_two_step_wrong");
    case "auth.two_step_expired":
      return t("admin.auth.err_two_step_expired");
    case "two_step.no_password":
      return t("admin.auth.err_two_step_no_password");
    case "settings.origin_missing":
      return t("admin.auth.err_origin");
    case "setup.invalid":
      return kind === "reset" ? t("admin.auth.err_reset_invalid") : t("admin.auth.err_setup_invalid");
    case "setup.secret_weak":
      return t("admin.auth.err_setup_secret_weak");
    case "auth.reset_expired":
      return t("admin.auth.err_reset_expired");
    case "store.conflict":
      return kind === "reset" ? t("admin.auth.err_login_taken") : t("admin.auth.err_bad_response");
    case "invite.invalid":
      return t("admin.auth.err_invite_invalid");
    case "input.invalid":
      return t("admin.auth.err_input");
    case "unsupported":
      return passkey ? t("admin.auth.err_unsupported") : t("admin.auth.err_insecure");
    case "network":
      return t("admin.auth.err_network");
    // Token create and both passkey add steps (options, verify) count as writes (#235); a revoke never does.
    case "api.rate_limited":
      return t("admin.auth.err_rate_limited");
    case "api.daily_write_limit":
      return limitText(e, (time) => t("admin.auth.err_daily_write_limit", { time })) ?? t("admin.state.error_hint", { code: e.code });
    default:
      return limitText(e) ?? t("admin.auth.err_bad_response");
  }
}
