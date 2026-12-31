/**
 * Settings > General: the question before anonymity mode goes on. It deletes for good, so the server asks for the
 * password or a passkey, as adding a passkey does. Its own chunk, loaded when the switch is flipped.
 */

import { type Api, type ApiError, type Me, type Result, fail } from "./api/client";
import { withProof } from "./auth/flows";
import { reauthForm } from "./auth/reauth";
import { h } from "./dom";
import { t } from "./i18n";

export interface AnonProof {
  me: Me;
  offline: () => boolean;
  title: string;
  text: string;
  submit: string;
  /** The proof is being made or checked (true), or not any more (false). */
  waiting: (on: boolean) => void;
  /** The server answered, or its answer was lost: the caller finds out what is stored. */
  ended: (r: Result<undefined>) => void;
  cancel: () => void;
}

/** True when the switch may be saved although the call failed: the server saves it before it clears the old data. */
const maySaved = (e: ApiError): boolean => (e.status === 0 ? e.code !== "cancelled" && e.code !== "unsupported" : e.status >= 500 && e.code !== "settings.origin_missing");

/** The form: a refused or dismissed proof is said in it and it stays open; the switch stays off. */
export function anonProofForm(api: Api, o: AnonProof): HTMLFormElement {
  const form: HTMLFormElement = reauthForm({
    api,
    me: o.me,
    kind: "token",
    id: "set-anonymity-ask",
    cls: "confirm reauth-pop",
    lead: [h("div", { class: "confirm-q" }, h("strong", {}, o.title), h("p", { class: "hint" }, o.text))],
    submit: o.submit,
    busy: t("admin.settings.saving"),
    danger: true,
    run: async (how) => {
      if (o.offline()) return fail("network", 0);
      o.waiting(true);
      let sent = false;
      // Making the proof takes a moment: the page may have been left, or the connection lost, meanwhile.
      const gate = (): Result<undefined> => {
        if (!form.isConnected) return fail("cancelled", 0);
        if (o.offline()) return fail("network", 0);
        sent = true;
        return { ok: true, value: undefined };
      };
      // `withProof` never throws: what goes wrong comes back as an error.
      const r = await withProof<undefined>(api, "PUT", "/api/v1/settings/anonymity", { value: true }, how, gate);
      o.waiting(false);
      if (!r.ok) console.error(`settings: turning anonymity mode on failed: ${r.error.code} (${r.error.status})`);
      if (r.ok || (sent && maySaved(r.error))) o.ended(r);
      return r;
    },
    // `ended` closed the question already.
    done: () => undefined,
    cancel: o.cancel,
  });
  return form;
}
