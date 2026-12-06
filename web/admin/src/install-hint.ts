/**
 * A quiet note, once per device, that the admin works better on the Home Screen. iOS only: Safari there
 * offers push notifications and long-lived storage to installed apps only (Safari clears a tab's storage
 * after a week unused). Android has its own install prompt and a desktop browser needs none.
 */

import { t } from "./i18n";
import { toast } from "./ui";

/** Set the first time the note is shown: it is never shown twice on one device. */
const SEEN = "plumblog.install-hint";

interface Env {
  /** `navigator.standalone`: a boolean on iOS only (false in a tab, true when launched from the Home Screen), absent elsewhere. */
  standalone: unknown;
  /** `(display-mode: standalone)`: the installed app on any system. */
  displayStandalone: boolean;
  storage: Pick<Storage, "getItem" | "setItem">;
}

const read = (): Env => ({
  standalone: (navigator as { standalone?: unknown }).standalone,
  displayStandalone: matchMedia("(display-mode: standalone)").matches,
  storage: localStorage,
});

const seen = (s: Env["storage"]): boolean => {
  try {
    return s.getItem(SEEN) !== null;
  } catch {
    return false;
  }
};

export const shouldShow = (e: Env): boolean => e.standalone === false && !e.displayStandalone && !seen(e.storage);

export function maybeShow(e: Env = read()): void {
  if (!shouldShow(e)) return;
  try {
    e.storage.setItem(SEEN, "1");
  } catch {
    // Storage is blocked (private mode): the note may come again, which is better than never.
  }
  toast(t("admin.install.hint"), { action: { label: t("admin.install.got_it"), run: () => {} } });
}
