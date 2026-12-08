/**
 * Unsaved edits in a Settings section ask before an admin link leaves it (beforeunload only covers
 * closing the tab). A form with edits to keep carries `data-hold` and answers the cancelable
 * `pb-leaving` event with preventDefault while it has unsaved edits: an event rather than an import,
 * so the lazy Appearance chunk carries no code of this one.
 */

import { h } from "./dom";
import { t } from "./i18n";
import { go } from "./router";
import { closePop, openPop } from "./ui";

const unsaved = (box: HTMLElement): boolean => [...box.querySelectorAll("[data-hold]")].some((el) => !el.dispatchEvent(new Event("pb-leaving", { cancelable: true })));

/** Holds admin links while a form in `box` has unsaved edits: a question by the link offers to stay or to leave. Stops once `box` is off the page. */
export function holdLeave(box: HTMLElement): void {
  const hold = (e: MouseEvent): void => {
    if (!box.isConnected) return document.body.removeEventListener("click", hold, true);
    if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    const a = (e.target as Element | null)?.closest("a");
    if (!a || a.target || a.hasAttribute("download") || a.getAttribute("href")?.startsWith("#")) return;
    const url = new URL(a.href, location.href);
    // Only links the router follows without a page load (router.ts); the rest meet beforeunload.
    if (url.origin !== location.origin || !url.pathname.startsWith("/admin/") || !unsaved(box)) return;
    // The router skips a click whose default is prevented.
    e.preventDefault();
    const stay = h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.settings.leave_stay"));
    const leave = h("button", { class: "btn danger", type: "button" }, t("admin.settings.leave_go"));
    leave.addEventListener("click", () => {
      closePop(false);
      document.body.removeEventListener("click", hold, true);
      go(url.pathname + url.search);
    });
    const q = h("div", { class: "confirm" }, h("div", { class: "confirm-q" }, h("strong", {}, t("admin.settings.leave_title")), h("p", { class: "hint" }, t("admin.settings.leave_body"))), h("div", { class: "btn-row end" }, stay, leave));
    openPop(a, q, t("admin.settings.leave_title"), { inline: false });
  };
  // On the body, capturing: before the router's listener on the document sees the click.
  document.body.addEventListener("click", hold, true);
}
