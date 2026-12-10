/**
 * One tag chip of the post's Tags field (fields.ts): its place in the order is part of the post (the
 * first tag is the primary one, and a section when the tag is one). Move earlier / later keys, or Alt + Left /
 * Right on a focused key of the chip; the remove key stays last.
 */

import type { Api } from "../api/client";
import { h } from "../dom";
import { icon } from "../icons";
import { t } from "../i18n";

export interface ChipOpts {
  id: number;
  label: string;
  index: number;
  total: number;
  section: boolean;
  gone: boolean;
  /** The id of the hint that names the Alt keys. */
  hint: string;
  move: (id: number, d: -1 | 1) => void;
  remove: (id: number) => void;
}

/** The chip's spoken name: the tag, then what it is. */
export function chipName(label: string, primary: boolean, section: boolean): string {
  const name = { name: label };
  if (primary) return section ? t("admin.editor.fields.tag_primary_section", name) : t("admin.editor.fields.tag_primary", name);
  return section ? t("admin.editor.fields.tag_section", name) : label;
}

export function tagChip(o: ChipOpts): HTMLElement {
  const primary = o.index === 0;
  const key = (d: -1 | 1) =>
    h(
      "button",
      { type: "button", class: d < 0 ? "ib" : "ib flip", "data-d": String(d), disabled: o.index + d < 0 || o.index + d >= o.total, "aria-label": d < 0 ? t("admin.editor.fields.tag_earlier", { name: o.label }) : t("admin.editor.fields.tag_later", { name: o.label }), onclick: () => o.move(o.id, d) },
      icon("back"),
    );
  const chip = h(
    "span",
    { class: `tag${o.gone ? " gone" : ""}${primary ? " primary" : ""}`, role: "group", "data-id": String(o.id), "aria-label": chipName(o.label, primary, o.section), ...(o.total > 1 ? { "aria-describedby": o.hint } : {}) },
    h("span", {}, o.label),
    primary ? h("span", { class: "tag-flag" }, t("admin.editor.fields.tag_flag")) : null,
    o.total > 1 ? [key(-1), key(1)] : null,
    h("button", { type: "button", class: "ib", "aria-label": t("admin.editor.fields.tag_remove", { name: o.label }), onclick: () => o.remove(o.id) }, icon("close")),
  );
  chip.addEventListener("keydown", (e) => {
    if (!e.altKey || (e.key !== "ArrowLeft" && e.key !== "ArrowRight")) return;
    e.preventDefault();
    o.move(o.id, e.key === "ArrowLeft" ? -1 : 1);
  });
  return chip;
}

/** The ids of the site's sections, once: a failed read is tried again on the next draw. */
export async function loadSections(ui: { sections: Set<number>; sectionsAsked: boolean }, api: Api, then: () => void): Promise<void> {
  if (ui.sectionsAsked) return;
  ui.sectionsAsked = true;
  const r = await api.call<{ sections: { id: number }[] }>("GET", "/api/v1/tags/sections");
  if (!r.ok) {
    console.warn(`admin editor: sections did not load: ${r.error.code} (${r.error.status})`);
    ui.sectionsAsked = false;
    return;
  }
  for (const s of r.value.sections) ui.sections.add(s.id);
  then();
}
