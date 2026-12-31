/** The bot check's "confirm it's you" question, and what to do next for each refusal (settings-bot.ts).
 * A failed proof or a lost connection stays in the question; a refusal of the setup itself goes to the page. */

import { type Api, type ApiError, type Me, type Result, fail } from "./api/client";
import type { UpdateTurnstile } from "./api/model.gen";
import { type Reauth, withProof } from "./auth/flows";
import { reauthForm } from "./auth/reauth";
import { h } from "./dom";
import { t } from "./i18n";
import type { Problem } from "./settings-bot";
import { closePop, limitText, openPop } from "./ui";

const PATH = "/api/v1/update/turnstile";
/** Cloudflare's own link to the owner's list of widgets, whatever the account. */
const WIDGETS = "https://dash.cloudflare.com/?to=/:account/turnstile";

export interface BotAsk {
  me: Me;
  offline: () => boolean;
  at: HTMLElement;
  on: boolean;
  replace: boolean;
  /** The press is on its way. */
  sent: () => void;
  /** Its answer, before the question closes; `stays`: the open question says it. */
  answered: (r: Result<UpdateTurnstile>, stays: boolean) => void;
  /** The question closed, however that happened. */
  closed: () => void;
  /** No answer came, so what the page says may be wrong; the question stays open. */
  unsure: () => void;
  /** The answer is for the page to show; `here`: the owner was still at the question. */
  arrive: (here: boolean) => void;
}

/** What the page says about a refused setup: the reason, then the one way on. */
export function explainBot(e: ApiError, replace: () => HTMLElement): Problem {
  const update = (): HTMLElement => h("a", { class: "btn", href: "/admin/settings/update?for=comments" }, t("admin.comments.bot.open_update"));
  const widgets = (): HTMLElement => h("a", { class: "btn", href: WIDGETS, target: "_blank", rel: "noopener" }, t("admin.comments.bot.open_cloudflare"));
  switch (e.code) {
    case "update.token_missing":
      return { why: t("admin.comments.bot.err_token_missing"), way: update() };
    case "update.token_rejected":
    case "update.token_invalid":
      return { why: t("admin.comments.bot.err_token_rejected"), way: update() };
    case "update.token_needs_turnstile":
      return { why: t("admin.comments.bot.err_token_needs"), way: update() };
    case "update.account_mismatch":
      return { why: t("admin.comments.bot.err_account"), way: update() };
    case "update.too_many_workers":
      return { why: t("admin.comments.bot.err_many"), way: update() };
    case "update.admin_disabled":
      return { why: t("admin.comments.bot.err_switch"), way: update() };
    case "update.rollback_first":
      return { why: t("admin.comments.bot.err_rollback"), way: update() };
    case "update.newest_not_live":
      return { why: t("admin.comments.bot.err_not_live") };
    case "update.run_busy":
      return { why: t("admin.comments.bot.err_busy") };
    case "update.turnstile_ambiguous":
      return { why: t("admin.comments.bot.err_ambiguous"), way: widgets() };
    case "update.turnstile_elsewhere":
      return { why: t("admin.comments.bot.err_elsewhere"), way: replace() };
    case "update.needs_deploy":
      return { why: t("admin.comments.bot.err_deploy") };
    case "update.cloudflare_error":
      return { why: t("admin.comments.bot.err_cloudflare") };
    case "update.state_unreadable":
      return { why: t("admin.comments.bot.err_storage") };
    case "settings.origin_missing":
      return { why: t("admin.comments.bot.origin") };
    case "auth.forbidden":
      return { why: t("admin.comments.bot.err_forbidden") };
    // Read here only when the question was left before its answer came.
    case "network":
      return { why: t("admin.comments.bot.err_network") };
    case "auth.invalid_credentials":
      return { why: t("admin.account.err_wrong_password") };
    case "auth.locked":
    case "auth.turnstile_required":
      return { why: t("admin.auth.err_locked") };
    default:
      return { why: limitText(e) ?? t("admin.comments.bot.err_other", { code: e.code }) };
  }
}

/** A refusal the question itself can answer: a wrong proof, the network, a limit. */
const stays = (e: ApiError): boolean => e.code === "network" || e.code === "cancelled" || e.code === "unsupported" || (e.code.startsWith("auth.") && e.code !== "auth.forbidden") || limitText(e) !== undefined;

export function askBot(api: Api, o: BotAsk): void {
  const [title, text, submit] = o.replace
    ? [t("admin.comments.bot.ask_replace_title"), t("admin.comments.bot.ask_replace_body"), t("admin.comments.bot.replace")]
    : o.on
      ? [t("admin.comments.bot.ask_again_title"), t("admin.comments.bot.ask_again_body"), t("admin.comments.bot.again")]
      : [t("admin.comments.bot.ask_on_title"), t("admin.comments.bot.ask_on_body"), t("admin.comments.bot.turn_on")];
  /** A press waits for its answer: nothing closes the question meanwhile. */
  let waiting = false;
  const press = async (how: Reauth): Promise<{ r: Result<UpdateTurnstile>; sent: boolean }> => {
    if (o.offline()) return { r: fail("network", 0), sent: false };
    let sent = false;
    // Making the proof takes a moment: the page may have been left, or the connection lost, meanwhile.
    const gate = (): Result<undefined> => {
      if (!form.isConnected) return fail("cancelled", 0);
      if (o.offline()) return fail("network", 0);
      sent = true;
      return { ok: true, value: undefined };
    };
    // `withProof` never throws: what goes wrong comes back as an error.
    const r = await withProof<UpdateTurnstile>(api, "POST", PATH, o.replace ? { replace: true } : {}, how, gate);
    return { r, sent };
  };
  const form: HTMLFormElement = reauthForm({
    api,
    me: o.me,
    kind: "token",
    id: "set-bot-ask",
    cls: "confirm reauth-pop",
    lead: [h("div", { class: "confirm-q" }, h("strong", {}, title), h("p", { class: "hint" }, text))],
    submit,
    busy: t("admin.comments.bot.busy"),
    danger: o.replace,
    explain: (e) => (e.code === "network" ? t("admin.comments.bot.err_network") : limitText(e)),
    run: async (how) => {
      waiting = true;
      o.sent();
      const { r, sent } = await press(how);
      waiting = false;
      if (!r.ok) console.error(`admin settings: the bot check failed: ${r.error.code} (${r.error.status})`);
      // The owner may have left: then this question is gone, and the one open now is not ours to close.
      const here = form.isConnected;
      const kept = !r.ok && here && stays(r.error);
      o.answered(r, kept);
      if (kept) {
        if (sent && r.error.code === "network") o.unsure();
        return r;
      }
      if (here) closePop(false);
      o.arrive(here);
      return r;
    },
    done: () => undefined,
    cancel: () => closePop(),
  });
  openPop(o.at, form, title, { held: () => waiting, onClose: o.closed });
}
