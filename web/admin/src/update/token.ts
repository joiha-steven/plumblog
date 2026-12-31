/**
 * Settings > Update: the Cloudflare token. A password field whose value is read when an action starts and
 * never kept by this module; the owner may switch on "Remember", which stores it as a Worker secret
 * (`PUT /api/v1/update/token`) after a plain warning. Saving, replacing and forgetting it ask the owner to
 * confirm it's them, as adding a passkey does (auth/reauth.ts). Nothing here touches storage, the URL or an attribute.
 */

import { type Api, type ApiError, type Me, type Result, fail } from "../api/client";
import { withProof } from "../auth/flows";
import { reauthForm } from "../auth/reauth";
import { UPDATER_TOKEN_ROWS, type UpdateToken } from "../api/model.gen";
import { h } from "../dom";
import { t } from "../i18n";
import { closePop, openPop, toast } from "../ui";
import type { tokenView } from "./token-view";

export const TOKEN_PATH = "/api/v1/update/token";
const CF_TOKENS = "https://dash.cloudflare.com/profile/api-tokens";
// The account's tokens: where the tokens `blog` minted (account tokens) are listed; /profile lists only user tokens.
const CF_ACCOUNT_TOKENS = "https://dash.cloudflare.com/?to=/:account/api-tokens";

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
  /** Nothing to send, which is then said at the field. */
  missing: () => boolean;
  /** No button on this screen uses a pasted token: the words speak of keeping it only. */
  alone: (on: boolean) => void;
}

export interface TokenOptions {
  remembered: boolean;
  /** The signed-in owner: a password proof is stretched with their login. */
  me: Me;
  offline: () => boolean;
  /** The server no longer holds a token: the screen around the panel is drawn again. */
  forgotten?: () => void;
  /** The stored token's masked view (token-view.ts): Settings offers it, the in-row prompt does not. */
  view?: typeof tokenView;
}

const tokensLink = (text: string, cls = "", href = CF_TOKENS): HTMLElement => h("a", { class: cls, href, target: "_blank", rel: "noopener noreferrer" }, text);

/** What a save found about the tokens from before the one token: nothing to say draws nothing. */
function oldTokens(r: UpdateToken): HTMLElement[] {
  const say: string[] = [];
  if (r.old_token_left !== null) say.push(t("admin.update.token_left", { name: r.old_token_left }));
  if (r.old_tokens_kept.length > 0) say.push(t("admin.update.token_kept"));
  if (say.length === 0) return [];
  return [...say.map((s) => h("p", { class: "hint" }, s)), h("div", {}, tokensLink(t("admin.update.tokens_page"), "linkbtn flush-start", CF_ACCOUNT_TOKENS))];
}

/** A refusal of the token call itself in words; undefined leaves the proof's failures to the shared messages. */
const explainCall = (e: ApiError): string | undefined => (e.code.startsWith("update.") || e.code === "auth.forbidden" ? refusal(e.code) : undefined);

/** Why a save or forget was refused, in words; the code is kept for whoever debugs it. */
function refusal(code: string): string {
  if (code === "auth.forbidden") return t("admin.update.err_forbidden");
  if (code === "update.admin_disabled") return t("admin.update.err_admin_disabled");
  if (code === "update.needs_deploy") return t("admin.update.blocked_deploy");
  if (code === "update.too_many_workers") return t("admin.update.token_too_many");
  if (code === "update.token_needs_d1") return t("admin.update.token_needs_d1");
  if (code === "update.token_needs_analytics") return t("admin.update.token_needs_analytics");
  // R2 did not answer (the lease, the run, or the stats marker a save must read): nothing changed.
  if (code === "update.state_unreadable") return t("admin.update.token_state_unreadable");
  // A failed or rolled back canary is the newest upload: Cloudflare would deploy it with the secret.
  if (code === "update.rollback_first") return t("admin.update.token_rollback_first");
  return t("admin.update.err_call", { code });
}

interface Ask<T> {
  method: "PUT" | "POST";
  path: string;
  at: HTMLElement;
  id: string;
  title: string;
  body: string;
  submit: string;
  busy: string;
  fields: Record<string, string | boolean>;
  /** The action takes something away or keeps a key: the confirm is drawn as one. */
  danger?: boolean;
  /** The panel is waiting for the answer (true) or not any more (false). */
  waiting: (on: boolean) => void;
  /** Words for a refusal that this call says differently; undefined keeps the shared ones. */
  explain?: (e: ApiError) => string | undefined;
  /** Runs on the server's answer. */
  ended: (r: T) => void;
  /** Runs when the server or the proof refused; the confirm stays open to try again. */
  failed?: () => void;
  /** Runs when the confirm closes without an answer: Cancel, Escape, another question. */
  dropped?: () => void;
}

/** The "confirm it's you" pop for a token call, as the passkey screen asks it. */
export function confirmCall<T>(api: Api, o: TokenOptions, q: Ask<T>): void {
  let answer: T | undefined;
  const form = reauthForm({
    api,
    me: o.me,
    kind: "token",
    id: q.id,
    cls: "confirm reauth-pop",
    lead: [h("div", { class: "confirm-q" }, h("strong", {}, q.title), h("p", { class: "hint" }, q.body))],
    submit: q.submit,
    busy: q.busy,
    danger: q.danger === true,
    explain: (e) => q.explain?.(e) ?? explainCall(e),
    run: async (how) => {
      if (o.offline()) return fail("network", 0);
      q.waiting(true);
      // A throw must still free the buttons and end as a message in the confirm.
      const r = await withProof<T>(api, q.method, q.path, q.fields, how)
        .catch((e: unknown) => {
          console.error(`admin update: ${q.id} threw`, e);
          return fail("bad_response", 0) as Result<T>;
        })
        .finally(() => q.waiting(false));
      if (r.ok) answer = r.value;
      else {
        console.error(`admin update: ${q.id} failed: ${r.error.code} (${r.error.status})`);
        q.failed?.();
      }
      return r;
    },
    done: () => {
      closePop(false);
      if (answer) q.ended(answer);
    },
    cancel: () => closePop(),
  });
  openPop(q.at, form, q.title, {
    onClose: () => {
      if (!answer) q.dropped?.();
    },
  });
}

/** What the field says beside a button that uses the token, and on its own, where only Remember does anything. */
function words(alone: boolean) {
  return {
    help: alone ? t("admin.update.token_help_keep", { rows: UPDATER_TOKEN_ROWS }) : t("admin.update.token_help", { rows: UPDATER_TOKEN_ROWS }),
    remember: alone ? t("admin.update.remember_label_keep") : t("admin.update.remember_label"),
    toast: alone ? t("admin.update.remember_toast_keep") : t("admin.update.remember_toast"),
  };
}

/** The paste field and the "Remember" switch, built once per panel. */
function pasteFields() {
  const input = h("input", { class: "input mono", type: "password", id: "upd-token", autocomplete: "new-password", autocapitalize: "off", spellcheck: "false", "aria-describedby": "upd-token-hint upd-token-help" });
  const err = h("span", { class: "err", id: "upd-token-err", hidden: true });
  const sw = h("input", { class: "sw", type: "checkbox", role: "switch", id: "upd-remember", "aria-describedby": "upd-remember-hint" });
  const help = h("span", {});
  const label = h("label", { class: "opt", for: "upd-remember" });
  const none = h("p", { class: "upd-none", hidden: true }, t("admin.update.token_none"));
  const fieldBox = h(
    "div",
    { class: "field" },
    h("label", { for: "upd-token" }, t("admin.update.token_label")),
    input,
    h("span", { class: "hint", id: "upd-token-hint" }, t("admin.update.token_hint")),
    h("span", { class: "hint", id: "upd-token-help" }, help),
    // On its own line: inside the sentence it is a touch target under 44 px.
    h("div", {}, tokensLink(t("admin.update.token_link"), "linkbtn flush-start")),
    err,
  );
  const rememberRow = h(
    "div",
    { class: "field upd-remember" },
    h("div", { class: "lab between acts" }, label, h("label", { class: "sw-hit", for: "upd-remember" }, sw)),
    h("span", { class: "hint", id: "upd-remember-hint" }, t("admin.update.remember_hint")),
  );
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
  const say = (alone: boolean): void => {
    const w = words(alone);
    help.textContent = w.help;
    label.textContent = w.remember;
  };
  say(false);
  return { input, err, sw, none, fieldBox, rememberRow, ask, say };
}

export function tokenPanel(api: Api, o: TokenOptions): TokenPanel {
  let saved = o.remembered;
  // Replacing: the paste field is back while the stored token stays until a new one is saved.
  let replacing = false;
  let busy = false;
  let alone = false;
  const { input, err, sw, none, fieldBox, rememberRow, ask, say } = pasteFields();
  const msg = h("div", { class: "auth-alert", role: "alert" });
  const found = h("div", { class: "upd-note", role: "status" });
  const stopReplace = h("button", { class: "btn", type: "button" }, t("admin.common.cancel"));
  const replaceRow = h("div", { class: "btn-row" }, stopReplace);
  const replace = h("button", { class: "btn", type: "button" }, t("admin.update.replace"));
  const forget = h("button", { class: "btn", type: "button" }, t("admin.update.forget"));
  const view = o.view?.(api, o, (on) => waiting(on), () => gone());
  const savedBox = h("div", { class: "upd-saved" }, h("p", {}, t("admin.update.remembered")), h("div", { class: "btn-row" }, view?.button ?? null, replace, forget), view?.el ?? null);
  const el = h("div", { class: "upd-token" }, none, fieldBox, rememberRow, replaceRow, savedBox, found, msg);

  function paint(): void {
    const pasting = !saved || replacing;
    none.hidden = !(alone && !saved);
    fieldBox.hidden = !pasting;
    rememberRow.hidden = !pasting;
    replaceRow.hidden = !(saved && replacing);
    savedBox.hidden = pasting;
    const off = o.offline() || busy;
    sw.disabled = off;
    forget.disabled = off;
    replace.disabled = off;
    if (view) view.button.disabled = off;
  }
  paint();
  addEventListener("online", paint);
  addEventListener("offline", paint);

  /** The server turned out to hold nothing: paste again, as after Forget. */
  const gone = (): void => {
    saved = false;
    replacing = false;
    view?.clear();
    found.replaceChildren(h("p", { class: "hint" }, t("admin.update.view_none")));
    paint();
    o.forgotten?.();
    input.focus();
  };
  const waiting = (on: boolean): void => {
    busy = on;
    paint();
  };

  sw.addEventListener("change", () => {
    msg.textContent = "";
    if (!sw.checked) return;
    // Nothing to keep yet: say so instead of asking about an empty field.
    if (input.value.trim() === "") {
      sw.checked = false;
      return ask(t("admin.update.token_empty"));
    }
    if (busy || o.offline()) return void (sw.checked = false);
    confirmCall<UpdateToken>(api, o, {
      method: "PUT",
      path: TOKEN_PATH,
      danger: true,
      at: sw,
      waiting,
      id: "upd-save",
      title: t("admin.update.remember_title"),
      body: t("admin.update.remember_body"),
      submit: t("admin.update.remember_confirm"),
      busy: t("admin.update.remember_busy"),
      fields: { token: input.value.trim(), remember: true },
      ended: (r) => {
        saved = r.remember_token;
        replacing = false;
        sw.checked = false;
        input.value = "";
        view?.clear();
        paint();
        found.replaceChildren(...oldTokens(r));
        toast(words(alone).toast);
      },
      // The token does not stay on screen after a save that did not happen.
      failed: () => (input.value = ""),
      dropped: () => {
        sw.checked = false;
        input.value = "";
      },
    });
  });

  replace.addEventListener("click", () => {
    replacing = true;
    view?.clear();
    msg.textContent = "";
    paint();
    input.focus();
  });
  stopReplace.addEventListener("click", () => {
    replacing = false;
    input.value = "";
    err.hidden = true;
    paint();
    replace.focus();
  });

  forget.addEventListener("click", () => {
    if (busy || o.offline()) return;
    msg.textContent = "";
    confirmCall<UpdateToken>(api, o, {
      method: "PUT",
      path: TOKEN_PATH,
      danger: true,
      at: forget,
      waiting,
      id: "upd-forget",
      title: t("admin.update.forget_title"),
      body: t("admin.update.forget_body"),
      submit: t("admin.update.forget"),
      busy: t("admin.update.forget_busy"),
      fields: { remember: false },
      ended: (r) => {
        saved = r.remember_token;
        // Stats was connected and its only token is gone: said where it stays, not in a toast.
        const stopped = r.stats_stopped ? [h("p", { class: "hint" }, t("admin.update.forget_stats_stopped"))] : [];
        found.replaceChildren(...stopped, ...oldTokens(r));
        view?.clear();
        paint();
        toast(t("admin.update.forget_toast"));
        o.forgotten?.();
        input.focus();
      },
    });
  });

  return {
    el,
    read: () => (saved ? "" : input.value.trim()),
    clear: () => {
      input.value = "";
    },
    ask,
    alone: (on) => ((alone = on), say(on), paint()),
    remembered: () => saved,
    missing: () => {
      const none = !saved && input.value.trim() === "";
      if (none) ask(t("admin.update.token_empty"));
      return none;
    },
  };
}
