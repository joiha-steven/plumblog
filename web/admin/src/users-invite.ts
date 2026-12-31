// The invitation form of Settings > People and the link it makes, shown once.

import { type Api, type Me, fail } from "./api/client";
import type { InviteCreated } from "./api/model.gen";
import { withProof } from "./auth/flows";
import { reauthForm } from "./auth/reauth";
import { h } from "./dom";
import { helpPair, labelRow } from "./help";
import { t } from "./i18n";
import { seg } from "./seg";
import { explainPeople } from "./users-confirm";
import { roleName, ROLES, type Role } from "./users-row";

const DAY = 86_400_000;
/** The server refuses an invite more than 30 days ahead by its own clock; a minute of slack covers a fast local clock. */
const CLOCK_SLACK = 60_000;
const EXPIRIES = ["1", "7", "30"] as const;
type Expiry = (typeof EXPIRIES)[number];

function expiryName(e: Expiry): string {
  return e === "1" ? t("admin.users.inv_exp_1") : e === "7" ? t("admin.users.inv_exp_7") : t("admin.users.inv_exp_30");
}

export interface InviteOptions {
  api: Api;
  me: Me;
  offline: () => boolean;
  /** Everything else on the page waits (true) or is free again (false). */
  waiting: (on: boolean) => void;
  made: (invite: InviteCreated) => void;
  cancel: () => void;
}

/** Role, expiry and the proof in one form: a refusal keeps all that was chosen. */
export function inviteForm(o: InviteOptions): HTMLFormElement {
  let role: Role = "writer";
  let expiry: Expiry = "7";
  const warn = h("p", { class: "hint inv-warn", id: "inv-warn", role: "status" }, t("admin.users.inv_owner_warning"));
  warn.hidden = true;
  const roles = seg(t("admin.users.inv_role"), ROLES, role, roleName, (v) => {
    role = v;
    warn.hidden = v !== "owner";
  });
  const select = h("select", { class: "select", id: "inv-exp", "aria-describedby": "inv-exp-help" }, ...EXPIRIES.map((e) => h("option", { value: e, selected: e === expiry }, expiryName(e))));
  select.value = expiry;
  select.addEventListener("change", () => (expiry = select.value as Expiry));
  roles.setAttribute("aria-describedby", "inv-role-help");
  const roleHelp = helpPair("inv-role", t("admin.users.inv_role"), { text: t("admin.users.help_inv_role") });
  const expHelp = helpPair("inv-exp", t("admin.users.inv_expiry"), { text: t("admin.users.help_inv_expiry") });
  let made: InviteCreated | undefined;
  return reauthForm({
    api: o.api,
    me: o.me,
    kind: "token",
    id: "inv-ask",
    cls: "acct-panel cols",
    // Role and expiry pair on wide screens (docs/design.md, "Admin settings layout").
    lead: [
      h("div", { class: "field half" }, labelRow(h("div", { class: "label" }, t("admin.users.inv_role")), roleHelp.btn), roles, warn, roleHelp.panel),
      h("div", { class: "field half" }, labelRow(h("label", { for: "inv-exp" }, t("admin.users.inv_expiry")), expHelp.btn), select, expHelp.panel),
    ],
    submit: t("admin.users.inv_submit"),
    busy: t("admin.users.inv_busy"),
    explain: (e) => explainPeople(e, "create"),
    // The form frees its own buttons after a request; offline they stay off.
    settled: () => o.waiting(false),
    run: async (how) => {
      if (o.offline()) return fail("network", 0);
      o.waiting(true);
      const r = await withProof<InviteCreated>(o.api, "POST", "/api/v1/invites", { role, expires_at: Date.now() + Number(expiry) * DAY - CLOCK_SLACK }, how);
      if (r.ok) made = r.value;
      return r;
    },
    done: () => {
      if (made) o.made(made);
    },
    cancel: o.cancel,
  });
}

/** The panel with the link to send; `done` takes it away for good. */
export function inviteLink(made: InviteCreated, done: () => void): HTMLElement {
  const url = `${location.origin}/admin/invite?code=${encodeURIComponent(made.code)}`;
  const status = h("p", { class: "hint", role: "status" });
  const input = h("input", { class: "input mono", type: "text", readonly: true, "aria-labelledby": "inv-link-h", value: url });
  input.value = url;
  const copy = h("button", { class: "btn", type: "button" }, t("admin.users.copy"));
  copy.addEventListener("click", () => {
    void (async () => {
      try {
        await navigator.clipboard.writeText(url);
        status.textContent = t("admin.users.copied");
      } catch (e) {
        console.error("admin users: the clipboard refused the invitation link", e);
        status.textContent = t("admin.users.copy_failed");
        input.focus();
        input.select();
      }
    })();
  });
  return h(
    "div",
    { class: "acct-panel", role: "group", "aria-labelledby": "inv-link-h" },
    h("strong", { id: "inv-link-h" }, t("admin.users.link_title", { role: roleName(made.role) })),
    h("p", { class: "hint" }, t("admin.users.link_once")),
    h("div", { class: "copyrow" }, input, copy),
    status,
    h("div", { class: "btn-row end" }, h("button", { class: "btn primary", type: "button", onclick: done }, t("admin.users.done"))),
  );
}
