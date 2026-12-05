/**
 * The blog's main menu block on the Tags screen: the few tags a theme shows at the top of every
 * page. MOCK: the choice lives in memory only until the theme side exists; the final home is
 * most likely Settings > Appearance, next to the theme's own options.
 */

import type { Api } from "../api/client";
import { h } from "../dom";
import { icon } from "../icons";
import { t } from "../i18n";
import { mountTagPicker } from "../tags/pick";
import type { TagLite } from "../tags/logic";

/** A menu holds a handful: more would not fit a reader's header. */
const MAX = 6;
/** What a fresh mock starts with (tag ids in fixtures/tags.json). */
const START = [1, 4, 6];

let saved: TagLite[] | undefined;

export function menuPanel(api: Api): HTMLElement {
  const chips = h("div", { class: "chips", role: "list", "aria-label": t("admin.taxa.menu_list") });
  const none = h("p", { class: "hint" }, t("admin.taxa.menu_empty"));
  const full = h("p", { class: "hint" });
  const well = h("div");
  let entries: TagLite[] = saved ?? [];

  const picker = mountTagPicker(well, {
    api,
    id: "menu-add",
    label: t("admin.taxa.menu_add"),
    placeholder: t("admin.taxa.menu_add_ph"),
    show: (name) => t("admin.nav.tag_name", { name }),
    exclude: () => entries.map((x) => x.id),
    clearOnPick: true,
    onChange: (tag) => {
      entries = [...entries, tag];
      draw();
      picker.input.focus();
    },
  });
  picker.input.classList.add("input");

  function draw(): void {
    saved = entries;
    chips.replaceChildren(
      ...entries.map((x) => {
        const label = t("admin.taxa.menu_remove", { name: t("admin.nav.tag_name", { name: x.name }) });
        return h(
          "span",
          { class: "tag", role: "listitem" },
          h("span", {}, t("admin.nav.tag_name", { name: x.name })),
          h("button", {
            class: "ib",
            type: "button",
            "aria-label": label,
            title: label,
            onclick: () => {
              entries = entries.filter((e) => e.id !== x.id);
              draw();
              picker.input.focus();
            },
          }, icon("close")),
        );
      }),
    );
    chips.hidden = entries.length === 0;
    none.hidden = entries.length > 0;
    const atMax = entries.length >= MAX;
    picker.input.disabled = atMax;
    full.hidden = !atMax;
    full.textContent = atMax ? t("admin.taxa.menu_full", { n: String(MAX) }) : "";
    picker.refresh();
  }

  // The starting tags are read by id so their names are the site's own.
  if (saved === undefined) {
    void Promise.all(START.map((id) => api.call<TagLite>("GET", `/api/v1/tags/${id}`))).then((rs) => {
      entries = rs.flatMap((r) => (r.ok ? [r.value] : []));
      draw();
    });
  }
  draw();
  return h(
    "section",
    { class: "sec menu-sec", "aria-labelledby": "menu-title" },
    h("header", {}, h("h2", { id: "menu-title" }, t("admin.taxa.menu_title")), h("p", { class: "hint" }, t("admin.taxa.menu_hint"))),
    chips,
    none,
    h("div", { class: "field" }, h("label", { for: "menu-add" }, t("admin.taxa.menu_add")), well, full),
  );
}
