// One row of Settings > People and the menu behind its "..." button. Drawing only: the API calls stay in users.ts.
import type { User } from "./api/model.gen";
import { h } from "./dom";
import { t } from "./i18n";
import { icon } from "./icons";
import { closePop } from "./ui";

export type Role = "owner" | "writer";
export const ROLES: readonly Role[] = ["writer", "owner"];

export const dateOf = (ms: number): string => new Intl.DateTimeFormat(document.documentElement.lang, { dateStyle: "medium" }).format(ms);

export function roleName(r: string): string {
  return r === "owner" ? t("admin.users.role_owner") : t("admin.users.role_writer");
}

/** A compact row: name, login, role (and Disabled) badges, one actions button. Your own row has no controls. */
export function personRow(u: User, self: boolean, openMenu: (button: HTMLElement) => void): HTMLElement {
  const nameId = `usr-name-${u.id}`;
  const disabled = u.disabled_at !== null;
  const badges = self
    ? h("span", { class: "usr-self-role" }, t("admin.users.role_you", { role: roleName(u.role) }))
    : h("span", { class: "usr-badges" }, h("span", { class: "usr-tag" }, roleName(u.role)), disabled ? h("span", { class: "usr-tag usr-off" }, t("admin.users.state_disabled")) : null);
  return h(
    "div",
    { class: "usr", "data-id": String(u.id) },
    h(
      "div",
      { class: "pk-main" },
      h("span", { class: "pk-name", id: nameId }, u.display_name),
      h("span", { class: "pk-meta" }, h("span", { class: "usr-login" }, u.login), h("span", {}, t("admin.users.joined", { date: dateOf(u.created_at) }))),
      badges,
      self ? h("span", { class: "hint usr-self" }, t("admin.users.self_hint")) : null,
    ),
    self ? null : h("button", { class: "ib usr-act", type: "button", "data-act": "more", "aria-haspopup": "menu", "aria-expanded": "false", "aria-label": t("admin.users.actions_for", { name: u.display_name }), onclick: (e: Event) => openMenu(e.currentTarget as HTMLElement) }, icon("more")),
  );
}

export interface MenuActions {
  /** Save the chosen role; the menu has closed when this runs. */
  role: (to: Role) => void;
  toggle: () => void;
  remove: () => void;
}

/** The menu: Change role, Disable/Enable, then Delete apart and in the danger colour. Change role swaps the menu for a role picker with Save. */
export function personMenu(u: User, a: MenuActions): HTMLElement {
  const box = h("div", { class: "usr-menu", role: "menu" });
  const item = (cls: string, text: string, run: () => void): HTMLElement => h("button", { class: `menu-item ${cls}`, type: "button", role: "menuitem", onclick: run }, text);
  const picker = (): void => {
    const select = h("select", { class: "select key usr-pick", "aria-label": t("admin.users.role_of", { name: u.display_name }) }, ...ROLES.map((r) => h("option", { value: r, selected: r === u.role }, roleName(r))));
    select.value = u.role;
    const save = h("button", { class: "btn primary", type: "button", onclick: () => {
      const to = select.value as Role;
      // Nothing to send: the menu closes as Cancel does, focus back on its button.
      closePop(to === u.role);
      if (to !== u.role) a.role(to);
    } }, t("admin.users.role_save"));
    box.removeAttribute("role");
    box.replaceChildren(select, h("div", { class: "btn-row end usr-pick-act" }, h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel")), save));
    select.focus();
  };
  box.append(
    item("", t("admin.users.change_role"), picker),
    item("", u.disabled_at === null ? t("admin.users.disable") : t("admin.users.enable"), () => a.toggle()),
    h("div", { class: "menu-sep", role: "separator" }),
    item("usr-del", t("admin.users.delete"), () => a.remove()),
  );
  // Arrow keys move through the items (Tab does too).
  box.addEventListener("keydown", (e) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    const all = [...box.querySelectorAll<HTMLElement>(".menu-item")];
    const at = all.indexOf(document.activeElement as HTMLElement);
    if (at < 0) return;
    e.preventDefault();
    all[(at + (e.key === "ArrowDown" ? 1 : all.length - 1)) % all.length]?.focus();
  });
  return box;
}
