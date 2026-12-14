/** Settings > General: the title, picture and time zone controls. */

import { h } from "./dom";
import { t } from "./i18n";
import { zoneField } from "./settings-zone";
import { type Ctx } from "./settings-general-ctx";
import { type ImageKey, type Key, MAX_PER_PAGE } from "./settings-general-text";
import type { ImageKind } from "./settings-image";

const KIND: Record<ImageKey, ImageKind> = { site_icon: "icon", site_logo: "logo", site_logo_dark: "logoDark", site_image: "image" };

/** The title, pictures, time zone and per-page fields' controls. */
export function sitePart(c: Ctx) {
  const { api, offline, canEdit, initial, img, icons, base, fields, field, setError } = c;
  // The icon sync's own message beside the site_icon field: replaced or cleared by the next
  // sync, never a validation error the owner is fixing there.
  let iconMsg: string | undefined;
  const iconBeside = (msg: string | undefined): void => {
    if (msg !== undefined) setError("site_icon", (iconMsg = msg));
    else if (iconMsg !== undefined && fields.site_icon.err.textContent === iconMsg) {
      setError("site_icon", undefined);
      iconMsg = undefined;
    }
  };

  const text = (key: Key, placeholder: string): HTMLInputElement =>
    h("input", { class: "input", type: "text", value: initial[key], placeholder, autocomplete: "off", maxlength: 200 });
  const area = (key: Key, placeholder: string): HTMLTextAreaElement => {
    const el = h("textarea", { class: "textarea", rows: 3, placeholder, maxlength: 500 });
    el.value = initial[key];
    return el;
  };
  // An address typed or picked: the rule is checked when the field settles (and again on Save), not at each key.
  // The previews' pictures start once the form has painted (below, with the usage line and the icons).
  let paint = (): void => undefined;
  const painted = new Promise<void>((r) => (paint = r));
  const image = (key: ImageKey, light?: HTMLInputElement): { input: HTMLInputElement; choose: HTMLButtonElement | undefined; below: HTMLElement } => {
    const input = h("input", { class: canEdit ? "input fill" : "input", type: "text", value: initial[key], placeholder: t("admin.settings.image_placeholder"), autocomplete: "off", spellcheck: false, maxlength: 2100 });
    input.addEventListener("change", () => setError(key, img.imageError(input.value)));
    return { input, choose: canEdit ? img.chooseButton(KIND[key], api, input, offline) : undefined, below: img.preview(KIND[key], input, painted, canEdit, light) };
  };
  const icon = image("site_icon");
  const logo = image("site_logo");
  const logoDark = image("site_logo_dark", logo.input);
  const social = image("site_image");
  const { tz, tzNote, fill } = zoneField(initial.site_timezone);
  const tzAnon = h("p", { class: "hint" }, t("admin.settings.timezone_anon_hint"));
  const showTzNote = (): void => {
    tzNote.hidden = c.anonOn() || c.anonUnknown || tz.value !== "" || base.site_timezone !== "";
    tzAnon.hidden = !c.anonOn();
    tz.disabled = !canEdit || c.anonOn() || c.anonUnknown;
  };
  tz.addEventListener("change", showTzNote);
  const per = h("input", { class: "input num-f", type: "number", inputmode: "numeric", min: 1, max: MAX_PER_PAGE, step: 1, value: initial.site_per_page, placeholder: "10" });
  return { icon, logo, logoDark, social, tz, tzNote, fill, showTzNote, tzAnon, per, text, area, paint, iconBeside };
}
