/**
 * The `image` and `list` option controls, split from form.ts so the common chunk stays under one
 * TCP window (Lighthouse mobile). form.ts imports this only when a declaration uses either type.
 */

import { h } from "../dom";
import { t } from "../i18n";
import { icon } from "../icons";
import type { Make } from "./form";

/** Media ids are typed in: the admin has no reusable picture picker yet (the editor's is bound to the post). */
const image: Make = (_d, id, _def, changed) => {
  const el = h("input", { class: "input", type: "number", id, inputmode: "numeric", min: 1, step: 1, placeholder: t("admin.options.none") });
  el.addEventListener("input", changed);
  return {
    node: el,
    targets: [el],
    group: false,
    extras: {
      desc: [],
      notes: [h("span", { class: "hint" }, t("admin.options.image_hint"))],
      show: (v) => (v === "" || v === null ? t("admin.options.none") : String(v)),
      check: (v) => (v !== "" && !(typeof v === "number" && Number.isInteger(v) && v > 0) ? t("admin.options.err_image") : undefined),
    },
    get: () => (el.value.trim() === "" ? "" : Number(el.value)),
    set: (v) => void (el.value = v === "" || v === null || v === undefined ? "" : String(v)),
  };
};

const list: Make = (d, id, _def, changed) => {
  const rows = h("div", { class: "list-f" });
  const add = h("button", { class: "btn", type: "button" }, icon("plus"), t("admin.options.list_add"));
  const inputs = (): HTMLInputElement[] => [...rows.querySelectorAll("input")];
  const sync = (): void => {
    inputs().forEach((el, i) => {
      el.setAttribute("aria-label", t("admin.options.list_item", { n: i + 1 }));
      el.parentElement?.querySelector("button")?.setAttribute("aria-label", t("admin.options.list_remove", { n: i + 1 }));
    });
    add.disabled = d.max_items !== null && inputs().length >= d.max_items;
  };
  const row = (value: string): HTMLInputElement => {
    const el = h("input", { class: "input", type: "text", autocomplete: "off", maxlength: d.max_len });
    el.value = value;
    el.addEventListener("input", changed);
    const del = h("button", { class: "ib", type: "button" }, icon("close"));
    del.addEventListener("click", () => {
      const at = inputs().indexOf(el);
      el.parentElement?.remove();
      sync();
      (inputs()[at] ?? inputs()[at - 1] ?? add).focus();
      changed();
    });
    rows.append(h("div", { class: "list-row" }, el, del));
    sync();
    return el;
  };
  add.addEventListener("click", () => {
    row("").focus();
    changed();
  });
  const node = h("div", { class: "list-f", id, role: "group" }, rows, h("div", { class: "btn-row" }, add));
  return {
    node,
    targets: [node],
    group: true,
    extras: {
      desc: d.max_items === null ? [] : [`${id}-max`],
      notes: d.max_items === null ? [] : [h("span", { class: "hint", id: `${id}-max` }, t("admin.options.list_max", { max: d.max_items }))],
      show: (v) => (Array.isArray(v) && v.length > 0 ? v.join(", ") : t("admin.options.none")),
      check: () => undefined,
    },
    // A blank line is not an item.
    get: () => inputs().map((el) => el.value.trim()).filter((v) => v !== ""),
    set: (v) => {
      rows.replaceChildren();
      for (const s of Array.isArray(v) ? v : []) row(String(s));
      sync();
    },
  };
};

export const MORE: Record<string, Make> = { image, list };
