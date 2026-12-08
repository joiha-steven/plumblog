/** Settings > General: the language controls. */

import { h } from "./dom";
import { langs, t } from "./i18n";
import { helpPair, labelRow } from "./help";
import { type Ctx } from "./settings-general-ctx";
import { langName, OFF, BY_LANG } from "./settings-general-text";

/** The main language select, the per-language pages switch and the list of other languages. */
export function langPart(c: Ctx) {
  const { initial, cur, fields, field, toggle, setError } = c;
  // The admin's own languages, and any stored one (the main language or in the list), so a stored language is never silently changed.
  const kept = new Set(initial.site_languages.split(",").filter(Boolean));
  const codes = [...new Set([...langs(), initial.site_lang, ...kept])];
  const select = h(
    "select",
    { class: "select" },
    ...codes.map((c) => h("option", { value: c, selected: c === initial.site_lang }, langName(c))),
  );
  // Multiple languages: off lists every post once in the main language; on, each language has its own pages.
  const hintFor = (): string => cur.multilang === BY_LANG ? t("admin.settings.multilang_on_hint") : t("admin.settings.multilang_off_hint");
  const multi = toggle("multilang", t("admin.settings.multilang"), hintFor(), { text: t("admin.settings.help_multilang"), guide: "translate" }, BY_LANG, OFF, () => showOthers());
  // One row per language but the main one: a stored set stays as stored (the main language too, hidden) until a box is changed.
  const rows = codes.map((code) => {
    const cb = h("input", { class: "cb", type: "checkbox", value: code, checked: kept.has(code) });
    cb.checked = kept.has(code);
    cb.addEventListener("change", () => {
      if (cb.checked) kept.add(code);
      else kept.delete(code);
      cur.site_languages = [...kept].sort().join(",");
      if (!c.saving) c.idle();
      setError("site_languages", undefined);
      c.refresh();
    });
    return { code, cb, row: h("label", { class: "opt" }, cb, h("span", {}, langName(code))) };
  });
  const othersErr = h("span", { class: "err", id: "set-site_languages-err" });
  othersErr.hidden = true;
  const othersNone = h("span", { class: "hint" }, t("admin.settings.other_langs_none"));
  const othersList = h("div", { role: "group", "aria-labelledby": "set-site_languages-label", "aria-describedby": "set-site_languages-hint set-site_languages-help" }, ...rows.map((r) => r.row), othersNone);
  const othersHelp = helpPair("set-site_languages", t("admin.settings.other_langs"), { text: t("admin.settings.help_site_languages"), guide: "translate" });
  const others = h(
    "div",
    { class: "field" },
    labelRow(h("span", { class: "label", id: "set-site_languages-label" }, t("admin.settings.other_langs")), othersHelp.btn),
    othersList,
    h("span", { class: "hint", id: "set-site_languages-hint" }, t("admin.settings.other_langs_hint")),
    othersHelp.panel,
    othersErr,
  );
  fields.site_languages = { input: othersList, err: othersErr, hintId: "set-site_languages-hint set-site_languages-help" };
  /** The list shows only while the switch is on, and never the main language. */
  const showOthers = (): void => {
    multi.hint.textContent = hintFor();
    others.hidden = cur.multilang !== BY_LANG;
    for (const r of rows) r.row.hidden = r.code === select.value;
    othersNone.hidden = rows.some((r) => !r.row.hidden);
  };
  select.addEventListener("change", showOthers);
  return { select, multi, others, rows, showOthers };
}
