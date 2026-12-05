/** The two small pieces the shell and the sign-in screens share: the segmented control and the version link (one chunk, not two). */
import { h } from "./dom";
import { t } from "./i18n";

export function seg<T extends string>(label: string, values: readonly T[], chosen: T, name: (v: T) => string, pick: (v: T) => void): HTMLElement {
  const buttons = values.map((v) =>
    h(
      "button",
      {
        type: "button",
        "aria-pressed": String(v === chosen),
        onclick: () => {
          for (const b of buttons) b.setAttribute("aria-pressed", String(b === buttons[values.indexOf(v)]));
          pick(v);
        },
      },
      name(v),
    ),
  );
  return h("div", { class: "seg", role: "group", "aria-label": label }, ...buttons);
}

/** The build's version ("v0.1.0", from Cargo.toml via scripts/admin-build); tests build without the define. */
const version = typeof APP_VERSION === "string" ? APP_VERSION : "dev";

/** The version under the logo, a link to the project: the sidebar and the sign-in screens show the same one. */
export function versionLink(): HTMLElement {
  return h("a", { class: "ver", href: "https://github.com/joiha-steven/plumblog", target: "_blank", rel: "noopener", "aria-label": t("admin.nav.version", { version }) }, version);
}
