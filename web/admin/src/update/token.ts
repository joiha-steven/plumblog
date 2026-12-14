/**
 * Settings > Update: the Cloudflare token. A password field whose value is read when an action starts and
 * never kept by this module; the owner may switch on "Remember", which stores it as a Worker secret
 * (`PUT /api/v1/update/token`) after a plain warning. Nothing here touches storage, the URL or an attribute.
 */

import type { Api } from "../api/client";
import { UPDATER_TOKEN_ROWS, type UpdateToken } from "../api/model.gen";
import { h } from "../dom";
import { t } from "../i18n";
import { closePop, openPop, toast } from "../ui";

export const TOKEN_PATH = "/api/v1/update/token";
const CF_TOKENS = "https://dash.cloudflare.com/profile/api-tokens";

export interface TokenPanel {
  el: HTMLElement;
  /** What the owner typed, trimmed; "" when nothing, or when the server holds the token. */
  read: () => string;
  /** Empties the field (a run took the token over, or ended). */
  clear: () => void;
  /** Says why the field is not enough yet and puts the cursor in it. */
  ask: (text: string) => void;
  /** The server holds a token: nothing to paste. */
  remembered: () => boolean;
}

export interface TokenOptions {
  remembered: boolean;
  offline: () => boolean;
  /** The server no longer holds a token: the screen around the panel is drawn again. */
  forgotten?: () => void;
}

const tokensLink = (text: string, cls = ""): HTMLElement => h("a", { class: cls, href: CF_TOKENS, target: "_blank", rel: "noopener noreferrer" }, text);

/** What a save found about the tokens from before the one token: nothing to say draws nothing. */
function oldTokens(r: UpdateToken): HTMLElement[] {
  const say: string[] = [];
  if (r.old_token_left !== null) say.push(t("admin.update.token_left", { name: r.old_token_left }));
  if (r.old_tokens_kept.length > 0) say.push(t("admin.update.token_kept"));
  if (say.length === 0) return [];
  return [...say.map((s) => h("p", { class: "hint" }, s)), h("div", {}, tokensLink(t("admin.update.tokens_page"), "linkbtn flush-start"))];
}

/** Why a save or forget was refused, in words; the code is kept for whoever debugs it. */
function refusal(code: string): string {
  if (code === "auth.forbidden") return t("admin.update.err_forbidden");
  if (code === "update.admin_disabled") return t("admin.update.err_admin_disabled");
  if (code === "update.token_needs_d1") return t("admin.update.token_needs_d1");
  if (code === "update.token_needs_analytics") return t("admin.update.token_needs_analytics");
  // A failed or rolled back canary is the newest upload: Cloudflare would deploy it with the secret.
  if (code === "update.rollback_first") return t("admin.update.token_rollback_first");
  return t("admin.update.err_call", { code });
}

export function tokenPanel(api: Api, o: TokenOptions): TokenPanel {
  let saved = o.remembered;
  let busy = false;
  const input = h("input", { class: "input mono", type: "password", id: "upd-token", autocomplete: "off", autocapitalize: "off", spellcheck: "false", "aria-describedby": "upd-token-hint upd-token-help" });
  const err = h("span", { class: "err", id: "upd-token-err", hidden: true });
  const sw = h("input", { class: "sw", type: "checkbox", role: "switch", id: "upd-remember", "aria-describedby": "upd-remember-hint" });
  const msg = h("div", { class: "auth-alert", role: "alert" });
  const found = h("div", { class: "upd-note", role: "status" });
  const fieldBox = h(
    "div",
    { class: "field" },
    h("label", { for: "upd-token" }, t("admin.update.token_label")),
    input,
    h("span", { class: "hint", id: "upd-token-hint" }, t("admin.update.token_hint")),
    h("span", { class: "hint", id: "upd-token-help" }, t("admin.update.token_help", { rows: UPDATER_TOKEN_ROWS }), " ", tokensLink(t("admin.update.token_link"))),
    err,
  );
  const rememberRow = h(
    "div",
    { class: "field upd-remember" },
    h("div", { class: "lab between acts" }, h("label", { class: "opt", for: "upd-remember" }, t("admin.update.remember_label")), h("label", { class: "sw-hit", for: "upd-remember" }, sw)),
    h("span", { class: "hint", id: "upd-remember-hint" }, t("admin.update.remember_hint")),
  );
  const forget = h("button", { class: "btn", type: "button" }, t("admin.update.forget"));
  const savedBox = h("div", { class: "upd-saved" }, h("p", {}, t("admin.update.remembered")), forget);
  const el = h("div", { class: "upd-token" }, fieldBox, rememberRow, savedBox, found, msg);

  function paint(): void {
    fieldBox.hidden = saved;
    rememberRow.hidden = saved;
    savedBox.hidden = !saved;
    const off = o.offline() || busy;
    sw.disabled = off;
    forget.disabled = off;
  }
  paint();
  addEventListener("online", paint);
  addEventListener("offline", paint);

  const ask = (text: string): void => {
    err.textContent = text;
    err.hidden = false;
    input.setAttribute("aria-invalid", "true");
    input.setAttribute("aria-describedby", "upd-token-hint upd-token-help upd-token-err");
    input.focus();
  };
  input.addEventListener("input", () => {
    err.hidden = true;
    input.removeAttribute("aria-invalid");
  });

  /** One place for a failed save: said plainly, the code kept for whoever debugs it. */
  const fail = (what: string, code: string, status: number): void => {
    console.error(`admin update: ${what} failed: ${code} (${status})`);
    msg.textContent = refusal(code);
  };

  function confirmRemember(): void {
    const cancel = h("button", { class: "btn", type: "button", onclick: () => (sw.checked = false, closePop()) }, t("admin.common.cancel"));
    const go = h("button", { class: "btn danger", type: "button" }, t("admin.update.remember_confirm"));
    const note = h("div", { class: "auth-alert", role: "alert" });
    go.addEventListener("click", () => {
      if (busy || o.offline()) return;
      busy = true;
      go.disabled = true;
      cancel.disabled = true;
      go.textContent = t("admin.update.remember_busy");
      void api.call<UpdateToken>("PUT", TOKEN_PATH, { token: input.value.trim(), remember: true }).then((r) => {
        busy = false;
        go.disabled = false;
        cancel.disabled = false;
        go.textContent = t("admin.update.remember_confirm");
        if (!r.ok) {
          console.error(`admin update: saving the token failed: ${r.error.code} (${r.error.status})`);
          note.textContent = refusal(r.error.code);
          return;
        }
        closePop(false);
        saved = r.value.remember_token;
        sw.checked = false;
        input.value = "";
        paint();
        found.replaceChildren(...oldTokens(r.value));
        toast(t("admin.update.remember_toast"));
      });
    });
    openPop(
      sw,
      h("div", { class: "confirm" }, h("div", { class: "confirm-q" }, h("strong", {}, t("admin.update.remember_title")), h("p", { class: "hint" }, t("admin.update.remember_body"))), note, h("div", { class: "btn-row end" }, cancel, go)),
      t("admin.update.remember_title"),
    );
  }

  sw.addEventListener("change", () => {
    msg.textContent = "";
    if (!sw.checked) return;
    // Nothing to keep yet: say so instead of asking about an empty field.
    if (input.value.trim() === "") {
      sw.checked = false;
      return ask(t("admin.update.token_empty"));
    }
    confirmRemember();
  });

  forget.addEventListener("click", () => {
    if (busy || o.offline()) return;
    busy = true;
    paint();
    msg.textContent = "";
    void api.call<UpdateToken>("PUT", TOKEN_PATH, { remember: false }).then((r) => {
      busy = false;
      if (!r.ok) {
        paint();
        return fail("forgetting the token", r.error.code, r.error.status);
      }
      saved = r.value.remember_token;
      found.replaceChildren();
      paint();
      toast(t("admin.update.forget_toast"));
      o.forgotten?.();
      input.focus();
    });
  });

  return {
    el,
    read: () => (saved ? "" : input.value.trim()),
    clear: () => {
      input.value = "";
    },
    ask,
    remembered: () => saved,
  };
}
