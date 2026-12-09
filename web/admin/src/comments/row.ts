/** One comment row and the Flat/Threads switch: the parts of the Comments screen that are only DOM. */

import { h } from "../dom";
import { lang, t } from "../i18n";
import type { QueueItem } from "./logic";
import type { View } from "./threads";

const when = (ms: number): string => new Intl.DateTimeFormat(lang(), { dateStyle: "medium", timeStyle: "short" }).format(ms);

const postStatus = (s: string): string =>
  // i18n: admin.status.draft admin.status.scheduled admin.status.published admin.status.trashed
  t(`admin.status.${s}`);

/**
 * The row: who, when, the text (clamped, with its toggle), the post it is on (not repeated for a
 * reply under its parent) and `actions`. A hidden comment shows a stub line, never its text.
 */
export function commentRow(c: QueueItem, nested: boolean, actions: readonly Node[]): HTMLElement {
  const text = h("div", { class: "cmt-body", dir: "auto" });
  // The server sanitizes `body_html` (the reader site prints it as is); links still open away from the admin.
  text.innerHTML = c.body_html;
  for (const a of text.querySelectorAll("a")) a.setAttribute("target", "_blank"), a.setAttribute("rel", "noopener noreferrer nofollow ugc");
  const toggle = h(
    "button",
    {
      class: "cmt-toggle",
      type: "button",
      hidden: true,
      "aria-expanded": "false",
      onclick: () => {
        const open = text.classList.toggle("open");
        toggle.setAttribute("aria-expanded", String(open));
        toggle.textContent = open ? t("admin.comments.less") : t("admin.comments.more");
      },
    },
    t("admin.comments.more"),
  );
  const title = c.post_title || t("admin.posts.untitled");
  const post = nested
    ? null
    : h(
        "div",
        { class: "cmt-post" },
        h("span", { class: "cmt-on" }, t("admin.comments.on")),
        c.post_url !== null ? h("a", { href: c.post_url, target: "_blank", rel: "noopener" }, title) : h("span", { class: "cmt-title" }, title),
        c.post_url === null && c.post_status !== null ? h("span", { class: `st ${c.post_status}` }, postStatus(c.post_status)) : null,
      );
  return h(
    "div",
    { class: `cmt${nested ? " cmt-nested" : ""}${c.hidden ? " cmt-stub" : ""}`, "data-id": c.id },
    h(
      "div",
      { class: "cmt-main" },
      h(
        "div",
        { class: "cmt-top" },
        h("b", { class: "cmt-who", dir: "auto" }, c.hidden ? t("admin.comments.hidden_title") : c.author_name),
        c.author ? h("span", { class: "st published" }, t("admin.comments.author")) : null,
        h("span", { class: "row-date" }, when(c.created_at)),
        c.edited ? h("span", { class: "row-date" }, t("admin.comments.edited")) : null,
      ),
      c.hidden ? h("p", { class: "hint cmt-hidden" }, t("admin.comments.hidden_hint")) : text,
      c.hidden ? null : toggle,
      c.thread_more ? h("p", { class: "hint" }, t("admin.comments.thread_more")) : null,
      post,
    ),
    h("div", { class: "btn-row cmt-act" }, ...actions),
  );
}

/** Sets (or, with null, drops) one address parameter as a new history entry, so Back returns to the choice before (the router redraws on popstate). */
export function pushParam(name: string, value: string | null): void {
  const url = new URL(location.href);
  if (value === null) url.searchParams.delete(name);
  else url.searchParams.set(name, value);
  const href = url.pathname + url.search;
  if (href !== location.pathname + location.search) history.pushState(null, "", href);
}

/** The Flat/Threads switch; `pick` runs after the address has taken the choice (a new history entry, so Back returns). */
export function viewSwitch(current: () => View, pick: (v: View) => void): HTMLElement {
  const buttons = new Map<View, HTMLButtonElement>();
  const paint = (): void => {
    for (const [k, b] of buttons) b.setAttribute("aria-pressed", String(k === current()));
  };
  for (const k of ["flat", "threads"] as const) {
    const choose = (): void => {
      if (k === current()) return;
      pushParam("view", k === "flat" ? null : k);
      pick(k);
      paint();
    };
    // i18n: admin.comments.view_flat admin.comments.view_threads
    buttons.set(k, h("button", { type: "button", "aria-pressed": "false", onclick: choose }, t(`admin.comments.view_${k}`)));
  }
  paint();
  return h("div", { class: "seg snug", role: "group", "aria-label": t("admin.comments.view") }, ...buttons.values());
}
