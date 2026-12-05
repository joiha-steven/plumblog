/**
 * The media screen's upload part (button, drop hint, tray, "Make sizes"): a lazy module, started
 * right after the screen mounts, so the first view does not carry the encoder, the tray or the
 * backfill. Only for those the API lets add pictures.
 */

import type { Api, Me, MediaItem } from "../api/client";
import { t } from "../i18n";
import { mountTray } from "../tray";
import { mountBackfill } from "./backfill";
import { mountUpload } from "./upload";

export interface UploadCtx {
  api: Api;
  me: Me;
  box: HTMLElement;
  main: HTMLElement;
  /** The page header, where the Upload button goes. */
  top: HTMLElement;
  added: (m: MediaItem) => void;
  existing: (m: MediaItem, busy: boolean) => void;
  show: (m: MediaItem) => void;
  /** Puts the "Make sizes" panel in the page. */
  place: (el: HTMLElement) => void;
  changed: () => void;
}

export function mountUploader(c: UploadCtx): { hint: HTMLElement; startBackfill: () => void; add: (files: File[]) => void } {
  const { top, box } = c;
  const tray = mountTray(box, { label: t("admin.media.tray_label"), focusFallback: () => top.querySelector<HTMLElement>(".up-add .btn"), summary: (s) => (s.failed ? t("admin.media.tray_sum_failed", { done: String(s.done), total: String(s.total), failed: String(s.failed) }) : t("admin.media.tray_sum", { done: String(s.done), total: String(s.total) })) });
  const up = mountUpload({ api: c.api, box, main: c.main, tray, added: c.added, existing: c.existing, show: c.show });
  top.append(up.button);
  const startBackfill = mountBackfill({ api: c.api, me: c.me, box, tray, place: c.place, changed: c.changed });
  return { hint: up.hint, startBackfill, add: up.add };
}
