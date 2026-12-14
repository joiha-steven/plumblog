/**
 * The account page's name: shown as a row, changed in a quiet panel under it (PATCH /api/auth/me
 * with `display_name`, the server trims and checks it again). On save the shell's account entry
 * follows, so the sidebar never shows the old name.
 */

import type { Api, ApiError, Me } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";
import { toast } from "../ui";
import { chars, field, message } from "./fields";

/** crates/worker/src/api/fields.rs MAX_DISPLAY_NAME, counted in characters. */
export const MAX_DISPLAY_NAME = 100;

/** The plain reason a name cannot be saved, or undefined when it can. */
export function nameProblem(raw: string): string | undefined {
  const name = raw.trim();
  // Only zero-width or other invisible characters would show an empty byline (the server refuses them too).
  if (!/[^\s\p{Cf}\u034f\u115f\u1160\u3164\uffa0]/u.test(name)) return t("admin.account.err_display_name_empty");
  if (chars(name) > MAX_DISPLAY_NAME) return t("admin.account.err_display_name_long", { max: MAX_DISPLAY_NAME });
  // Tabs, line breaks and other control characters would break a byline (the server refuses them too).
  // Bidi overrides and isolates would flip the text around the name.
  if (/[\p{Cc}\u202a-\u202e\u2066-\u2069]/u.test(name)) return t("admin.account.err_display_name_chars");
  return undefined;
}

/** The message for a refused save; "" on the demo, whose read-only toast already says why. */
function nameError(e: ApiError): string {
  if (e.code === "demo.read_only") return "";
  // A 401 here is an expired session (the client sends /api/auth/ answers back as they are).
  if (e.code === "auth.unauthenticated") return t("admin.account.err_name_signed_out");
  if (e.code === "auth.forbidden") return t("admin.account.err_name_forbidden");
  return message(e, false) ?? t("admin.auth.err_bad_response");
}

/** The account page's "You" section: name (with its edit panel), login and role. */
export function youSection(me: Me, api: Api): HTMLElement {
  const name = mountName(me, api);
  // i18n: admin.role.owner admin.role.writer
  const role = t(`admin.role.${me.role}`);
  const row = (k: string, v: string): HTMLElement => h("div", { class: "prow" }, h("span", { class: "k" }, k), h("span", { class: "prow-v" }, v));
  return h(
    "section",
    { class: "sec", "aria-labelledby": "acct-you" },
    h("h2", { id: "acct-you" }, t("admin.account.you")),
    h("div", { class: "acct-kv" }, name.row, row(t("admin.account.login"), me.login), row(t("admin.account.role"), role)),
    name.edit,
  );
}

/** The name row and the button that opens its edit panel. */
export function mountName(me: Me, api: Api): { row: HTMLElement; edit: HTMLElement } {
  const value = h("span", { class: "prow-v", id: "acct-name-v" }, me.display_name);
  const row = h("div", { class: "prow" }, h("span", { class: "k" }, t("admin.account.name")), value);
  const open = h("button", { class: "btn", type: "button", "aria-expanded": "false", onclick: () => draw() }, t("admin.account.name_change"));
  const edit = h("div", { class: "acct-name-edit" }, open);

  function close(): void {
    edit.replaceChildren(open);
    open.setAttribute("aria-expanded", "false");
    open.focus();
  }

  function draw(): void {
    const name = field({ id: "acct-name", label: t("admin.account.name_label"), autocomplete: "name", value: me.display_name, hint: t("admin.account.name_hint"), compact: true });
    // A person's name: the field's code-friendly defaults (no capitals, no spell check) do not fit.
    name.input.removeAttribute("autocapitalize");
    name.input.removeAttribute("spellcheck");
    const alert = h("div", { class: "auth-alert", role: "alert", tabindex: "-1" });
    const cancel = h("button", { class: "btn", type: "button", onclick: close }, t("admin.common.cancel"));
    const submit = h("button", { class: "btn primary", type: "submit" }, t("admin.account.name_save"));
    const say = (text: string): void => {
      alert.textContent = text;
      name.input.setAttribute("aria-invalid", "true");
      name.input.focus();
    };
    let busy = false;
    const go = async (): Promise<void> => {
      if (busy) return;
      alert.textContent = "";
      const problem = nameProblem(name.input.value);
      if (problem) return say(problem);
      const next = name.input.value.trim();
      if (next === me.display_name) return close();
      busy = true;
      form.setAttribute("aria-busy", "true");
      submit.disabled = cancel.disabled = true;
      submit.textContent = t("admin.account.name_busy");
      const r = await api.call<{ user: Me }>("PATCH", "/api/auth/me", { display_name: next });
      busy = false;
      form.setAttribute("aria-busy", "false");
      submit.disabled = cancel.disabled = false;
      submit.textContent = t("admin.account.name_save");
      if (!r.ok) {
        const text = nameError(r.error);
        if (text) say(text);
        return;
      }
      me.display_name = r.value.user.display_name;
      value.textContent = me.display_name;
      for (const b of document.querySelectorAll<HTMLElement>(".who b")) b.textContent = me.display_name;
      toast(t("admin.account.name_toast"));
      close();
    };
    const form = h(
      "form",
      {
        class: "acct-panel",
        novalidate: true,
        onsubmit: (e: Event) => {
          e.preventDefault();
          void go();
        },
      },
      name.el,
      alert,
      h("div", { class: "btn-row end" }, cancel, submit),
    );
    open.setAttribute("aria-expanded", "true");
    edit.replaceChildren(form);
    name.input.focus();
    name.input.select();
  }

  return { row, edit };
}
