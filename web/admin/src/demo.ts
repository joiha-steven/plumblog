/** The demo site (`DEMO_MODE`): one toast, whatever screen the refused write came from. */

import { t } from "./i18n";
import { toast } from "./ui";

const GAP_MS = 4000;
let last = 0;

/** A refused write: says so once, however many calls (an autosave, a batch) were refused together. */
export function refused(): void {
  const now = Date.now();
  if (now - last < GAP_MS) return;
  last = now;
  toast(t("admin.demo.refused"), 5000);
}
