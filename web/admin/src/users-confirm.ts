// The "confirm it's you" question behind each change to a person's access in Settings > People:
// role, disable, enable, delete. It stays open on a refusal, so nothing chosen is lost.

import { type Api, type ApiError, type Me, type Result, fail } from "./api/client";
import { reauthForm } from "./auth/reauth";
import { type Reauth } from "./auth/flows";
import { h } from "./dom";
import { t } from "./i18n";
import { closePop, limitText, openPop } from "./ui";

export type What = "user" | "invite" | "create";

/** What People says in its own words about a refused or failed call; undefined leaves it to the shared wording. */
export function explainPeople(e: ApiError, what: What): string | undefined {
  if (e.code === "user.last_owner") return t("admin.users.err_last_owner");
  if (e.code === "network") return t("admin.users.err_network");
  if (e.code === "auth.forbidden") return t("admin.users.err_forbidden");
  if (e.status === 404) return what === "invite" ? t("admin.users.inv_err_gone") : t("admin.users.err_gone");
  if (e.code === "store.conflict" && what === "user") return t("admin.users.err_has_posts");
  return limitText(e);
}

export interface PersonAsk<T> {
  api: Api;
  me: Me;
  offline: () => boolean;
  /** The row's actions button: the question opens beside it. */
  at: HTMLElement;
  title: string;
  hint: string;
  submit: string;
  busy: string;
  danger?: boolean;
  /** `withProof`, which answers every failure and never throws. */
  call: (how: Reauth) => Promise<Result<T>>;
  /** Everything else on the page waits (true) or is free again (false). */
  waiting: (on: boolean) => void;
  ended: (value: T) => void;
  /** The person was removed elsewhere: the question has closed, the list is out of date. */
  gone: (e: ApiError) => void;
}

export function confirmPerson<T>(o: PersonAsk<T>): void {
  let answer: { value: T } | undefined;
  const form = reauthForm({
    api: o.api,
    me: o.me,
    kind: "token",
    id: "usr-ask",
    cls: "confirm reauth-pop",
    lead: [h("div", { class: "confirm-q" }, h("strong", {}, o.title), h("p", { class: "hint" }, o.hint))],
    submit: o.submit,
    busy: o.busy,
    danger: o.danger === true,
    explain: (e) => explainPeople(e, "user"),
    run: async (how) => {
      if (o.offline()) return fail("network", 0);
      o.waiting(true);
      const r = await o.call(how);
      o.waiting(false);
      if (r.ok) answer = { value: r.value };
      else if (r.error.status === 404) {
        closePop(false);
        o.gone(r.error);
      }
      return r;
    },
    done: () => {
      closePop(false);
      if (answer) o.ended(answer.value);
    },
    cancel: () => closePop(),
  });
  openPop(o.at, form, o.title);
}
