/** The author's reply box under a comment: one box per row, the text kept when a send fails. */

import type { Api } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";
import { limitText } from "../ui";
import type { QueueItem } from "./logic";

export interface ReplyOptions {
  offline: () => boolean;
  /** The new comment, as the queue returns it. */
  done: (item: QueueItem) => void;
}

const failText = (code: string, status: number, fallback: string | undefined): string => {
  if (code === "network") return t("admin.state.network_title");
  if (code === "auth.forbidden") return t("admin.comments.err_reply_forbidden");
  if (status === 400 && code === "comments.form_invalid") return t("admin.comments.err_reply_target");
  return fallback ?? t("admin.comments.err_reply");
};

/** Opens the box under `row` (a second press only moves focus into the box already there). */
export function openReply(row: HTMLElement, c: QueueItem, from: HTMLElement, api: Api, o: ReplyOptions): void {
  const open = row.querySelector<HTMLTextAreaElement>(".cmt-reply-box textarea");
  if (open) return open.focus();
  const name = t("admin.comments.reply_named", { name: c.author_name });
  const text = h("textarea", { class: "textarea", rows: 3, "aria-label": name, placeholder: t("admin.comments.reply_label") });
  const err = h("p", { class: "hint cmt-reply-err", role: "alert", hidden: true });
  // The box is announced once it exists: a region that is already there reads out its change.
  const live = h("p", { class: "sr", role: "status" });
  const send = h("button", { class: "btn primary", type: "button", disabled: o.offline() }, t("admin.comments.reply_send"));
  const box = h(
    "div",
    { class: "cmt-reply-box", role: "group", "aria-label": name },
    text,
    live,
    err,
    h("div", { class: "btn-row end" }, h("button", { class: "btn", type: "button", onclick: () => (box.remove(), from.focus()) }, t("admin.comments.reply_cancel")), send),
  );
  send.onclick = async () => {
    if (send.getAttribute("aria-busy") || !text.value.trim()) return text.focus();
    send.setAttribute("aria-busy", "true");
    send.disabled = true;
    const r = await api.call<QueueItem>("POST", `/api/v1/comments/${c.id}/reply`, { body: text.value });
    send.removeAttribute("aria-busy");
    send.disabled = o.offline();
    if (r.ok) {
      box.remove();
      o.done(r.value);
      return;
    }
    // The client sends the writer to sign in on a 401; the text stays for after.
    if (r.error.code === "auth.unauthenticated") return;
    if (r.error.code !== "network") console.error(`admin comments: reply to comment ${c.id} failed: ${r.error.code} (${r.error.status})`);
    err.textContent = failText(r.error.code, r.error.status, limitText(r.error));
    err.hidden = false;
    text.focus();
  };
  row.append(box);
  text.focus();
  setTimeout(() => (live.textContent = t("admin.comments.reply_opened")), 50);
}

/** The Reply key of a row: opens the box under it. */
export function replyButton(c: QueueItem, api: Api, o: ReplyOptions): HTMLButtonElement {
  const label = t("admin.comments.reply_named", { name: c.author_name });
  const btn = h("button", { class: "btn", type: "button", "data-act": "reply", "aria-label": label, disabled: o.offline() }, t("admin.comments.reply"));
  btn.onclick = () => {
    const row = btn.closest<HTMLElement>(".cmt");
    if (row) openReply(row, c, btn, api, o);
  };
  return btn;
}
