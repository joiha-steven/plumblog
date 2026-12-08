/** The admin language switch: the account page and the sign-in screens (the shell's bundle has no use for it). */
import { lang, langs, setLang, t } from "../i18n";
import { seg } from "../seg";

/** One key per language the admin speaks; picking one sets the cookie and reloads. */
export function langSwitch(): HTMLElement {
  // i18n: admin.lang.en admin.lang.es admin.lang.ja admin.lang.ko admin.lang.vi admin.lang.zh-hans admin.lang.zh-hant
  const langName = (l: string) => t(`admin.lang.${l}`);
  return seg(t("admin.me.language"), langs(), lang(), langName, (l) => l !== lang() && setLang(l));
}
