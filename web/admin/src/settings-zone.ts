/**
 * General's time zone field. No stored zone means UTC for readers, so a note says that and offers
 * this browser's zone in one click (never set for them).
 */

import { h } from "./dom";
import { lang, t } from "./i18n";
import { browserZone, zoneCity, zoneNice } from "./zone-clock";

export function zoneField(stored: string, names: readonly string[], aliasPending: boolean): { tz: HTMLSelectElement; tzNote: HTMLElement; offer: (here: string | undefined) => void } {
  // Only the Worker's own list is offered, plus a stored name that is not in it.
  const all = [...new Set([...names, ...(stored ? [stored] : [])])];
  // As people read a zone ("Ho Chi Minh (UTC+7)", the way the schedule picker names it), the IANA name after it.
  const now = Date.now();
  const options = all.map((n) => ({ n, label: `${zoneNice(n, now)} \u00b7 ${n}`, key: zoneCity(n) })).sort((a, b) => a.key.localeCompare(b.key, lang()) || a.n.localeCompare(b.n));
  const tz = h(
    "select",
    { class: "select" },
    h("option", { value: "", selected: stored === "" }, t("admin.settings.timezone_unset")),
    ...options.map((o) => h("option", { value: o.n, selected: o.n === stored }, o.label)),
  );
  tz.value = stored;
  const mine = browserZone();
  let here = names.includes(mine) ? mine : undefined;
  const text = h("p", { class: "hint" });
  const use = h("button", { class: "btn", type: "button" });
  use.addEventListener("click", () => {
    if (!here) return;
    tz.value = here;
    tz.dispatchEvent(new Event("change"));
    tz.focus();
  });
  // Stacked: the text across the whole field and the button under it, never squeezed beside it.
  const tzNote = h("div", { class: "tzhint" }, text, use);
  const say = (): void => {
    text.textContent = t("admin.settings.timezone_unset_note", { zone: here ? zoneNice(here) : zoneCity(mine) });
    use.textContent = t("admin.settings.timezone_use", { zone: zoneNice(here ?? mine) });
  };
  say();
  // While an alias ("Asia/Saigon") is still being named, the button keeps its room unseen, so nothing moves.
  if (!here && aliasPending) use.style.visibility = "hidden";
  else if (!here) use.remove();
  const offer = (zone: string | undefined): void => {
    if (!zone || !names.includes(zone)) return use.remove();
    here = zone;
    say();
    use.style.visibility = "";
  };
  return { tz, tzNote, offer };
}
