/**
 * General's time zone field. No stored zone means UTC for readers, so a note says that and offers
 * this browser's zone in one click (never set for them).
 */

import { h } from "./dom";
import { lang, t } from "./i18n";
import { browserZone, zoneCity, zoneNice } from "./zone-clock";

type Alias = (() => Promise<string | undefined>) | undefined;

/**
 * The Worker's list of zones comes after the first paint (`fill`): read before it, it was a seventh
 * request beside the chunks and kept mobile Lighthouse at 99, and naming ~400 zones builds one Intl
 * formatter each. Until then the field holds only the stored zone and the note's button keeps its
 * room unseen, so nothing moves when it shows.
 */
export function zoneField(stored: string): { tz: HTMLSelectElement; tzNote: HTMLElement; fill: (names: readonly string[], alias: Alias) => void } {
  // As people read a zone ("Ho Chi Minh (UTC+7)", the way the schedule picker names it), the IANA name after it.
  const label = (n: string, now: number): string => `${zoneNice(n, now)} \u00b7 ${n}`;
  const item = (n: string, now: number): HTMLOptionElement => h("option", { value: n, selected: n === stored }, label(n, now));
  const unset = (): HTMLOptionElement => h("option", { value: "", selected: stored === "" }, t("admin.settings.timezone_unset"));
  const tz = h("select", { class: "select" }, unset(), ...(stored ? [item(stored, Date.now())] : []));
  tz.value = stored;
  const mine = browserZone();
  let here: string | undefined;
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
  // The note names this device's zone (an alias such as "Saigon" included) and is written once,
  // before the paint: rewritten after it, a longer name could wrap and move the form (CLS).
  // Only the button, whose room is kept unseen, learns the Worker's name for the zone.
  text.textContent = t("admin.settings.timezone_unset_note", { zone: zoneNice(mine) });
  use.textContent = t("admin.settings.timezone_use", { zone: zoneNice(mine) });
  use.style.visibility = "hidden";
  const show = (zone: string): void => {
    here = zone;
    use.textContent = t("admin.settings.timezone_use", { zone: zoneNice(zone) });
    use.style.visibility = "";
  };
  // A zone the Worker cannot name: nothing to offer (rare; the button's room goes).
  const none = (): void => use.remove();
  const fill = (names: readonly string[], alias: Alias): void => {
    // Only the Worker's own list is offered, plus a stored name that is not in it.
    const all = [...new Set([...names, ...(stored ? [stored] : [])])];
    const now = Date.now();
    const sorted = all.map((n) => ({ n, key: zoneCity(n) })).sort((a, b) => a.key.localeCompare(b.key, lang()) || a.n.localeCompare(b.n));
    const keep = tz.value;
    tz.replaceChildren(unset(), ...sorted.map((o) => item(o.n, now)));
    tz.value = keep;
    if (names.includes(mine)) return show(mine);
    // An alias ("Asia/Saigon") needs the Worker to name its zone; the button keeps its room meanwhile.
    if (!alias || names.length === 0) return none();
    void alias().then((zone) => (zone && names.includes(zone) ? show(zone) : none()));
  };
  return { tz, tzNote, fill };
}
