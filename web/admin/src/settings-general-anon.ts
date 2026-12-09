/** Settings > General: the anonymity switch and its question. */

import { type MediaCleanStatus } from "./api/model.gen";
import { h } from "./dom";
import { t } from "./i18n";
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
      const r = await api.call<MediaCleanStatus>("GET", "/api/v1/media/clean/status");
      if (!r.ok) {
        console.error(`settings: GET /api/v1/media/clean/status failed: ${r.error.code} (${r.error.status})`);
        return;
      }
      left = r.value.left;
    } catch (e) {
      console.error("settings: GET /api/v1/media/clean/status threw", e);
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
  const { api, base, cur, setError, status, save } = c;
  /** The anonymity switch was flipped: put it back to the saved mode and ask; nothing is pending until the answer. */
  const askAnon = (): void => {
    const want = p.anon.box.checked;
    p.anon.box.checked = base.anonymity === "true";
    cur.anonymity = base.anonymity;
    c.closeAsk(false);
    const q = want
      ? { title: t("admin.settings.anonymity_title"), text: t("admin.settings.anonymity_text"), yes: t("admin.settings.anonymity_yes") }
      : { title: t("admin.settings.anonymity_off_title"), text: t("admin.settings.anonymity_off_text"), yes: t("admin.settings.anonymity_off_yes") };
    // Turning on deletes for good: the danger style, as for removing a passkey.
    const go = h("button", { class: want ? "btn danger" : "btn primary", type: "button" }, q.yes);
    go.addEventListener("click", () => {
      if (c.saving) return;
      c.closeAsk(false);
      void saveAnon(want);
    });
    const cancel = h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel"));
    c.askButtons = [cancel, go];
    c.asking = true;
    openPop(
      save,
      h("div", { class: "confirm" }, h("div", { class: "confirm-q" }, h("strong", {}, q.title), h("p", { class: "hint" }, q.text)), h("div", { class: "btn-row end" }, cancel, go)),
      q.title,
      {
        onClose: () => {
          c.asking = false;
          c.askButtons = [];
        },
      },
    );
    c.refresh();
  };

  /** Saves the anonymity switch alone; other unsaved edits stay as they are. */
  const saveAnon = async (want: boolean): Promise<void> => {
    c.saving = true;
    status.className = "hint";
    status.textContent = t("admin.settings.saving");
    c.refresh();
    const r = await api.call<undefined>("PUT", "/api/v1/settings/anonymity", { value: want }, true);
    let on = r.ok ? want : base.anonymity === "true";
    let unknown = false;
    // The server saves the switch before it clears the old data, so a failed or lost answer may still mean on: ask it.
    if (!r.ok && want && (r.error.status === 0 || r.error.status >= 500)) {
      const again = await api.call<{ settings?: Record<string, unknown> }>("GET", "/api/v1/settings");
      if (again.ok && again.value.settings?.["anonymity"] === true) on = true;
      unknown = !again.ok;
    }
    c.anonUnknown ||= unknown;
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
    setError("anonymity", r.ok ? undefined : unknown ? t("admin.settings.err_anonymity_unknown") : want && on ? t("admin.settings.err_anonymity_unfinished") : explain(r.error, false, "anonymity"));
    status.className = "hint";
    status.textContent = r.ok && c.dirty().length === 0 ? t("admin.settings.saved") : "";
    c.refresh();
    if (!r.ok) p.anon.box.focus();
  };
  c.askAnon = askAnon;
}
