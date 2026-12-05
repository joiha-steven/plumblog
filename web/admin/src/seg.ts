/** The segmented control the account menu and the sign-in screens share. */
import { h } from "./dom";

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
