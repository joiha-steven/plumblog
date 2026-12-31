/**
 * The "confirm it's you" form (password or passkey) shared by every action that asks for
 * re-authentication: adding or removing a passkey (account.ts), creating an API token (tokens.ts),
 * the update token (update/token.ts), and who has an account (users-confirm.ts, users-invite.ts).
 * Every failure ends as one plain message in the form's alert region, never a raw code.
 */

import type { Api, ApiError, Me, Result } from "../api/client";
import { type Child, h } from "../dom";
import { t } from "../i18n";
import type { Reauth } from "./flows";
import { field, message } from "./fields";

type Kind = "add" | "remove" | "token";

/** The one message for a failure, or undefined when nothing should be said (a dismissed prompt). */
function explain(e: ApiError, kind: Kind): string | undefined {
  switch (e.code) {
    case "cancelled":
      return undefined;
    case "auth.invalid_credentials":
      return t("admin.account.err_wrong_password");
    case "auth.reauth_required":
      return t("admin.account.err_reauth");
    case "auth.locked":
      return t("admin.auth.err_locked");
    case "store.conflict":
      return kind === "remove" ? t("admin.account.err_conflict") : message(e, true);
    case "settings.origin_missing":
      return t("admin.account.err_origin");
    case "unsupported":
      return kind === "token" ? message(e, true) : t("admin.account.err_unsupported");
    default:
      return message(e, true);
  }
}

export interface FormOptions {
  api: Api;
  me: Me;
  kind: Kind;
  /** Makes element ids unique when two forms could be on the page. */
  id: string;
  cls: string;
  /** Above the choice: a title, a hint, the name field. */
  lead: Child[];
  submit: string;
  busy: string;
  danger?: boolean;
  /** A mistake to name before anything is sent. */
  validate?: () => { text: string; at: HTMLInputElement; /** Names the mistake beside the field instead of in the alert. */ err?: HTMLElement } | undefined;
  /** Wording for failures of the action itself; undefined falls back to the shared messages. */
  explain?: (e: ApiError) => string | undefined;
  /** Runs when the form is idle again after a request (it may re-disable the buttons, e.g. offline). */
  settled?: () => void;
  run: (how: Reauth) => Promise<Result<unknown>>;
  done: () => void;
  cancel: () => void;
}

/** A form asking the writer to prove it is them (password or passkey), then running the action. */
export function reauthForm(o: FormOptions): HTMLFormElement {
  let how: "password" | "passkey" = "password";
  const pw = field({ id: `${o.id}-password`, label: t("admin.auth.password"), type: "password", autocomplete: "current-password", compact: true });
  const note = h("p", { class: "hint", hidden: true }, t("admin.account.confirm_passkey_hint"));
  const choices = (["password", "passkey"] as const).map((v) =>
    h(
      "button",
      {
        type: "button",
        "aria-pressed": String(v === how),
        onclick: () => {
          how = v;
          for (const b of choices) b.setAttribute("aria-pressed", String(b === choices[v === "password" ? 0 : 1]));
          pw.el.hidden = v !== "password";
          note.hidden = v !== "passkey";
          say(undefined);
        },
      },
      v === "password" ? t("admin.account.confirm_password") : t("admin.account.confirm_passkey"),
    ),
  );
  const label = h("div", { class: "label", id: `${o.id}-who` }, t("admin.account.confirm_who"));
  const alert = h("div", { class: "auth-alert", role: "alert", tabindex: "-1" });
  const cancel = h("button", { class: "btn", type: "button", onclick: o.cancel }, t("admin.common.cancel"));
  const submit = h("button", { class: o.danger ? "btn danger" : "btn primary", type: "submit" }, o.submit);

  const say = (text: string | undefined, invalid?: HTMLInputElement): void => {
    alert.textContent = text ?? "";
    invalid?.setAttribute("aria-invalid", "true");
    if (text) alert.focus();
  };

  let busy = false;

  async function go(): Promise<void> {
    if (busy) return;
    say(undefined);
    const bad = o.validate?.();
    if (bad?.err) {
      bad.err.textContent = bad.text;
      bad.at.setAttribute("aria-invalid", "true");
      bad.at.setAttribute("aria-describedby", `${bad.at.id}-hint ${bad.err.id}`);
      bad.at.focus();
      return;
    }
    if (bad) return say(bad.text, bad.at);
    let proof: Reauth;
    if (how === "passkey") proof = "passkey";
    else {
      if (!pw.input.value) return say(t("admin.account.err_password_empty"), pw.input);
      proof = { password: pw.input.value, login: o.me.login };
    }
    busy = true;
    form.setAttribute("aria-busy", "true");
    submit.disabled = true;
    cancel.disabled = true;
    submit.textContent = o.busy;
    const r = await o.run(proof);
    busy = false;
    form.setAttribute("aria-busy", "false");
    submit.disabled = false;
    cancel.disabled = false;
    submit.textContent = o.submit;
    o.settled?.();
    if (r.ok) return o.done();
    // Signed-in pages keep the strict CSP, which has no room for Turnstile's script: after
    // too many wrong proofs the writer waits out the window, as when locked.
    if (r.error.code === "auth.turnstile_required") return say(t("admin.auth.err_locked"));
    const wrong = r.error.code === "auth.invalid_credentials" ? pw.input : undefined;
    say(o.explain?.(r.error) ?? explain(r.error, o.kind), wrong);
    wrong?.select();
  }

  pw.input.addEventListener("input", () => pw.input.removeAttribute("aria-invalid"));
  const form = h(
    "form",
    {
      class: o.cls,
      novalidate: true,
      onsubmit: (e: Event) => {
        e.preventDefault();
        void go();
      },
    },
    ...o.lead,
    h("div", { class: "reauth" }, label, h("div", { class: "reauth-seg" }, h("div", { class: "seg stack", role: "group", "aria-labelledby": `${o.id}-who` }, ...choices)), pw.el, note),
    alert,
    h("div", { class: "btn-row end" }, cancel, submit),
  );
  return form;
}
