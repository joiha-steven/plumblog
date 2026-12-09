/** The "Browser" key of a comment row: trust, block or reset the browser behind it, and with the
 * tick also move its waiting comments. The count in the question is the server's, read when the
 * question opens, so it is never stale and never a guess. */

import type { Api } from "../api/client";
import type { Commenter, CommenterChange } from "../api/model.gen";
import { h } from "../dom";
import { t } from "../i18n";
import { closePop, limitText, openPop, toast } from "../ui";
import type { QueueItem } from "./logic";

type Next = CommenterChange["status"];

/** What can be done to a browser in `status`, in the order shown. */
export const nextStates = (status: Next): readonly Next[] => (status === "new" ? ["trusted", "blocked"] : status === "trusted" ? ["blocked", "new"] : ["trusted", "new"]);

const act = (s: Next): string =>
  // i18n: admin.comments.browser_act.trusted admin.comments.browser_act.blocked admin.comments.browser_act.new
  t(`admin.comments.browser_act.${s}`);

/** "12" or, past what one press moves, "500+". */
export const waiting = (c: Pick<Commenter, "pending" | "bulk_max">): string => (c.pending > c.bulk_max ? t("admin.comments.count_over", { n: String(c.bulk_max) }) : String(c.pending));

export interface BrowserOptions {
  offline: () => boolean;
  /** After a change: the queue is read again. */
  done: () => void;
}

export function browserButton(c: QueueItem, api: Api, o: BrowserOptions): HTMLButtonElement {
  const label = t("admin.comments.browser_named", { name: c.author_name });
  const btn = h("button", { class: "btn", type: "button", "data-act": "browser", "aria-label": label, "aria-haspopup": "dialog", "aria-expanded": "false", disabled: o.offline() }, t("admin.comments.browser"));
  btn.onclick = async () => {
    if (btn.getAttribute("aria-busy") || c.commenter_id === null) return;
    btn.setAttribute("aria-busy", "true");
    const r = await api.call<Commenter>("GET", `/api/v1/commenters/${c.commenter_id}`);
    btn.removeAttribute("aria-busy");
    if (!r.ok) {
      if (r.error.code !== "network") console.error(`admin comments: reading browser ${c.commenter_id} failed: ${r.error.code} (${r.error.status})`);
      toast(r.error.code === "network" ? t("admin.state.network_title") : (limitText(r.error) ?? t("admin.comments.err_browser")), 6000);
      return;
    }
    ask(btn, c.commenter_id, r.value, api, o);
  };
  return btn;
}

function ask(btn: HTMLButtonElement, id: number, b: Commenter, api: Api, o: BrowserOptions): void {
  const tick = h("input", { class: "cb", type: "checkbox", id: `bulk-${id}` });
  const keys = nextStates(b.status).map((s) => h("button", { type: "button", class: s === "blocked" ? "btn danger" : "btn primary", "data-to": s, onclick: () => void apply(s) }, act(s)));
  const set = (disabled: boolean): void => {
    for (const k of keys) k.disabled = disabled;
  };
  async function apply(to: Next): Promise<void> {
    set(true);
    const r = await api.call<CommenterChange>("PUT", `/api/v1/commenters/${id}/status`, { status: to, bulk: tick.checked && to !== "new" });
    if (!r.ok) {
      set(o.offline());
      // A 401 is already handled by the api client (it sends the writer to sign in); the toast is for every other failure.
      console.error(`admin comments: changing browser ${id} failed: ${r.error.code} (${r.error.status})`);
      toast(r.error.code === "network" ? t("admin.state.network_title") : (limitText(r.error) ?? t("admin.comments.err_browser")), 6000);
      return;
    }
    closePop(false);
    // i18n: admin.comments.browser_done.trusted admin.comments.browser_done.blocked admin.comments.browser_done.new
    const base = t(`admin.comments.browser_done.${r.value.status}`);
    const text = r.value.moved > 0 ? `${base} ${t("admin.comments.browser_moved", { n: String(r.value.moved) })}` : base;
    // Undo puts the browser's state back and nothing else: comments that moved with it stay where they went.
    toast(text, { ms: 10_000, action: { label: t("admin.comments.undo"), run: () => void undo(b.status) } });
    o.done();
  }
  async function undo(prev: Next): Promise<void> {
    const r = await api.call<CommenterChange>("PUT", `/api/v1/commenters/${id}/status`, { status: prev, bulk: false });
    if (!r.ok) {
      console.error(`admin comments: undoing browser ${id} failed: ${r.error.code} (${r.error.status})`);
      toast(r.error.code === "network" ? t("admin.state.network_title") : (limitText(r.error) ?? t("admin.comments.err_browser")), 6000);
      return;
    }
    // i18n: admin.comments.browser_done.trusted admin.comments.browser_done.blocked admin.comments.browser_done.new
    toast(t(`admin.comments.browser_done.${prev}`));
    o.done();
  }
  // i18n: admin.comments.browser_state.new admin.comments.browser_state.trusted admin.comments.browser_state.blocked
  const state = t(`admin.comments.browser_state.${b.status}`);
  const bulk = b.pending > 0 ? h("label", { class: "opt", for: `bulk-${id}` }, tick, h("span", {}, t("admin.comments.browser_bulk", { n: waiting(b) }))) : null;
  const cancel = h("button", { type: "button", class: "btn", onclick: () => closePop() }, t("admin.common.cancel"));
  openPop(btn, h("div", { class: "confirm" }, h("div", { class: "confirm-q" }, h("strong", {}, t("admin.comments.browser_title")), h("p", { class: "hint" }, state)), bulk, h("div", { class: "btn-row end" }, cancel, ...keys)), t("admin.comments.browser_title"));
}
