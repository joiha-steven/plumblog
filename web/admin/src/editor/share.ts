/**
 * The "Share" button on the Published toast: the system share sheet where the browser has one (phones,
 * and Safari and Edge on desktop), a "Copy link" button where it does not. With neither there is no button.
 */

import { t } from "../i18n";
import { toast } from "../ui";

type Nav = Partial<Pick<Navigator, "share">> & { clipboard?: Pick<Clipboard, "writeText"> };

/** A page address as a full URL: a share sheet or a clipboard needs more than the path. */
export const absolute = (path: string, origin: string = location.origin): string => new URL(path, origin).href;

export function shareAction(url: string, title: string, nav: Nav = navigator): { label: string; run: () => void } | undefined {
  const share = nav.share?.bind(nav);
  if (share) {
    return {
      label: t("admin.editor.pub.share"),
      run: () =>
        void share({ url, title }).catch((e: unknown) => {
          // Closing the sheet is the person's choice, not a failure.
          if (e instanceof Error && e.name === "AbortError") return;
          console.error("admin: the share sheet failed", e);
          toast(t("admin.editor.pub.share_failed"), 6000);
        }),
    };
  }
  const clip = nav.clipboard;
  if (!clip) return undefined;
  return {
    label: t("admin.editor.pub.copy_link"),
    run: () =>
      void clip.writeText(url).then(
        () => toast(t("admin.editor.pub.link_copied")),
        (e: unknown) => {
          console.error("admin: the clipboard refused the post link", e);
          toast(t("admin.editor.pub.link_copy_failed"), 6000);
        },
      ),
  };
}
