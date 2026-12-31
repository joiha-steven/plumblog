/** Settings > General: the anonymity switch and its question. */

import type { Result } from "./api/client";
import { type MediaUncleaned } from "./api/model.gen";
import { h } from "./dom";
import { loadArea, t } from "./i18n";
import { setSiteZone } from "./zone-clock";
import { closePop, openPop } from "./ui";
import { type Ctx, type Parts } from "./settings-general-ctx";

/** The anonymity switch and, while it is on, the count of pictures not yet cleaned. */
export function anonPart(c: Ctx) {
  const { rich } = c.tx;
  const { api, canEdit, fields, toggle, setError, status } = c;
  // Anonymity mode: its own block after Language. Not a pending edit like the others: flipping it asks at once, the
  // switch keeps the saved mode meanwhile, and only "Turn on" / "Turn off" saves it, alone (askAnon below).
  const anon = toggle("anonymity", t("admin.settings.anonymity"), t("admin.settings.anonymity_hint"), { text: t("admin.settings.help_anonymity") }, "true", "false", () => c.askAnon());

  // The question stands in for the switch's row (ui-extra.ts, `inline`), not for Save's: that bar is hidden while nothing is unsaved.
  anon.box.closest(".lab.between")?.classList.add("acts");

  // Under the switch, while it is on: images uploaded before the mode still hold their hidden data until `blog media clean`
  // runs. Read without `cost`: the cheap form of the status route. A failed read shows nothing and never blocks the switch.
  const anonClean = h("span", { class: "hint", id: "set-anonymity-clean" });
  anonClean.hidden = true;
  anon.hint.after(anonClean);
  let cleanRead = 0;
  // The switch is described by the count line only while it shows; `hintId` is what `setError` keeps.
  const describeClean = (shown: boolean): void => {
    const f = fields.anonymity;
    // The help (what the mode removes) stays part of what is said, after the hint and the count line.
    f.hintId = shown ? "set-anonymity-hint set-anonymity-clean set-anonymity-help" : "set-anonymity-hint set-anonymity-help";
    f.input.setAttribute("aria-describedby", f.err.hidden ? f.hintId : `${f.hintId} ${f.err.id}`);
  };
  const paintClean = async (): Promise<void> => {
    const mine = ++cleanRead;
    anonClean.hidden = true;
    describeClean(false);
    if (!c.anonOn() || !canEdit) return;
    let left = 0;
    try {
      const r = await api.call<MediaUncleaned>("GET", "/api/v1/media/uncleaned");
      if (!r.ok) {
        console.error(`settings: GET /api/v1/media/uncleaned failed: ${r.error.code} (${r.error.status})`);
        return;
      }
      left = r.value.left;
    } catch (e) {
      console.error("settings: GET /api/v1/media/uncleaned threw", e);
      return;
    }
    if (mine !== cleanRead || !c.anonOn() || !(left > 0)) return;
    anonClean.replaceChildren(...rich(t("admin.settings.anonymity_clean", { count: left })));
    anonClean.hidden = false;
    describeClean(true);
  };
  return { anon, paintClean };
}

/** The anonymity switch was flipped: the question, and saving the switch alone. */
export function anonAsk(c: Ctx, p: Parts): void {
  const { explain } = c.tx;
  const { api, base, cur, setError, status } = c;
  const loadProof = () => Promise.all([import("./settings-general-proof"), loadArea("account"), loadArea("auth")]).then(([m]) => m);

  /** Puts the question in the page; `buttons` have nothing to do while a save runs. */
  const ask = (content: HTMLElement, title: string): void => {
    c.askButtons = [...content.querySelectorAll<HTMLButtonElement>(".btn-row .btn")];
    c.asking = true;
    openPop(p.anon.box, content, title, {
      held: () => c.proving,
      onClose: () => {
        c.asking = false;
        c.askButtons = [];
      },
    });
    c.refresh();
  };

  /** Off deletes nothing: a plain question. */
  const askOff = (): void => {
    const title = t("admin.settings.anonymity_off_title");
    const go = h("button", { class: "btn primary", type: "button" }, t("admin.settings.anonymity_off_yes"));
    go.addEventListener("click", () => {
      if (c.saving) return;
      c.closeAsk(false);
      void saveOff();
    });
    const cancel = h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel"));
    ask(h("div", { class: "confirm" }, h("div", { class: "confirm-q" }, h("strong", {}, title), h("p", { class: "hint" }, t("admin.settings.anonymity_off_text"))), h("div", { class: "btn-row end" }, cancel, go)), title);
  };

  // A later flip, or the form drawn again, drops a question still being fetched.
  let asks = 0;
  /** On deletes for good: the question asks for the password or a passkey too. */
  const askOn = async (): Promise<void> => {
    const mine = ++asks;
    let m: Awaited<ReturnType<typeof loadProof>>;
    try {
      m = await loadProof();
    } catch (e) {
      console.error("settings: the anonymity question failed to load", e);
      if (mine === asks) setError("anonymity", explain({ code: "network", status: 0 }, false, "anonymity"));
      return;
    }
    if (mine !== asks || !p.anon.box.isConnected) return;
    c.closeAsk(false);
    const title = t("admin.settings.anonymity_title");
    ask(
      m.anonProofForm(api, {
        me: c.me,
        offline: c.offline,
        title,
        text: t("admin.settings.anonymity_text"),
        submit: t("admin.settings.anonymity_yes"),
        waiting: (on) => {
          c.saving = c.proving = on;
          c.refresh();
        },
        ended: (r) => {
          c.closeAsk(false);
          void settle(true, r);
        },
        cancel: () => closePop(),
      }),
      title,
    );
  };

  /** The anonymity switch was flipped: put it back to the saved mode and ask; nothing is pending until the answer. */
  const askAnon = (): void => {
    const want = p.anon.box.checked;
    p.anon.box.checked = base.anonymity === "true";
    cur.anonymity = base.anonymity;
    // The switch is off limits meanwhile, but a change can still arrive.
    if (c.proving) return;
    c.closeAsk(false);
    asks++;
    if (want) void askOn();
    else askOff();
  };

  /** Saves the switch alone; other unsaved edits stay as they are. */
  const saveOff = async (): Promise<void> => {
    c.saving = true;
    status.className = "hint";
    status.textContent = t("admin.settings.saving");
    c.refresh();
    const r = await api.call<undefined>("PUT", "/api/v1/settings/anonymity", { value: false }, true);
    if (!r.ok) console.error(`settings: turning anonymity mode off failed: ${r.error.code} (${r.error.status})`);
    await settle(false, r);
  };

  /** What the server's answer `r` to switching to `want` leaves on the page. */
  const settle = async (want: boolean, r: Result<undefined>): Promise<void> => {
    c.saving = true;
    c.refresh();
    let on = r.ok ? want : base.anonymity === "true";
    let unknown = false;
    // A lost answer may follow a saved switch, and the server saves "on" before it clears the old data: ask it.
    if (!r.ok && (r.error.status === 0 || r.error.status >= 500)) {
      const again = await api.call<{ settings?: Record<string, unknown> }>("GET", "/api/v1/settings");
      if (again.ok) on = again.value.settings?.["anonymity"] === true;
      unknown = !again.ok;
      c.anonUnknown = unknown;
    } else if (r.ok) c.anonUnknown = false;
    // Off has nothing left to finish: stored is done.
    const done = r.ok || (!want && !on);
    c.saving = false;
    cur.anonymity = base.anonymity = on ? "true" : "false";
    p.paintPlan();
    p.anon.box.checked = on;
    if (on) {
      // The server deleted the zone: the field is empty and locked, and this admin follows the browser's zone.
      cur.site_timezone = base.site_timezone = "";
      p.tz.value = "";
      setSiteZone("");
    }
    p.showTzNote();
    void p.paintClean();
    setError("anonymity", done ? undefined : unknown ? t("admin.settings.err_anonymity_unknown") : want && on ? t("admin.settings.err_anonymity_unfinished") : explain(r.error, false, "anonymity"));
    status.className = "hint";
    status.textContent = done && c.dirty().length === 0 ? t("admin.settings.saved") : "";
    c.refresh();
    if (!done) p.anon.box.focus();
  };
  c.askAnon = askAnon;
}
