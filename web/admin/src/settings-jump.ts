/**
 * General is one long form: its groups get a jump list. On wide screens it sits under "General" in
 * the section list; below that, as a row of links on top of the form (settings.css shows one).
 * One IntersectionObserver marks the group in view with aria-current="location".
 */

import { h } from "./dom";
import { t } from "./i18n";

/** The headings the groups hang from (ids set in settings.ts), with their link text. */
const GROUPS: readonly (readonly [string, () => string])[] = [
  ["set-general", () => t("admin.settings.jump_site")],
  ["set-language", () => t("admin.settings.section_lang")],
  ["set-cf", () => t("admin.settings.section_cf")],
  ["set-privacy", () => t("admin.settings.section_privacy")],
];

/** Smooth scrolling unless the visitor asked for less motion. */
export const scrollMode = (): ScrollBehavior => (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth");

/** `form` is drawn into the page; `side` is the section list's box (the one holding the open "General" link), if any. */
let live: IntersectionObserver | undefined;

/** Stops the group observer when General leaves (another section is drawn). */
export function stopJump(): void {
  live?.disconnect();
  live = undefined;
}

export function mountJump(form: HTMLElement, side: Element | null): void {
  const heads = GROUPS.map(([id]) => form.querySelector<HTMLElement>(`#${id}`));
  const links = new Map<string, HTMLAnchorElement[]>();
  const mark = (id: string): void => {
    for (const [k, list] of links) for (const a of list) a.setAttribute("aria-current", k === id ? "location" : "false");
  };
  const list = (cls: string, item = ""): HTMLElement =>
    h(
      "nav",
      { class: cls, "aria-label": t("admin.settings.jump_label") },
      ...GROUPS.map(([id, label]) => {
        const a = h("a", { href: `#${id}`, class: item || null }, label());
        links.set(id, [...(links.get(id) ?? []), a]);
        a.addEventListener("click", (e) => {
          const head = form.querySelector<HTMLElement>(`#${id}`);
          if (!head) return;
          e.preventDefault();
          mark(id);
          head.scrollIntoView({ behavior: scrollMode(), block: "start" });
          head.tabIndex = -1;
          head.focus({ preventScroll: true });
        });
        return a;
      }),
    );
  form.prepend(list("jump jump-row"));
  const open = side?.querySelector("a[aria-current=page]");
  side?.querySelector(".jump-sub")?.remove();
  if (open) open.after(list("jump jump-sub", "sub"));
  mark(GROUPS[0]![0]);
  // One live observer: a form drawn again (Discard, a retry, another section) stops the last one.
  stopJump();
  if (typeof IntersectionObserver === "undefined") return;
  const seen = new Set<Element>();
  const io = new IntersectionObserver(
    (entries) => {
      if (!form.isConnected) return io.disconnect();
      for (const e of entries) (e.isIntersecting ? seen.add(e.target) : seen.delete(e.target));
      // The topmost group inside the view's upper part; none visible keeps the last.
      const top = heads.findIndex((el) => el && seen.has(el));
      if (top >= 0) mark(GROUPS[top]![0]);
    },
    { rootMargin: "0px 0px -60% 0px" },
  );
  for (const el of heads) if (el) io.observe(el);
  live = io;
  // The form leaving the page (another section or screen drawn in its place) stops it at once, as the save bar's padding does.
  if (typeof MutationObserver === "undefined") return;
  const gone = new MutationObserver(() => {
    if (form.isConnected) return;
    if (live === io) stopJump();
    else io.disconnect();
    gone.disconnect();
  });
  gone.observe(form.closest(".main") ?? document.body, { childList: true, subtree: true });
}
