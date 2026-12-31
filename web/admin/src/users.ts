/**
 * Settings > People: who can sign in, their roles, and the invitations that bring more people in.
 * Over `/api/v1/users` and `/api/v1/invites` (crates/worker/src/api/v1/users.rs), session only.
 * Its own chunk, loaded by settings.ts. Whatever changes who has an account, or its access, asks
 * for the password or a passkey first (users-confirm.ts, users-invite.ts); revoking an invitation
 * does not. The invite code comes back once, in the create answer; it lives in this module's DOM
 * until the owner is done with it or leaves, and nowhere else.
 */

import type { Api, ApiError, Me, Result } from "./api/client";
import type { Invite, InviteCreated, InviteList, User, UserPage } from "./api/model.gen";
import { type Reauth, withProof } from "./auth/flows";
import { h } from "./dom";
import { getOnce } from "./early";
import { t } from "./i18n";
import { icon } from "./icons";
import { confirmPerson, explainPeople, type What } from "./users-confirm";
import { inviteForm, inviteLink } from "./users-invite";
import { dateOf, personMenu, personRow as drawPerson, roleName, type Role } from "./users-row";
import { closePop, empty, failed, loadingRows, openPop, toast } from "./ui";

export interface UsersOptions {
  /** The signed-in user: the "you" mark, and whose password or passkey confirms a change. */
  me: Me;
  /** Read at each use: a page that goes offline keeps its list but cannot change anything. */
  offline: () => boolean;
  /** The page header: "Invite someone" sits there, where every screen keeps its main create action. */
  head: HTMLElement;
}

/** The one plain message for a refused or failed call; `what` picks the wording a conflict needs. */
const explain = (e: ApiError, what: What): string => explainPeople(e, what) ?? t("admin.users.err_other", { code: e.code });

export function mountUsers(box: HTMLElement, api: Api, o: UsersOptions): void {
  let people: User[] = [];
  let cursor: string | null = null;
  let busy = false;

  const note = h("p", { class: "hint", hidden: true }, t("admin.users.offline"));
  const alert = h("div", { class: "auth-alert", role: "alert", tabindex: "-1" });
  const list = h("div", {});
  const tail = h("div", { class: "btn-row usr-tail" });
  const invList = h("div", {});
  const linkBox = h("div", { class: "usr-link" });
  const addBox = h("div", { class: "usr-add" });
  const heading = h("h2", { id: "usr-h", tabindex: "-1" }, t("admin.users.title"));
  // The label folds away on phones like "New post"'s, so the name is on the button too.
  const addBtn = h("button", { class: "btn primary", type: "button", "aria-expanded": "false", "aria-label": t("admin.users.inv_add"), onclick: () => openAdd() }, icon("plus"), h("span", {}, t("admin.users.inv_add")));

  /** Everything that writes follows `busy` and the network; one place, so a new button cannot forget. */
  function sync(): void {
    const off = o.offline();
    note.hidden = !off;
    for (const b of box.querySelectorAll<HTMLButtonElement | HTMLSelectElement>(".usr select, .usr [data-act], .inv [data-act], .usr-add button[type=submit], .usr-more")) b.disabled = off || busy || b.hasAttribute("data-self");
    addBtn.disabled = off || busy;
  }

  function fail(e: ApiError, what: What): void {
    alert.textContent = explain(e, what);
    alert.focus();
    // Gone elsewhere: the message says the list is refreshed, so refresh it.
    if (e.status === 404) void (what === "invite" ? loadInvites() : loadUsers());
  }

  // --- people ---

  async function loadUsers(): Promise<void> {
    list.replaceChildren(loadingRows(3));
    tail.replaceChildren();
    const r = await getOnce<UserPage>(api, "/api/v1/users").catch((e: unknown): Result<UserPage> => {
      console.error("admin users: the people list threw", e);
      return { ok: false, error: { code: "network", status: 0 } };
    });
    if (!r.ok) {
      list.replaceChildren(failed(r.error, () => void loadUsers()));
      return;
    }
    people = r.value.users;
    cursor = r.value.next_cursor;
    drawUsers();
  }

  async function loadMore(): Promise<void> {
    if (cursor === null || busy) return;
    busy = true;
    const more = tail.querySelector("button");
    if (more) more.textContent = t("admin.users.loading_more");
    sync();
    const r = await api.call<UserPage>("GET", `/api/v1/users?cursor=${encodeURIComponent(cursor)}`);
    busy = false;
    if (!r.ok) {
      fail(r.error, "user");
      drawTail();
      return;
    }
    const seen = new Set(people.map((u) => u.id));
    const fresh = r.value.users.filter((u) => !seen.has(u.id));
    people = [...people, ...fresh];
    cursor = r.value.next_cursor;
    // Added below, never redrawn: a question open under a row keeps what was typed.
    if (fresh.length) list.querySelector(":scope > .empty")?.remove();
    list.querySelector(":scope > .pk-list")?.append(...fresh.map(personRow));
    drawTail();
  }

  function drawUsers(): void {
    // Only the signed-in owner: the rows are not enough, say what to do next.
    const alone = people.every((u) => u.id === o.me.id);
    list.replaceChildren(h("div", { class: "pk-list" }, ...people.map(personRow)), ...(alone ? [empty({ icon: "user", title: t("admin.users.empty"), hint: t("admin.users.empty_hint") })] : []));
    drawTail();
  }

  function drawTail(): void {
    tail.replaceChildren(cursor === null ? "" : h("button", { class: "btn usr-more", type: "button", onclick: () => void loadMore() }, t("admin.users.more")));
    sync();
  }

  function replaceUser(u: User): void {
    people = people.map((p) => (p.id === u.id ? u : p));
  }

  /** Redraws one row and puts focus back on the control used, so a keyboard user keeps their place. */
  function redraw(u: User, focus: string): void {
    const old = list.querySelector(`.usr[data-id="${u.id}"]`);
    const fresh = personRow(u);
    old?.replaceWith(fresh);
    sync();
    fresh.querySelector<HTMLElement>(focus)?.focus();
  }

  function personRow(u: User): HTMLElement {
    return drawPerson(u, u.id === o.me.id, (button) => openMenu(u, button));
  }

  /** Your own row has no button (demoting, disabling or deleting yourself locks you out; another owner does it). */
  function openMenu(u: User, button: HTMLElement): void {
    const name = u.display_name;
    const menu = personMenu(u, {
      role: (to) => ask(button, { title: t("admin.users.role_title", { name, role: roleName(to) }), hint: t("admin.users.help_inv_role"), submit: t("admin.users.change_role"), busy: t("admin.users.role_busy") }, (how) => changeRole(u, to, how), (now) => roleChanged(u, to, now)),
      toggle: () =>
        u.disabled_at === null
          ? ask(button, { title: t("admin.users.disable_title", { name }), hint: t("admin.users.disable_hint"), submit: t("admin.users.disable_submit"), busy: t("admin.users.disable_busy"), danger: true }, (how) => setDisabled(u, true, how), (now) => toggled(u, true, now))
          : ask(button, { title: t("admin.users.enable_title", { name }), hint: t("admin.users.enable_hint"), submit: t("admin.users.enable_submit"), busy: t("admin.users.enable_busy") }, (how) => setDisabled(u, false, how), (now) => toggled(u, false, now)),
      remove: () => ask(button, { title: t("admin.users.delete_title", { name }), hint: t("admin.users.delete_hint"), submit: t("admin.users.delete_submit"), busy: t("admin.users.delete_busy"), danger: true }, (how) => withProof<undefined>(api, "DELETE", `/api/v1/users/${u.id}`, {}, how), () => removed(u)),
    });
    openPop(button, menu, t("admin.users.actions_for", { name }), { below: true });
  }

  /** Locks (true) or frees every control that writes, around one change. */
  function waiting(on: boolean): void {
    busy = on;
    if (on) alert.textContent = "";
    sync();
  }

  function ask<T>(at: HTMLElement, words: { title: string; hint: string; submit: string; busy: string; danger?: boolean }, call: (how: Reauth) => Promise<Result<T>>, ended: (value: T) => void): void {
    alert.textContent = "";
    confirmPerson<T>({ api, me: o.me, offline: o.offline, at, ...words, call, waiting, ended, gone: (e) => fail(e, "user") });
  }

  /** Runs one change with the page locked; returns the error, or undefined on success. */
  async function guarded<T>(run: () => Promise<Result<T>>): Promise<Result<T>> {
    busy = true;
    alert.textContent = "";
    sync();
    const r = await run();
    busy = false;
    return r;
  }

  // Both answer 204 with no body when nothing was left to change (sent again after a lost answer).
  const changeRole = (u: User, to: Role, how: Reauth): Promise<Result<User | undefined>> => withProof(api, "PUT", `/api/v1/users/${u.id}/role`, { role: to }, how);
  const setDisabled = (u: User, off: boolean, how: Reauth): Promise<Result<User | undefined>> => withProof(api, "PUT", `/api/v1/users/${u.id}/disabled`, { disabled: off }, how);

  function roleChanged(u: User, to: Role, now: User | undefined): void {
    const fresh = now ?? { ...u, role: to };
    replaceUser(fresh);
    redraw(fresh, "[data-act=more]");
    toast(t("admin.users.role_toast", { name: u.display_name, role: roleName(to) }));
    // The server drops an owner's unused invites when they stop being one.
    if (u.role === "owner" && to !== "owner") void loadInvites();
  }

  function toggled(u: User, off: boolean, now: User | undefined): void {
    const fresh = now ?? { ...u, disabled_at: off ? Date.now() : null };
    replaceUser(fresh);
    redraw(fresh, "[data-act=more]");
    const vars = { name: u.display_name };
    toast(off ? t("admin.users.disable_toast", vars) : t("admin.users.enable_toast", vars));
  }

  function removed(u: User): void {
    people = people.filter((p) => p.id !== u.id);
    drawUsers();
    toast(t("admin.users.delete_toast", { name: u.display_name }));
    heading.focus();
  }

  /**
   * A plain confirm next to `anchor` (no proof asked: revoking only takes access away). `run` answers an error to show on the page (the popover
   * closes either way), or undefined when it worked.
   */
  function askThen(anchor: HTMLElement, q: { title: string; hint: string; submit: string; busy: string }, run: () => Promise<ApiError | undefined>, what: What): void {
    const cancel = h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel"));
    const go = h("button", { class: "btn danger", type: "button" }, q.submit);
    go.addEventListener("click", () => {
      if (busy) return;
      cancel.disabled = true;
      go.disabled = true;
      go.textContent = q.busy;
      void run().then((e) => {
        closePop(false);
        if (e) fail(e, what);
      }).catch((e: unknown) => {
        console.error("admin users: the confirmed action failed", e);
        closePop(false);
        fail({ code: "network", status: 0 }, what);
      });
    });
    openPop(anchor, h("div", { class: "confirm" }, h("div", { class: "confirm-q" }, h("strong", {}, q.title), h("p", { class: "hint" }, q.hint)), h("div", { class: "btn-row end" }, cancel, go)), q.title);
  }

  // --- invitations ---

  async function loadInvites(): Promise<void> {
    invList.replaceChildren(loadingRows(2));
    const r = await getOnce<InviteList>(api, "/api/v1/invites");
    if (!r.ok) {
      invList.replaceChildren(failed(r.error, () => void loadInvites()));
      return;
    }
    const all = [...r.value.invites].sort((a, b) => b.id - a.id);
    invList.replaceChildren(
      all.length ? h("div", { class: "pk-list" }, ...all.map(inviteRow)) : empty({ icon: "link", title: t("admin.users.inv_empty"), hint: t("admin.users.inv_empty_hint") }),
    );
    sync();
  }

  function inviteRow(i: Invite): HTMLElement {
    const nameId = `inv-name-${i.id}`;
    const expired = i.expires_at <= Date.now();
    const revoke = h("button", { class: "btn danger", type: "button", "data-act": "revoke", "aria-describedby": nameId }, t("admin.users.inv_revoke"));
    revoke.addEventListener("click", () =>
      askThen(
        revoke,
        { title: t("admin.users.inv_revoke_title"), hint: t("admin.users.inv_revoke_hint"), submit: t("admin.users.inv_revoke_submit"), busy: t("admin.users.inv_revoke_busy") },
        async () => {
          const r = await guarded(() => api.call<undefined>("DELETE", `/api/v1/invites/${i.id}`));
          if (!r.ok) {
            sync();
            return r.error;
          }
          toast(t("admin.users.inv_revoke_toast"));
          await loadInvites();
          addBtn.focus();
          return undefined;
        },
        "invite",
      ),
    );
    return h(
      "div",
      { class: "inv", "data-id": String(i.id) },
      h(
        "div",
        { class: "pk-main" },
        h("span", { class: "pk-name", id: nameId }, t("admin.users.inv_invite_for", { role: roleName(i.role) }), expired ? h("span", { class: "usr-tag" }, t("admin.users.inv_expired_chip")) : null),
        h("span", { class: "pk-meta" }, h("span", {}, t("admin.users.inv_created", { date: dateOf(i.created_at) })), h("span", {}, expired ? t("admin.users.inv_expired", { date: dateOf(i.expires_at) }) : t("admin.users.inv_expires", { date: dateOf(i.expires_at) }))),
      ),
      revoke,
    );
  }

  function closeAdd(): void {
    addBox.replaceChildren();
    addBtn.setAttribute("aria-expanded", "false");
    addBtn.focus();
    sync();
  }

  function openAdd(): void {
    // Already open: the header button takes you back to it.
    if (addBox.firstElementChild) return addBox.querySelector<HTMLElement>(".seg button")?.focus();
    linkBox.replaceChildren();
    const made = (invite: InviteCreated): void => {
      closeAdd();
      void loadInvites().then(() => showLink(invite));
    };
    const form = inviteForm({ api, me: o.me, offline: o.offline, waiting, made, cancel: closeAdd });
    addBtn.setAttribute("aria-expanded", "true");
    addBox.replaceChildren(form);
    sync();
    form.querySelector<HTMLElement>(".seg button")?.focus();
  }

  function showLink(made: InviteCreated): void {
    linkBox.replaceChildren(inviteLink(made, () => (linkBox.replaceChildren(), addBtn.focus())));
    const input = linkBox.querySelector("input");
    input?.focus();
    input?.select();
  }

  o.head.append(addBtn);
  // The invite form and the link it makes open under the heading, next to the button that asked.
  const peopleSection = h("section", { class: "sec cols", "aria-labelledby": "usr-h" }, heading, h("p", { class: "hint" }, t("admin.users.intro")), note, alert, addBox, linkBox, list, tail);
  const inviteSection = h("section", { class: "sec cols", "aria-labelledby": "inv-h" }, h("h2", { id: "inv-h" }, t("admin.users.inv_title")), h("p", { class: "hint" }, t("admin.users.inv_intro")), invList);
  box.replaceChildren(peopleSection);

  // The shell leaves this screen alone on a network change (ui.ts, followNetwork): what is typed or
  // shown once stays, and a list that could not load is asked for again. Gone from the page: stop.
  const onNetwork = (): void => {
    if (!box.isConnected) {
      removeEventListener("online", onNetwork);
      removeEventListener("offline", onNetwork);
      return;
    }
    sync();
    if (o.offline()) return;
    // Its own child only: a question open in the list has an alert too.
    if (list.querySelector(":scope > [role=alert]")) void loadUsers();
    if (invList.querySelector(":scope > [role=alert]")) void loadInvites();
  };
  addEventListener("online", onNetwork);
  addEventListener("offline", onNetwork);

  // The invitations join once the list has settled: shown beside a list still loading, they would
  // jump down when it fills in (a layout shift, measured by Lighthouse).
  void loadUsers().then(() => {
    box.append(inviteSection);
    sync();
    void loadInvites();
  });
}
