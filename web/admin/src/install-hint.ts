/**
 * A quiet card, once per device, saying the admin works better on the Home Screen. iOS Safari only:
 * it offers push notifications and long-lived storage to installed apps alone (a tab's storage is cleared after
 * a week unused). Android has its own install prompt and a desktop browser needs none. The shell checks
 * ui-extra.ts checks the cheap part (`navigator.standalone === false`) before it loads this chunk; the rest is decided here.
 */

import { h } from "./dom";
import { icon } from "./icons";
import { t } from "./i18n";

/** Set the first time the card is shown: it is never shown twice on one device. */
const SEEN = "plumblog.install-hint";

interface Env {
  /** `navigator.standalone`: a boolean on iOS only (false in a tab, true when launched from the Home Screen). */
  standalone: unknown;
  /** `(display-mode: standalone)`: the installed app on any system. */
  displayStandalone: boolean;
  userAgent: string;
  storage: Pick<Storage, "getItem" | "setItem">;
}

const read = (): Env => ({
  standalone: (navigator as { standalone?: unknown }).standalone,
  displayStandalone: matchMedia("(display-mode: standalone)").matches,
  userAgent: navigator.userAgent,
  storage: localStorage,
});

/** Safari itself: the other iOS browsers say so in their user agent, and an app's web view has no "Safari/". */
const safari = (ua: string): boolean => /Safari\//.test(ua) && !/CriOS|FxiOS|EdgiOS|OPiOS|GSA\//.test(ua);

const seen = (s: Env["storage"]): boolean => {
  try {
    return s.getItem(SEEN) !== null;
  } catch {
    return false;
  }
};

export const shouldShow = (e: Env): boolean => e.standalone === false && !e.displayStandalone && safari(e.userAgent) && !seen(e.storage);

/** iOS's Share icon: a box with an arrow leaving it. */
function shareGlyph(): SVGSVGElement {
  const svg = icon("close", "install-glyph");
  svg.innerHTML = '<path d="M12 15V4M8 8l4-4 4 4M7 10H6a1 1 0 0 0-1 1v8a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-8a1 1 0 0 0-1-1h-1"/>';
  return svg;
}

/** The area text ("install") is loaded by the caller, together with this chunk. */
export function maybeShow(e: Env = read()): void {
  if (!shouldShow(e)) return;
  try {
    e.storage.setItem(SEEN, "1");
  } catch {
    // Storage is blocked (private mode): the card may come again, which is better than never.
  }
  // The {share} spot in the sentence is where the icon goes.
  const mark = "\uE000";
  const [before = "", after = ""] = t("admin.install.steps", { share: mark }).split(mark);
  const card = h(
    "div",
    { class: "install-card", role: "region", "aria-labelledby": "install-title" },
    h(
      "div",
      { class: "install-body" },
      h("strong", { id: "install-title" }, t("admin.install.title")),
      h("p", {}, before, shareGlyph(), after),
      h("p", {}, t("admin.install.why")),
    ),
    h("button", { type: "button", class: "ib", "aria-label": t("admin.state.close"), title: t("admin.state.close"), onclick: () => card.remove() }, icon("close")),
  );
  document.body.append(card);
}
