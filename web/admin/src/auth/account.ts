/**
 * The signed-in user's account: who they are, their passkeys (add, remove), API tokens (tokens.ts), and sign-out.
 * Its own chunk (with the sign-in screens it shares); the shell loads it on first use.
 * Every failure ends as one plain message in the form's alert region, never a raw code.
 */

import type { Api, Me } from "../api/client";
import { h } from "../dom";
import { langs, t } from "../i18n";
import { importLive } from "../import-live";
import { icon } from "../icons";
import { langSwitch } from "./lang-switch";
import { afterPaint, chunkFailed, closePop, empty, failed, loadingRows, openPop, toast } from "../ui";
import { type Passkey, addPasskey, listPasskeys, removePasskey, signOut, signOutOthers } from "./flows";
import { reauthForm } from "./reauth";
import { chars, field, message } from "./fields";
import { youSection } from "./profile";

const MAX_NAME = 64;

// --- sign-out ---

/**
 * Signs out, after asking when this browser holds drafts that sign-out deletes, or an import runs in this tab. A failure says
 * so and deletes nothing (flows.signOut clears drafts only after the server ended the session).
 */
export function signOutFlow(o: { anchor: HTMLElement; api: Api; me: Me }): void {
  const finish = async (): Promise<boolean> => {
    // Asked once, here: the page then goes without the browser asking again.
    const back = importLive()?.leave?.();
    const r = await signOut(o.api, o.me.id);
    if (r.ok) {
      // A full load: the sign-in page runs under its own CSP.
      location.assign("/admin/signin");
      return true;
    }
    back?.();
    toast(t("admin.account.err_signout"), 5000);
    return false;
  };
  void (async () => {
    // The draft store is a lazy chunk: offline or after a redeploy it may not load. Then the count is unknown, and signing out
    // would delete drafts nobody was asked about, so it stops here with the same message as a failed sign-out.
    let n: number;
    try {
      n = await import("../editor/drafts").then((m) => m.countDrafts(o.me.id));
    } catch (e) {
      console.error("admin: counting the drafts kept on this device failed", e);
      toast(t("admin.account.err_signout"), 5000);
      return;
    }
    const importing = !!importLive()?.leave;
    if (n === 0 && !importing) {
      await finish();
      return;
    }
    const cancel = h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel"));
    const label = (): string => (n ? t("admin.account.signout_delete") : t("admin.account.signout"));
    const go = h("button", { class: "btn danger", type: "button" }, label());
    go.addEventListener("click", () => {
      cancel.disabled = true;
      go.disabled = true;
      go.textContent = t("admin.account.signout_busy");
      void finish().then((done) => {
        if (done) return;
        cancel.disabled = false;
        go.disabled = false;
        go.textContent = label();
      });
    });
    openPop(
      o.anchor,
      h("div", { class: "confirm" }, importing ? h("p", { class: "confirm-text" }, t("admin.account.signout_import")) : null, n ? h("p", { class: "confirm-text" }, t("admin.account.signout_drafts", { count: n })) : null, h("div", { class: "btn-row end" }, cancel, go)),
      t("admin.account.signout"),
      // The account button sits in the shell's footer, with no row of its own to stand in for: it stays a popover.
      { inline: false },
    );
  })();
}

// --- other sessions ---

/**
 * The "Sessions" section: one button that ends every other session of this user, after a confirm. For an owner it also
 * forgets every known device (the server's `logout/others`), which the confirm says. The confirm takes the button's place
 * inside the section, not a popover: a popover opened upward over the Passkeys section on phones.
 */
function mountSessions(api: Api, owner: boolean): HTMLElement {
  const btn = h("button", { class: "btn", type: "button" }, t("admin.account.sessions_signout"));
  const row = h("div", { class: "btn-row" }, btn);
  let busy = false;
  btn.addEventListener("click", () => {
    const alert = h("div", { class: "auth-alert", role: "alert" });
    const cancel = h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel"));
    const go = h("button", { class: "btn danger", type: "button" }, t("admin.account.sessions_submit"));
    go.addEventListener("click", () => {
      if (busy) return;
      busy = true;
      alert.textContent = "";
      cancel.disabled = true;
      go.disabled = true;
      go.textContent = t("admin.account.sessions_busy");
      void signOutOthers(api).then((r) => {
        busy = false;
        cancel.disabled = false;
        go.disabled = false;
        go.textContent = t("admin.account.sessions_submit");
        if (!r.ok) {
          alert.textContent = message(r.error, false) ?? t("admin.auth.err_bad_response");
          return;
        }
        closePop();
        toast(r.value.ended > 0 ? t("admin.account.sessions_toast", { count: r.value.ended }) : t("admin.account.sessions_toast_none"));
      });
    });
    openPop(
      btn,
      h(
        "div",
        { class: "confirm" },
        h("div", { class: "confirm-q" }, h("strong", {}, t("admin.account.sessions_title")), h("p", { class: "hint" }, t("admin.account.sessions_confirm_hint")), owner ? h("p", { class: "hint" }, t("admin.account.sessions_owner_hint")) : null),
        alert,
        h("div", { class: "btn-row end" }, cancel, go),
      ),
      t("admin.account.sessions_title"),
    );
  });
  return h("section", { class: "sec", "aria-labelledby": "acct-sessions" }, h("h2", { id: "acct-sessions" }, t("admin.account.sessions")), h("p", { class: "hint" }, t("admin.account.sessions_hint")), row);
}

// --- the screen ---

/** A shared piece with its flush-left modifier (components.css). */
const flush = (el: HTMLElement, cls: string): HTMLElement => (el.classList.add(cls), el);

const dateOf = (ms: number): string => new Intl.DateTimeFormat(document.documentElement.lang, { dateStyle: "medium" }).format(ms);

/**
 * A section in a chunk of its own, out of the layout until `show()` (after the passkeys list above settles:
 * two loading rows collapsing into "no passkeys" would otherwise push it up, Lighthouse CLS 0.03).
 * The API tokens section's chunk is started beside this one by main.ts: inside this chunk it made the page's first
 * paint wait one more round trip (mobile Lighthouse 99).
 */
function lazySection(what: string, mount: () => Promise<HTMLElement>): { el: () => HTMLElement; show: () => void } {
  let shown = false;
  let el: HTMLElement = h("section", { class: "sec", hidden: true });
  const place = (next: HTMLElement): void => {
    next.hidden = !shown;
    el.replaceWith(next);
    el = next;
  };
  const load = (): void => {
    mount().then(
      (next) => place(next),
      (e: unknown) => place(h("section", { class: "sec" }, chunkFailed(what, e, () => (place(h("section", { class: "sec" }, loadingRows(2))), load()), () => !navigator.onLine))),
    );
  };
  load();
  return {
    el: () => el,
    show: () => {
      shown = true;
      // A section that has nothing to say (an older Worker) marks itself `data-off` and stays out.
      el.hidden = el.hasAttribute("data-off");
    },
  };
}

type AnonymityRead = () => Promise<boolean>;

/**
 * Anonymity mode (one read, any signed-in user may): passkeys carry no name or last-used time, so the add form asks for no
 * name. The read starts on the first call and every call gets that same answer; a failed read behaves as off.
 */
function anonymityRead(api: Api): AnonymityRead {
  let read: Promise<boolean> | undefined;
  function get(): Promise<boolean> {
    read ??= api.call<{ settings?: Record<string, unknown> }>("GET", "/api/v1/settings").then(
      (r) => r.ok && r.value.settings?.["anonymity"] === true,
      () => false,
    );
    return read;
  }
  return get;
}

/** Draws the account into `box` (the page's content area). */
export function mountAccount(box: HTMLElement, me: Me, api: Api): void {
  // Only the add form needs it, so it starts after the first paint: read at once, it held the page's largest paint back one round trip (mobile Lighthouse 99).
  const anonymity = anonymityRead(api);
  afterPaint(() => void anonymity());
  const list = h("div", {});
  const addBox = h("div", { class: "acct-add" });
  const addBtn = h("button", { class: "btn", type: "button", "aria-expanded": "false", onclick: () => openAdd() }, icon("plus"), t("admin.account.add"));

  async function load(): Promise<void> {
    list.replaceChildren(flush(loadingRows(2), "flush"));
    addBox.hidden = true;
    const r = await listPasskeys(api);
    // From here the passkeys list has its height: the tokens section below can show without moving.
    tokens.show();
    twoStep.show();
    if (!r.ok) {
      list.replaceChildren(failed(r.error, () => void load()));
      return;
    }
    addBox.hidden = false;
    list.replaceChildren(
      r.value.length
        ? h("div", { class: "pk-list" }, ...r.value.map(item))
        : flush(empty({ icon: "lock", title: t("admin.account.passkeys_empty"), hint: t("admin.account.passkeys_empty_hint") }), "start"),
    );
  }

  function item(p: Passkey): HTMLElement {
    const nameId = `pk-name-${p.id}`;
    // No name is the anonymity rule at work: the last use is then not known, not "never".
    const label = p.name === "" ? t("admin.account.pk_unnamed") : p.name;
    const last = p.last_used_at !== null ? t("admin.account.last_used", { date: dateOf(p.last_used_at) }) : p.name === "" ? "" : t("admin.account.never_used");
    const remove = h("button", { class: "btn danger", type: "button", "aria-describedby": nameId }, t("admin.account.remove"));
    remove.addEventListener("click", () => {
      const form = reauthForm({
        api,
        me,
        kind: "remove",
        id: "pk-remove",
        cls: "confirm reauth-pop",
        lead: [h("div", { class: "confirm-q" }, h("strong", {}, t("admin.account.remove_title", { name: label })), h("p", { class: "hint" }, t("admin.account.remove_hint")))],
        submit: t("admin.account.remove_submit"),
        busy: t("admin.account.remove_busy"),
        danger: true,
        run: (how) => removePasskey(api, p.id, how),
        done: () => {
          closePop(false);
          toast(t("admin.account.remove_toast"));
          void load().then(() => addBtn.focus());
        },
        cancel: () => closePop(),
      });
      openPop(remove, form, t("admin.account.remove"));
      form.querySelector<HTMLInputElement>("input")?.focus();
    });
    return h(
      "div",
      { class: "pk" },
      h(
        "div",
        { class: "pk-main" },
        h("span", { class: "pk-name", id: nameId }, label),
        h("span", { class: "pk-meta" }, h("span", {}, t("admin.account.added", { date: dateOf(p.created_at) })), ...(last ? [h("span", {}, last)] : [])),
      ),
      remove,
    );
  }

  function closeAdd(): void {
    addBox.replaceChildren(addBtn);
    addBtn.setAttribute("aria-expanded", "false");
    addBtn.focus();
  }

  function openAdd(): void {
    // A click before the deferred read landed waits for that same request: under anonymity mode the form must not ask for a name.
    addBtn.disabled = true;
    void anonymity().then((hide) => ((addBtn.disabled = false), drawAdd(hide)));
  }

  /** `hide`: anonymity mode. The server needs a non-empty name and the store drops it then: the fixed value is never shown. */
  function drawAdd(hide: boolean): void {
    const name = field({
      id: "pk-name",
      label: t("admin.account.add_name"),
      autocomplete: "off",
      hint: t("admin.account.add_name_hint"),
      value: t("admin.account.add_name_default"),
      compact: true,
    });
    const form = reauthForm({
      api,
      me,
      kind: "add",
      id: "pk-add",
      cls: "acct-panel",
      lead: hide ? [] : [name.el],
      submit: t("admin.account.add_submit"),
      busy: t("admin.account.add_busy"),
      validate: () => {
        if (hide) return undefined;
        const n = chars(name.input.value.trim());
        return n < 1 || n > MAX_NAME ? { text: t("admin.account.err_name"), at: name.input } : undefined;
      },
      run: (how) => addPasskey(api, hide ? "passkey" : name.input.value.trim(), how),
      done: () => {
        toast(t("admin.account.add_toast"));
        closeAdd();
        void load();
      },
      cancel: closeAdd,
    });
    addBtn.setAttribute("aria-expanded", "true");
    addBox.replaceChildren(form);
    // The first field has the focus: the name while off, the confirm's own field while on.
    if (hide) return form.querySelector<HTMLInputElement>("input")?.focus();
    name.input.focus();
    name.input.select();
  }

  addBox.append(addBtn);
  const tokens = lazySection("API tokens", () => import("./tokens").then((m) => m.mountTokens(me, api)));
  const twoStep = lazySection("Two-step sign-in", () => import("./two-step").then((m) => m.mountTwoStep(me, api)));
  box.replaceChildren(
    youSection(me, api),
    h(
      "section",
      { class: "sec", "aria-labelledby": "acct-pk" },
      h("h2", { id: "acct-pk" }, t("admin.account.passkeys")),
      list,
      addBox,
    ),
    twoStep.el(),
    mountSessions(api, me.role === "owner"),
    ...(langs().length > 1 ? [h("section", { class: "sec", "aria-labelledby": "acct-lang" }, h("h2", { id: "acct-lang" }, t("admin.account.language")), h("p", { class: "hint" }, t("admin.account.language_hint")), h("div", { class: "btn-row" }, langSwitch()))] : []),
    tokens.el(),
  );
  void load();
}
