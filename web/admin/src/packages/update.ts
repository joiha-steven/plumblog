/**
 * Update to X on an installed package's row (`POST /api/v1/packages/update`, decision 2026-12-10-package-update-install):
 * shown only when the list row carries `update`, the update the daily check found. The question shows the version, the
 * download size and the author's changelog as plain text (never markup: it comes from the author's site). An unsigned
 * package is updated only after the owner says so: the row's `signed: false` says it up front, and a
 * `package.update_unsigned` answer turns the same question into Update anyway. A plugin update that talks to outside
 * hosts its version in place does not is refused (`package.hosts_added`, decision 2026-12-10-plugin-updates): the
 * question then lists those hosts, and its confirm sends the same request again with exactly them as `accept_hosts`.
 */

import type { Api, ApiError, JsonBody } from "../api/client";
import type { PackageReverted } from "../api/model.gen";
import { h } from "../dom";
import { t } from "../i18n";
import { closePop, errorHint, openPop, toast } from "../ui";

export interface Offer {
  version: string;
  size: number;
  changelog: string;
}

export interface UpdateRow {
  kind: string;
  id: string;
  version: string;
  signed: boolean;
  update?: Offer | null;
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
  // A failed rebuild of a plugin's background part, which the server undid.
  if (e.code.startsWith("update.")) return t("admin.options.server_failed");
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

/** The question's lines: version, size, What's new as text. */
function offerLines(r: UpdateRow, offer: Offer): HTMLElement[] {
  // Plain text only (`.pk-news` keeps its line breaks): the changelog is the author's words, never markup.
  const news = h("div", { class: "hint pk-news" });
  news.textContent = offer.changelog.trim() || t("admin.packages.update_news_none");
  return [
    h("strong", {}, t("admin.packages.update_q", { id: r.id, version: offer.version })),
    h("p", { class: "hint" }, t("admin.packages.update_size", { size: sizeText(offer.size) })),
    h("p", { class: "hint" }, t("admin.packages.update_hint")),
    h("strong", {}, t("admin.packages.update_news")),
    news,
  ];
}

/**
 * The second question's lines: the outside hosts a version adds, one per line, as text (they come from the author's zip).
 * Also asked when a plugin version is switched on by hand (index.ts), with its own hint.
 */
export function hostsLines(id: string, version: string, hosts: string[], hint = t("admin.packages.update_hosts_hint")): HTMLElement[] {
  return [
    h("strong", { class: "pk-hosts-q" }, t("admin.packages.update_hosts_q", { id, version })),
    h("p", { class: "hint" }, hint),
    h("ul", { class: "pk-hosts" }, ...hosts.map((host) => h("li", {}, host))),
  ];
}

/** Opens the question for `r`'s update; Update sends it once, whatever the clicks. */
export function confirmUpdate<R>(anchor: HTMLElement, r: UpdateRow, offer: Offer, x: UpdateHooks<R>): void {
  let unsigned = !r.signed;
  const warn = h("p", { class: "auth-alert", hidden: !unsigned }, t("admin.packages.update_unsigned"));
  const msg = h("div", { class: "auth-alert", role: "alert" });
  const go = h("button", { class: "btn primary", type: "button" }, unsigned ? t("admin.packages.update_anyway") : t("admin.packages.update_yes"));
  const stay = h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel"));
  const q = h("div", { class: "confirm-q" }, ...offerLines(r, offer), warn);
  // The added hosts the owner was shown and said yes to; null until the server asks.
  let hosts: string[] | null = null;
  let sending = false;
  go.addEventListener("click", () => {
    if (sending || x.busy()) return;
    if (x.offline()) return void (msg.textContent = updateRefusal({ code: "network", status: 0 }, true));
    sending = true;
    go.disabled = stay.disabled = true;
    const unlock = x.lock();
    const body: JsonBody = { kind: r.kind, id: r.id };
    if (unsigned) body["accept_unsigned"] = true;
    if (hosts) body["accept_hosts"] = hosts;
    const end = (): void => {
      sending = false;
      go.disabled = stay.disabled = false;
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
            go.textContent = t("admin.packages.update_anyway");
            return void (msg.textContent = "");
          }
          const added = (res.error.hosts ?? []).filter((x): x is string => typeof x === "string");
          if (res.error.code === "package.hosts_added" && added.length) {
            // The second question: these hosts, then the same request again with exactly them. Asked again if the
            // set changed meanwhile, never sent with hosts the owner was not shown.
            hosts = added;
            q.replaceChildren(...hostsLines(r.id, offer.version, hosts), warn);
            go.textContent = t("admin.packages.update_hosts_yes");
            return void (msg.textContent = "");
          }
          msg.textContent = updateRefusal(res.error, x.offline());
        },
        (e: unknown) => {
          console.error(`admin packages: updating ${r.id} failed unexpectedly`, e);
          msg.textContent = errorHint({ code: "internal", status: 0 });
        },
      )
      .finally(end);
  });
  openPop(anchor, h("div", { class: "confirm" }, q, msg, h("div", { class: "btn-row end" }, stay, go)), t("admin.packages.update_q", { id: r.id, version: offer.version }));
}

/** The row's Update to X button, or null when the list found no update for it. */
export function updateButton<R>(r: UpdateRow, describedBy: string, x: UpdateHooks<R>): HTMLElement | null {
  const offer = r.update;
  if (!offer || typeof offer.version !== "string") return null;
  const b = h("button", { class: "btn", type: "button", "aria-describedby": describedBy }, t("admin.packages.update_to", { version: offer.version }));
  b.addEventListener("click", () => {
    if (!x.busy()) confirmUpdate(b, r, offer, x);
  });
  return h("div", { class: "btn-row" }, b);
}
