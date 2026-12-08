/** The admin language switch: the account page and the sign-in screens (the shell's bundle has no use for it). */
import { h } from "../dom";
import { lang, langs, setLang, t } from "../i18n";

/**
 * One menu of the languages the admin speaks, applied by its button (or Enter), which sets the cookie and reloads.
 * A menu, not a row of keys: seven keys made one unbreakable row that pushed the sign-in form off a phone screen
 * (audit 2026-12-09). Not applied on `change`: on Windows the arrow keys on a closed menu fire `change` at each step,
 * so a keyboard user got a reload per step (WCAG 3.2.2).
 */
export function langSwitch(): HTMLElement {
  // i18n: admin.lang.en admin.lang.es admin.lang.ja admin.lang.ko admin.lang.vi admin.lang.zh-hans admin.lang.zh-hant
  const langName = (l: string) => t(`admin.lang.${l}`);
  const apply = (): void => {
    if (menu.value !== lang()) setLang(menu.value);
  };
  const menu = h(
    "select",
    {
      class: "select key fit",
      "aria-label": t("admin.me.language"),
      onchange: () => (btn.hidden = menu.value === lang()),
    },
    ...langs().map((l) => h("option", { value: l, lang: l, selected: l === lang() }, langName(l))),
  );
  menu.addEventListener("keydown", (e) => {
    if (e.key === "Enter") apply();
  });
  const btn = h("button", { class: "btn", type: "button", hidden: true, onclick: apply }, t("admin.me.language_apply"));
  return h("div", { class: "btn-row" }, menu, btn);
}
