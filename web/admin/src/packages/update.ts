/**
 * Update to X on an installed package's row (`POST /api/v1/packages/update`, decision 2026-12-10-package-update-install):
 * shown only when the list row carries `update`, the update the daily check found. The question shows the version, the
 * download size and the author's changelog as plain text (never markup: it comes from the author's site). An unsigned
 * package is updated only after the owner says so: the row's `signed: false` says it up front, and a
 * `package.update_unsigned` answer turns the same question into Update anyway. A plugin update that talks to outside
 * hosts, or reads something, that its version in place does not is refused (`package.hosts_added`, decision
 * 2026-12-10-plugin-updates): the question then lists them, and its confirm sends the same request again with exactly
 * them as `accept_hosts` and `accept_permissions`. An automatic update refused so is marked `held` on the list.
 */

import type { Api, ApiError, JsonBody } from "../api/client";
import type { PackageReverted } from "../api/model.gen";
import { h } from "../dom";
import { t } from "../i18n";
import { closePop, errorHint, openPop, toast } from "../ui";
import { answerInRow, busyText, deployFailure, reads } from "./server";

export interface Offer {
  version: string;
  size: number;
  changelog: string;
  /** The automatic update left it: it asks for more than the version in use. */
  held?: boolean | null;
  /** The automatic update left it for a click: it redeploys a running background part, which needs the owner's token. */
  held_token?: boolean | null;
}

export interface UpdateRow {
  kind: string;
  id: string;
  version: string;
  signed: boolean;
  update?: Offer | null;
  /** A plugin's background part: its update redeploys it. */
  server?: unknown;
}

export interface UpdateHooks<R> {
  api: Api;
  offline: () => boolean;
  /** Whether another write of the block is in flight. */
  busy: () => boolean;
  /** Locks the block for this write; the returned function unlocks it. */
  lock: () => () => void;
  /**
   * The list the server answered once the update is installed (and in use, when the old version was); `at` is `id@version`.
   * `reverted`: the update could not render the site, so the version it replaced is in use again (decision
   * 2026-12-10-update-auto-revert).
   */
  done: (rows: R[], at: string, reverted?: PackageReverted) => void;
}

const PATH = "/api/v1/packages/update";

/** The refusal in words the owner can act on. */
export function updateRefusal(e: ApiError, offline: boolean): string {
  if (offline || e.code === "network") return t("admin.state.network_title");
  // A failed redeploy of a plugin's background part, which the server undid.
  if (e.code.startsWith("update.")) return deployFailure(e.code);
  switch (e.code) {
    case "package.no_update":
      return t("admin.packages.update_err_none");
    case "package.key_changed":
      return t("admin.packages.update_err_key");
    case "package.invalid":
      if (e.reason === "hash") return t("admin.packages.update_err_hash");
      if (e.reason === "size") return t("admin.packages.update_err_size");
      return t("admin.packages.update_err_invalid");
    case "plugin.needs_paid":
      return t("admin.packages.plugin_err_plan");
    case "package.download_failed":
      return t("admin.packages.update_err_download");
    case "package.revert_failed":
      return t("admin.packages.update_err_revert");
    case "auth.forbidden":
      return t("admin.state.no_permission_hint");
    default:
      return errorHint(e);
  }
}

/** The zip's size in the reader's language, in megabytes. */
function sizeText(bytes: number): string {
  const lang = document.documentElement.lang || undefined;
  const mb = bytes / (1024 * 1024);
  return new Intl.NumberFormat(lang, { style: "unit", unit: "megabyte", maximumFractionDigits: mb < 10 ? 1 : 0 }).format(Math.max(mb, 0.1));
}

/** The question's lines: version, `code` (that it is new code), size, What's new as text. */
function offerLines(r: UpdateRow, offer: Offer, code: HTMLElement): HTMLElement[] {
  // Plain text only (`.pk-news` keeps its line breaks): the changelog is the author's words, never markup.
  const news = h("div", { class: "hint pk-news" });
  news.textContent = offer.changelog.trim() || t("admin.packages.update_news_none");
  return [
    h("strong", {}, t("admin.packages.update_q", { id: r.id, version: offer.version })),
    code,
    h("p", { class: "hint" }, t("admin.packages.update_size", { size: sizeText(offer.size) })),
    h("p", { class: "hint" }, t("admin.packages.update_hint")),
    h("strong", {}, t("admin.packages.update_news")),
    news,
  ];
}

/** What a refused version adds over the one in place. */
export interface Added {
  hosts: string[];
  permissions: string[];
}

/** The additions a `package.hosts_added` names; null for any other error, or one naming none. */
export function addedIn(e: ApiError): Added | null {
  const words = (v: unknown[] | undefined): string[] => (v ?? []).filter((w): w is string => typeof w === "string");
  const added = { hosts: words(e.hosts), permissions: words(e.permissions_added) };
  return e.code === "package.hosts_added" && added.hosts.length + added.permissions.length > 0 ? added : null;
}

/** The request fields that say yes to exactly `added`. */
export function accepting(added: Added): { accept_hosts?: string[]; accept_permissions?: string[] } {
  return { ...(added.hosts.length ? { accept_hosts: added.hosts } : {}), ...(added.permissions.length ? { accept_permissions: added.permissions } : {}) };
}

/**
 * The second question's lines: the outside hosts and permissions a version adds, one per line, as text (they come from
 * the author's zip). Also asked when a plugin version is switched on by hand (index.ts), with its own hint.
 */
export function addedLines(id: string, version: string, added: Added, by: "update" | "use"): HTMLElement[] {
  const more = added.permissions.length > 0;
  const hint = (): string => {
    if (by === "update") return more ? t("admin.packages.update_more_hint") : t("admin.packages.update_hosts_hint");
    return more ? t("admin.packages.use_more_hint") : t("admin.packages.use_hosts_hint");
  };
  const read = added.permissions.map((p) => t("admin.packages.adds_read", { what: reads(p) ?? p }));
  return [
    h("strong", { class: "pk-hosts-q" }, more ? t("admin.packages.update_more_q", { id, version }) : t("admin.packages.update_hosts_q", { id, version })),
    h("p", { class: "hint" }, hint()),
    h("ul", { class: "pk-hosts" }, ...[...read, ...added.hosts].map((line) => h("li", {}, line))),
  ];
}

/** Opens the question for `r`'s update; Update sends it once, whatever the clicks. */
export function confirmUpdate<R>(anchor: HTMLElement, r: UpdateRow, offer: Offer, x: UpdateHooks<R>): void {
  let unsigned = !r.signed;
  const warn = h("p", { class: "auth-alert", hidden: !unsigned }, t("admin.packages.update_unsigned"));
  // Only of a signed one: for the other, `warn` says that nothing proves it is the same author's.
  const code = h("p", { class: "hint", hidden: unsigned }, t("admin.packages.update_code"));
  const msg = h("div", { class: "auth-alert", role: "alert" });
  const go = h("button", { class: "btn primary", type: "button" }, unsigned ? t("admin.packages.update_anyway") : t("admin.packages.update_yes"));
  const stay = h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel"));
  const q = h("div", { class: "confirm-q" }, ...offerLines(r, offer, code), warn);
  const status = h("p", { class: "hint", role: "status" });
  // The row's token prompt; read now, while the button is surely in the row.
  const slot = anchor.closest("[data-pkg]")?.querySelector<HTMLElement>(".pk-token");
  // What the owner was shown and said yes to; null until the server asks.
  let accepted: Added | null = null;
  let sending = false;
  /** Said in the question while it is open, else (the change was sent again from the token prompt) in a toast. */
  const say = (text: string): void => void (msg.isConnected ? (msg.textContent = text) : text && toast(text));
  const send = (token?: string): void => {
    if (sending || x.busy()) return;
    if (x.offline()) return say(updateRefusal({ code: "network", status: 0 }, true));
    sending = true;
    go.disabled = stay.disabled = true;
    const unlock = x.lock();
    const body: JsonBody = { kind: r.kind, id: r.id };
    if (unsigned) body["accept_unsigned"] = true;
    if (accepted) Object.assign(body, accepting(accepted));
    if (token) body["token"] = token;
    status.textContent = r.server ? busyText() : "";
    const end = (): void => {
      sending = false;
      go.disabled = stay.disabled = false;
      status.textContent = "";
      unlock();
    };
    void x.api
      .call<{ packages: R[]; reverted?: PackageReverted | null }>("POST", PATH, body)
      .then(
        (res) => {
          if (res.ok) {
            closePop(false);
            const back = res.value.reverted ?? undefined;
            x.done(res.value.packages, `${r.id}@${offer.version}`, back);
            // A switch back is said in the block's notice, which stays; never in a toast that goes away.
            if (back) return;
            return toast(t("admin.packages.updated", { id: r.id, version: offer.version }));
          }
          console.error(`admin packages: updating ${r.id} to ${offer.version} failed: ${res.error.code} (${res.error.status}) ${res.error.reason ?? ""}`);
          if (res.error.code === "package.update_unsigned") {
            // The server knows no key for it: ask again, as for an unsigned upload.
            unsigned = true;
            warn.hidden = false;
            code.hidden = true;
            go.textContent = t("admin.packages.update_anyway");
            return say("");
          }
          const added = addedIn(res.error);
          if (added) {
            // The second question: these, then the same request again with exactly them. Asked again if the set
            // changed meanwhile, never sent with anything the owner was not shown.
            accepted = added;
            q.replaceChildren(...addedLines(r.id, offer.version, added, "update"), warn);
            go.textContent = t("admin.packages.update_hosts_yes");
            return say("");
          }
          const inRow = slot && answerInRow(slot, x.api, res.error.code, x.offline, send, token);
          if (inRow) return (closePop(false), inRow);
          say(updateRefusal(res.error, x.offline()));
        },
        (e: unknown) => {
          console.error(`admin packages: updating ${r.id} failed unexpectedly`, e);
          say(errorHint({ code: "internal", status: 0 }));
        },
      )
      .finally(end);
  };
  go.addEventListener("click", () => send());
  openPop(anchor, h("div", { class: "confirm" }, q, status, msg, h("div", { class: "btn-row end" }, stay, go)), t("admin.packages.update_q", { id: r.id, version: offer.version }));
}

/** The row's Update to X button, or null when the list found no update for it. */
export function updateButton<R>(r: UpdateRow, describedBy: string, x: UpdateHooks<R>): HTMLElement | null {
  const offer = r.update;
  if (!offer || typeof offer.version !== "string") return null;
  const b = h("button", { class: "btn", type: "button", "aria-describedby": describedBy }, t("admin.packages.update_to", { version: offer.version }));
  b.addEventListener("click", () => {
    if (!x.busy()) confirmUpdate(b, r, offer, x);
  });
  const v = { version: offer.version };
  const why = offer.held ? t("admin.packages.update_held", v) : offer.held_token ? t("admin.packages.update_held_token", v) : null;
  const held = why ? h("p", { class: "hint pk-held" }, why) : null;
  return h("div", {}, held, h("div", { class: "btn-row" }, b));
}
