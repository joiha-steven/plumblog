/** Settings > General: saving the edited keys. */

import { h } from "./dom";
import { lang, t } from "./i18n";
import { setSiteZone } from "./zone-clock";
import { closePop, openPop } from "./ui";
import { type Ctx, type Parts } from "./settings-general-ctx";
import { SITE_TITLE_EVENT } from "./settings-title";
import { type Key, MAX_PER_PAGE, langName, explain, loadUsage, fileMaxOk, gibOk, perPageOk, OFF, BY_LANG, GIB, MIB } from "./settings-general-text";

/** The `savedKey` helper: called for each key a save wrote; true when the saved key changes what the page icons show. */
/** Called for each key a save wrote; true when the saved key changes what the page icons show. */
function savedKey(key: string, value: string): boolean {
  // Emptied = the server's fallback name.
  if (key === "site_title") window.dispatchEvent(new CustomEvent(SITE_TITLE_EVENT, { detail: value.trim() || t("admin.settings.title_default") }));
  return key === "site_title" || key === "site_icon";
}

/** Saving: `submit` (all edited keys, one by one) and the one question that can come before it. */
export function savePart(c: Ctx, p: Parts): (confirmed?: boolean) => Promise<void> {
  const { api, img, icons, base, cur, fields, field, setError, status, save } = c;
  const confirmOff = (q = { title: t("admin.settings.multilang_off_title"), text: t("admin.settings.multilang_off_text", { lang: langName(cur.site_lang) }), yes: t("admin.settings.multilang_off_yes") }): void => {
    // Enter in a field submits again while the question is open (no input event withdraws it): one question at a time.
    if (c.asking) return;
    const go = h("button", { class: "btn primary", type: "button" }, q.yes);
    go.addEventListener("click", () => {
      c.closeAsk(false);
      void submit(true);
    });
    c.asking = true;
    openPop(
      save,
      h(
        "div",
        { class: "confirm" },
        h("div", { class: "confirm-q" }, h("strong", {}, q.title), h("p", { class: "hint" }, q.text)),
        h("div", { class: "btn-row end" }, h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel")), go),
      ),
      q.title,
      { onClose: () => (c.asking = false) },
    );
  };

  const submit = async (confirmed = false): Promise<void> => {
    const todo = c.dirty();
    if (todo.length === 0) return;
    if (!perPageOk(cur.site_per_page)) {
      setError("site_per_page", t("admin.settings.err_per_page", { max: MAX_PER_PAGE }));
      fields.site_per_page.input.focus();
      return;
    }
    // Only what is being saved: a bad value stored before the rule (an old dump) shows its
    // message on the field but never blocks c.saving the title or anything else.
    for (const k of ["site_icon", "site_image"] as const) {
      if (!todo.includes(k)) continue;
      const bad = img.imageError(cur[k]);
      if (bad) {
        setError(k, bad);
        fields[k].input.focus();
        return;
      }
    }
    // A number field with text it cannot read ("1e", "abc") reports an empty value: c.saving that
    // would delete the key and quietly bring the 2 GB default back, so it is refused instead.
    if (todo.includes("upload_daily_bytes") && (p.cap.validity.badInput || !gibOk(cur.upload_daily_bytes))) {
      setError("upload_daily_bytes", t("admin.settings.err_upload_limit"));
      fields.upload_daily_bytes.input.focus();
      return;
    }
    if (todo.includes("media_file_max_bytes") && (p.fileMax.validity.badInput || !fileMaxOk(cur.media_file_max_bytes))) {
      setError("media_file_max_bytes", t("admin.settings.err_file_max"));
      fields.media_file_max_bytes.input.focus();
      return;
    }
    if (todo.includes("multilang") && cur.multilang === OFF && !confirmed) return confirmOff();
    c.saving = true;
    status.className = "hint";
    status.textContent = t("admin.settings.saving");
    c.refresh();
    let firstBad: Key | undefined;
    let drawn = false;
    for (const key of todo) {
      const path = `/api/v1/settings/${key}`;
      const v = cur[key].trim();
      const r =
        key === "site_comments"
          ? await api.call<undefined>("PUT", path, { value: v === "true" }, true)
          : key === "site_languages" && v !== ""
            ? await api.call<undefined>("PUT", path, { value: v.split(",") }, true)
            : key !== "site_lang" && v === ""
            ? await api.call<undefined>("DELETE", path, undefined, true)
            : await api.call<undefined>("PUT", path, { value: key === "site_per_page" ? Number(v) : key === "site_lang" ? cur[key] : key === "upload_daily_bytes" ? Math.round(Number(v) * GIB) : key === "media_file_max_bytes" ? Number(v) * MIB : v }, true);
      if (r.ok) {
        base[key] = cur[key];
        if (key === "site_timezone") {
          setSiteZone(cur[key]);
          p.showTzNote();
        }
        drawn ||= savedKey(key, cur[key]);
      } else {
        setError(key, explain(r.error, key === "site_icon" || key === "site_image", key, key === "multilang" && cur.multilang === OFF), r.error.code === "settings.multilang_slug_clash" ? (r.error.clashes ?? []).filter((p) => Array.isArray(p) && p.length === 2 && p.every((n) => typeof n === "number")) : undefined, (r.error.clash_posts ?? []).filter((p) => typeof p?.id === "number" && typeof p.slug === "string"));
        firstBad ??= key;
        // Another session switched the mode on: the server has no zone and refuses one, so the form shows that state.
        if (key === "site_timezone" && r.error.code === "settings.anonymity_on") {
          cur.anonymity = base.anonymity = "true";
          p.paintPlan();
          p.anon.box.checked = true;
          cur.site_timezone = base.site_timezone = "";
          p.tz.value = "";
          setSiteZone("");
          p.showTzNote();
        }
        if (key === "cloudflare_plan") {
          if (r.error.code === "input.invalid") {
            // The Worker refused the choice: its answer is the stored value.
            cur.cloudflare_plan = base.cloudflare_plan;
            p.planSel.value = base.cloudflare_plan;
          } else if (r.error.code === "network" || r.error.code === "bad_response") {
            // Nobody knows whether it was saved: show what the Worker holds.
            const again = await api.call<{ settings: Record<string, unknown> }>("GET", "/api/v1/settings", undefined, true);
            if (again.ok) {
              base.cloudflare_plan = cur.cloudflare_plan = again.value.settings["cloudflare_plan"] === "paid" ? "paid" : "free";
              p.planSel.value = cur.cloudflare_plan;
            }
          }
          // Any other error (a rate limit, say) keeps the owner's choice, with the error beside it.
          p.paintPlan();
        }
        if (key === "multilang") {
          cur.multilang = base.multilang;
          p.multi.box.checked = base.multilang === BY_LANG;
          p.showOthers();
        }
      }
    }
    c.saving = false;
    // The limit changed: today's line follows it.
    if (todo.includes("upload_daily_bytes") && !fields.upload_daily_bytes.err.textContent) p.showUsage(loadUsage(api));
    if (firstBad) {
      // A refused switch shows its saved mode again; with nothing else left unsaved the field's own
      // message says it all, and "not saved" next to a disabled Save would read as a contradiction.
      if (c.dirty().length > 0) {
        status.className = "err";
        status.textContent = t("admin.settings.not_saved");
      } else status.textContent = "";
      fields[firstBad].input.focus();
    } else {
      status.textContent = t("admin.settings.saved");
    }
    c.refresh();
    if (drawn) icons(api, status, p.iconBeside);
  };
  return submit;
}
