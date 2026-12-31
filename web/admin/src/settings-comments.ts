/** Settings > Comments: the site-wide switch (it moved here from General; same setting key, same
 * request) and how comments work, as plain read-only rows: they cannot be changed here, so they
 * are text, not disabled fields. The switch saves as it is flipped and goes back if the save fails. */

import { type Api, type ApiError, type Me, waitSecs } from "./api/client";
import { h } from "./dom";
import { getOnce } from "./early";
import { t } from "./i18n";
import { GUIDES } from "./help";
import { follow } from "./network";
import { failed, limitText, toast } from "./ui";
import { botSection } from "./settings-bot";
import { mailSection, mailStart } from "./settings-comments-mail";

export interface Setup {
  turnstile: "ready" | "site_key" | "secret" | "origin";
  /** A Cloudflare token is stored, and "Allow updates from the admin" is on: both are needed to set the bot check up from here. */
  token_stored: boolean;
  admin_updates: boolean;
  /** The Worker version that answered; null outside Cloudflare. */
  version_id: string | null;
  /** `blog deploy` put this blog here, so `blog setup` can repair it. */
  deployed_by_cli: boolean;
  edit_minutes: number;
  rate_count: number;
  rate_minutes: number;
  /** The digest email's state: off, on, address, binding, failing or anonymity. */
  mail: string;
  /** Readers' reply subscriptions: anonymity, plan, address or binding (what stands in the way), else off or on. Missing from an older Worker. */
  replies?: string;
}

/** The plain message for a refused switch write. Kept here, not taken from the General text module, so this page's code does not wait for that module to load. */
function saveFailed(e: ApiError): string {
  const wait = limitText(e);
  if (wait) return wait;
  switch (e.code) {
    case "network":
      return t("admin.settings.err_network");
    case "auth.forbidden":
      return t("admin.settings.err_forbidden");
    case "input.invalid":
      return t("admin.settings.err_invalid");
    case "api.rate_limited":
      return t("admin.settings.err_rate_limited", { secs: String(waitSecs(e.retry_after)) });
    default:
      return t("admin.settings.err_other", { code: e.code });
  }
}

/** The three rules that need no read, as dt/dd pairs. */
function commentsRules(): HTMLElement[] {
  const pair = (name: string, text: string): HTMLElement[] => [h("dt", {}, name), h("dd", {}, text)];
  return [
    ...pair(t("admin.settings.comments_new_name"), t("admin.settings.comments_new")),
    ...pair(t("admin.settings.comments_trusted_name"), t("admin.settings.comments_trusted")),
    ...pair(t("admin.settings.comments_replies_name"), t("admin.settings.comments_replies")),
  ];
}

export type Reads = Promise<[Awaited<ReturnType<typeof readSettings>>, Awaited<ReturnType<typeof readSetup>>]>;
export const readSettings = (api: Api) => getOnce<{ settings: Record<string, unknown> }>(api, "/api/v1/settings");
export const readSetup = (api: Api) => getOnce<Setup>(api, "/api/v1/comments/setup");

/** The two reads the page needs; the caller starts them while the page's code loads, so they are not a wave behind it. */
export function readComments(api: Api): Reads {
  return Promise.all([readSettings(api), readSetup(api)]);
}

export function mountCommentsSettings(content: HTMLElement, api: Api, top: HTMLElement, me: Me, offline: () => boolean, first: Reads): void {
  let reads: Reads | undefined = first;
  const load = (): void => {
    const now = reads ?? readComments(api);
    reads = undefined;
    void now.then(([r, su]) => {
      if (!su.ok) {
        content.replaceChildren(top, failed(su.error, load));
        return;
      }
      if (!r.ok) {
        content.replaceChildren(top, failed(r.error, load));
        return;
      }
      // On unless stored as `false`, as the Worker reads it.
      const on = r.value.settings?.["site_comments"] !== false;
      const box = h("input", { class: "sw", type: "checkbox", role: "switch", id: "set-site_comments", name: "site_comments", checked: on, "aria-describedby": "set-site_comments-hint set-site_comments-help" });
      const err = h("span", { class: "err", id: "set-site_comments-err" });
      err.hidden = true;
      box.checked = on;
      const sync = (): void => {
        box.disabled = offline();
      };
      sync();
      box.addEventListener("change", async () => {
        const want = box.checked;
        box.disabled = true;
        err.hidden = true;
        box.removeAttribute("aria-invalid");
        const res = await api.call<undefined>("PUT", "/api/v1/settings/site_comments", { value: want }, true);
        if (res.ok) toast(t("admin.settings.saved"));
        else {
          box.checked = !want;
          if (res.error.code !== "network") console.error(`admin settings: saving site_comments failed: ${res.error.code} (${res.error.status})`);
          err.textContent = saveFailed(res.error);
          err.hidden = false;
          box.setAttribute("aria-invalid", "true");
        }
        sync();
      });
      follow(box, sync);
      const row = h("div", { class: "field" }, h("div", { class: "lab between" }, h("div", { class: "lab" }, h("label", { class: "opt", for: "set-site_comments" }, t("admin.settings.comments"))), h("label", { class: "sw-hit", for: "set-site_comments" }, box)), h("span", { class: "hint", id: "set-site_comments-hint" }, t("admin.settings.comments_hint")), h("span", { class: "hint", id: "set-site_comments-help" }, t("admin.settings.help_site_comments")), err);
      const sv = su.value;
      const more: [string, string][] = [
        [t("admin.comments.rule_name.edit"), t("admin.comments.rule.edit", { n: String(sv.edit_minutes) })],
        [t("admin.comments.rule_name.rate"), t("admin.comments.rule.rate", { n: String(sv.rate_count), m: String(sv.rate_minutes) })],
      ];
      const notify = h("section", { class: "sec cols", "aria-labelledby": "set-comments-notify" }, h("h3", { class: "grp", id: "set-comments-notify" }, t("admin.comments.notify_title")), h("p", { class: "hint" }, t("admin.comments.notify_webhook")), h("div", {}, h("a", { class: "linkbtn flush-start", href: "/admin/settings/webhooks" }, t("admin.comments.notify_webhook_open"))), h("p", { class: "hint" }, t("admin.comments.notify_hint")), h("div", {}, h("a", { class: "linkbtn flush-start", href: `${GUIDES}setup.md`, target: "_blank", rel: "noopener" }, t("admin.settings.help_more"))));
      const all = h("dl", { class: "kv fit" }, ...commentsRules(), ...more.flatMap(([k, v]) => [h("dt", {}, k), h("dd", {}, v)]));
      content.replaceChildren(top, h("section", { class: "sec cols" }, row), botSection(api, sv, { me, offline }), h("section", { class: "sec cols" }, h("h3", { class: "grp" }, t("admin.settings.comments_rules")), all), notify, ...mailSection(api, mailStart(r.value.settings, sv.mail, sv.replies), offline, saveFailed));
    });
  };
  load();
}
