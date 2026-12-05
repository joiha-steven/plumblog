/** Small pieces both the first view and the lazy details draw. */

import type { MediaItem } from "../api/client";
import { h } from "../dom";
import { lang, t } from "../i18n";
import { dimensions, formatBytes } from "./logic";

export const metaOf = (m: MediaItem): string => `${formatBytes(m.bytes, lang())} \u00b7 ${dimensions(m)}`;

/** The no-description marker: a lit lamp and the words, so it never rests on colour alone. */
export const lamp = (cls: string): HTMLElement => h("span", { class: cls }, h("span", { class: "lamp" }), t("admin.media.no_alt"));
