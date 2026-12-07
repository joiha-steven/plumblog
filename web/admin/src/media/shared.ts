/** Small pieces both the first view and the lazy details draw. */

import type { MediaItem } from "../api/client";
import { h } from "../dom";
import { lang, t } from "../i18n";
import { dimensions, formatBytes, kindOf } from "./logic";

/** Size and, for a picture, its pixels; for a file the type instead (PDF, ZIP). */
export const metaOf = (m: MediaItem): string => `${formatBytes(m.bytes, lang())} \u00b7 ${m.kind === "picture" ? dimensions(m) : kindOf(m.mime, m.src.slice(m.src.lastIndexOf("/") + 1))}`;

/** The no-description marker: a lit lamp and the words, so it never rests on colour alone. */
export const lamp = (cls: string): HTMLElement => h("span", { class: cls }, h("span", { class: "lamp" }), t("admin.media.no_alt"));
