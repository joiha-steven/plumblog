/** Settings > Update: the pieces the screen is built from (no state, no requests). */

import { h } from "../dom";
import { t } from "../i18n";
import { percent, plainCode, restoreCommand } from "./logic";
import type { Latest, Run } from "./types";

/** Where the blog tool's update steps are written (the repo README, as the Worker serves no docs pages). */
export const TOOL_DOCS = "https://github.com/joiha-steven/plumblog#readme";
/** Where a release that failed its safety check is reported. */
export const ISSUES = "https://github.com/joiha-steven/plumblog/issues";

const dateOf = (ms: number): string => new Intl.DateTimeFormat(document.documentElement.lang, { dateStyle: "medium" }).format(ms);

/** The step a run is at, in plain words. A step this admin does not know yet reads "Working". */
export function stepText(step: string, d: Run["detail"]): string {
  switch (step) {
    case "verify_sums":
      return t("admin.update.step_verify_sums");
    case "fetch_index":
      return t("admin.update.step_fetch_index");
    case "fetch_blob":
      return t("admin.update.step_fetch_blob");
    case "assets_session":
      return t("admin.update.step_assets_session");
    case "upload_assets":
      return t("admin.update.step_upload_assets", { done: d.files_done ?? 0, total: d.files_total ?? 0 });
    case "bookmark":
      return t("admin.update.step_bookmark");
    case "migrate":
      return t("admin.update.step_migrate", { file: d.migration ?? "" });
    case "upload_version":
      return t("admin.update.step_upload_version");
    case "deploy_canary":
      return t("admin.update.step_deploy_canary");
    case "health":
      // The seconds since the canary, as the server counted them at its last check.
      return (d.health_tries ?? 0) > 0 ? t("admin.update.step_health_wait", { s: Math.round((d.health_ms ?? 0) / 1000) }) : t("admin.update.step_health");
    case "promote":
      return t("admin.update.step_promote");
    case "cleanup":
      return t("admin.update.step_cleanup");
    default:
      return t("admin.update.step_other");
  }
}

/** Why a run failed, in one plain sentence; a code this admin does not know is shown inside a generic one. */
export function errorText(code: string): string {
  switch (plainCode(code)) {
    case "token_missing":
      return t("admin.update.err_token_missing");
    case "token_invalid":
    case "token_rejected":
      return t("admin.update.err_token_rejected");
    case "account_mismatch":
      return t("admin.update.err_account_mismatch");
    case "token_too_strong":
      return t("admin.update.err_token_too_strong");
    case "signature_invalid":
      return t("admin.update.err_signature_invalid");
    case "hash_mismatch":
      return t("admin.update.err_hash_mismatch");
    case "older_release":
      return t("admin.update.err_older_release");
    case "min_from":
      return t("admin.update.err_min_from");
    case "pack_invalid":
      return t("admin.update.err_pack_invalid");
    case "cloudflare_error":
      return t("admin.update.err_cloudflare_error");
    case "migration_failed":
      return t("admin.update.err_migration_failed");
    case "health_failed":
      return t("admin.update.err_health_failed");
    case "health_timeout":
      return t("admin.update.err_health_timeout");
    case "run_busy":
      return t("admin.update.err_run_busy");
    case "run_missing":
      return t("admin.update.err_run_missing");
    case "stalled":
      return t("admin.update.err_stalled");
    case "cannot_cancel":
      return t("admin.update.err_cannot_cancel");
    case "cannot_rollback":
      return t("admin.update.err_cannot_rollback");
    case "rollback_first":
      return t("admin.update.err_rollback_first");
    case "admin_disabled":
      return t("admin.update.err_admin_disabled");
    default:
      return t("admin.update.err_other", { code });
  }
}

/** A rolled back run: the owner's rollback, or the one the health step made by itself (why, then). */
export function rolledBackText(r: Run): string {
  const version = r.from_version;
  const code = r.error?.code;
  const why = code === "health_timeout" ? t("admin.update.rolled_back_timeout", { version }) : code === "health_failed" ? t("admin.update.rolled_back_failed", { version }) : t("admin.update.rolled_back", { version });
  // The database sentence points at the restore card, so it only appears where the card does.
  return r.error && r.migrated ? `${why} ${t("admin.update.rolled_back_db")}` : why;
}

/** A request the server refused outright (no run came of it): a known update code in words, else a generic line with the code. */
export function callText(e: { code: string }): string {
  if (e.code === "auth.forbidden") return t("admin.update.err_forbidden");
  const known = errorText(e.code);
  return known === t("admin.update.err_other", { code: e.code }) ? t("admin.update.err_call", { code: e.code }) : known;
}

/** The new version, its date and its notes. The notes are the blog's own sanitized HTML. */
export function latestView(l: Latest): HTMLElement {
  const notes = h("div", { class: "upd-notes", dir: "auto" });
  notes.innerHTML = l.notes_html;
  // Our own "What's new" label heads the block: a release's own first heading ("What changed") would be a second one.
  const first = notes.firstElementChild;
  if (first && /^H[1-6]$/.test(first.tagName) && notes.firstChild === first) first.remove();
  for (const a of notes.querySelectorAll("a")) a.setAttribute("target", "_blank"), a.setAttribute("rel", "noopener noreferrer");
  return h(
    "div",
    { class: "upd-latest" },
    h("h3", { class: "grp" }, t("admin.update.available", { version: l.version })),
    // No date when GitHub's API gave no answer and only the tag is known (published_at 0).
    l.published_at > 0 ? h("p", { class: "hint" }, t("admin.update.released", { date: dateOf(l.published_at) })) : null,
    l.notes_html.trim() !== "" ? h("div", { class: "field" }, h("strong", { class: "label" }, t("admin.update.notes_title")), notes) : null,
  );
}

/** The newest release failed its signature, checksum or pack check: one sentence and where to report it. */
export function unsafeView(): HTMLElement[] {
  const link = h("a", { class: "linkbtn flush-start", href: ISSUES, target: "_blank", rel: "noopener noreferrer" }, t("admin.update.unsafe_report"));
  return [h("p", { class: "err", role: "alert" }, t("admin.update.unsafe")), h("p", {}, link)];
}

/** The progress bar and the step under it. Built once, so the status line stays one live region. */
export function progressView(): { el: HTMLElement; set: (r: Run) => void } {
  const fill = h("i", {});
  const bar = h("div", { class: "upd-bar", role: "progressbar", "aria-label": t("admin.update.progress_label"), "aria-valuemin": "0", "aria-valuemax": "100" }, fill);
  const step = h("p", { class: "upd-step", role: "status" });
  return {
    el: h("div", { class: "upd-progress" }, bar, step),
    set: (r) => {
      const pct = percent(r);
      bar.setAttribute("aria-valuenow", String(pct));
      // CSSOM, not a style attribute: the CSP blocks those.
      fill.style.transform = `scaleX(${pct / 100})`;
      step.textContent = stepText(r.step, r.detail);
    },
  };
}

/** The database restore point and the command that puts the database back to it, with a Copy button. */
export function restoreView(bookmark: string): HTMLElement {
  const command = restoreCommand(bookmark);
  const status = h("p", { class: "hint", role: "status" });
  const input = h("input", { class: "input mono", type: "text", readonly: true, "aria-label": t("admin.update.restore_title"), value: command });
  input.value = command;
  const copy = h("button", { class: "btn", type: "button" }, t("admin.update.copy"));
  copy.addEventListener("click", () => {
    void (async () => {
      try {
        await navigator.clipboard.writeText(command);
        status.textContent = t("admin.update.copied");
      } catch (e) {
        console.error("admin update: the clipboard refused the restore command", e);
        status.textContent = t("admin.update.copy_failed");
        input.focus();
        input.select();
      }
    })();
  });
  return h(
    "div",
    { class: "acct-panel", role: "group", "aria-labelledby": "upd-restore-h" },
    h("strong", { id: "upd-restore-h" }, t("admin.update.restore_title")),
    h("p", { class: "hint" }, t("admin.update.restore_hint")),
    h("div", { class: "copyrow" }, input, copy),
    status,
  );
}
