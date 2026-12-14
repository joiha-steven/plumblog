/** The screens of Settings > Update: what to show for the idle page and for a run (index.ts holds the state and the buttons). */

import type { ApiError } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";
import { canAbandon, canCancel, canRollback, canaryOnly, holdsRestorePoint, installable, isLive, blockKind, rollbackFirst, showsRestorePoint, unsafe } from "./logic";
import type { TokenPanel } from "./token";
import type { Run, UpdateInfo } from "./types";
import { TOOL_DOCS, callText, errorText, latestView, restoreView, rolledBackText, stepText, unsafeView, type progressView } from "./view";

/** What the screens read from the page: its state, its buttons and the progress list. */
export interface Screen {
  lost: boolean;
  refused: ApiError | null;
  driving: boolean;
  heldToken: string;
  progress: ReturnType<typeof progressView>;
  startBtn: HTMLButtonElement;
  tryBtn: HTMLButtonElement;
  continueBtn: HTMLButtonElement;
  rollbackBtn: HTMLButtonElement;
  cancelBtn: HTMLButtonElement;
  abandonBtn: HTMLButtonElement;
  dismissBtn: HTMLButtonElement;
  checkBtn: HTMLButtonElement;
  reloadBtn: HTMLButtonElement;
}

/** The panel again where an action needs a token this page does not hold. */
const askToken = (c: Screen, p: TokenPanel): HTMLElement[] => (p.remembered() || c.heldToken !== "" || c.driving ? [] : [p.el]);

/** A failed "Check now" says so in its own words; `again` asks again. */
export function checkFailedView(again: () => void): HTMLElement[] {
  const button = h("button", { class: "btn", type: "button", onclick: again }, t("admin.update.start_again"));
  const why = h("div", { role: "alert" }, h("h3", { class: "grp" }, t("admin.update.check_failed_title")), h("p", { class: "hint" }, t("admin.update.check_failed")));
  return [why, h("div", { class: "btn-row" }, button)];
}

/** The token stays in reach on every screen with no run under way: under a screen that does not use it, never twice. */
function withToken(out: HTMLElement[], p: TokenPanel): HTMLElement[] {
  const used = out.includes(p.el);
  p.alone(!used);
  return used ? out : [...out, p.el];
}

export function idleView(c: Screen, i: UpdateInfo, p: TokenPanel): HTMLElement[] {
  c.checkBtn.textContent = i.manual_check ? t("admin.update.check_now") : t("admin.update.check_again");
  let out = idleBody(c, i, p);
  if (i.manual_check) {
    // Every idle state offers the check: nothing else will ever ask.
    const hint = h("p", { class: "hint" }, t("admin.update.manual_hint"));
    // The hint says what the button sends, so it always sits right above it.
    const row = out.findIndex((el) => el.contains(c.checkBtn));
    if (row < 0) out.push(hint, h("div", { class: "btn-row" }, c.checkBtn));
    else out.splice(row, 0, hint);
  }
  return withToken(out, p);
}

function idleBody(c: Screen, i: UpdateInfo, p: TokenPanel): HTMLElement[] {
  const out: HTMLElement[] = [];
  const here = h("p", {}, t("admin.update.current", { version: i.running.version }));
  const trouble = c.lost ? t("admin.update.lost_idle", { version: i.running.version }) : c.refused ? callText(c.refused) : null;
  if (trouble) out.push(h("p", { class: "err", role: "alert" }, trouble));
  const kind = blockKind(i.blocked);
  // A release that failed its safety check is never offered, whatever else the status says.
  if (unsafe(i)) return [...out, here, ...unsafeView(), h("div", { class: "btn-row" }, c.checkBtn)];
  if (installable(i) && i.latest && !i.admin_updates) return [...out, here, latestView(i.latest), h("p", { class: "hint", role: "status" }, t("admin.update.admin_off"))];
  if (installable(i) && i.latest) {
    c.startBtn.textContent = t("admin.update.start", { version: i.latest.version });
    return [...out, here, latestView(i.latest), p.el, h("div", { class: "btn-row" }, c.startBtn)];
  }
  if (kind === "deploy") return [...out, here, h("p", { class: "upd-blocked", role: "status" }, t("admin.update.blocked_deploy")), h("div", { class: "btn-row" }, c.checkBtn)];
  if (kind === "github") return [...out, here, h("p", { class: "hint" }, t("admin.update.blocked_github")), h("div", { class: "btn-row" }, c.checkBtn)];
  if ((kind === "min_from" || kind === "tool") && i.latest) {
    const why = kind === "min_from" ? t("admin.update.blocked_min_from") : t("admin.update.blocked_tool");
    const how = h("a", { class: "linkbtn flush-start", href: TOOL_DOCS, target: "_blank", rel: "noopener noreferrer" }, t("admin.update.blocked_how"));
    return [...out, here, latestView(i.latest), h("p", { class: "upd-blocked", role: "status" }, why), h("p", {}, how)];
  }
  // Anonymity mode and never checked: nothing to claim either way.
  if (i.manual_check && !i.latest) return [...out, here];
  // Older, the same, or nothing newer at all: all one calm line.
  return [...out, here, h("p", { class: "upd-ok", role: "status" }, t("admin.update.up_to_date"))];
}

export function runView(c: Screen, r: Run, i: UpdateInfo, p: TokenPanel): HTMLElement[] {
  const out = runBody(c, r, i, p);
  if (r.status !== "running") return withToken(out, p);
  p.alone(false);
  return out;
}

function runBody(c: Screen, r: Run, i: UpdateInfo, p: TokenPanel): HTMLElement[] {
  c.cancelBtn.hidden = !canCancel(r);
  switch (r.status) {
    case "running": {
      // Beside Continue, rolling back undoes the run: styled as the dangerous choice.
      c.rollbackBtn.className = "btn danger";
      const tell = c.lost ? (isLive(r) ? t("admin.update.lost_live") : t("admin.update.lost_before", { version: r.from_version })) : c.refused ? callText(c.refused) : null;
      const lead = c.driving ? t("admin.update.working", { version: r.version }) : t("admin.update.resume", { version: r.version });
      return [
        h("p", {}, lead),
        c.progress.el,
        tell ? h("p", { class: "err", role: "alert" }, tell) : null,
        ...askToken(c, p),
        h("div", { class: "btn-row" }, c.driving ? null : c.continueBtn, !c.driving && canRollback(r) ? c.rollbackBtn : null, c.cancelBtn),
        // Stuck for good (Continue keeps failing): say what stopping keeps before offering it.
        ...(!c.driving && canAbandon(r) ? [h("p", { class: "hint" }, t("admin.update.abandon_hint")), h("div", { class: "btn-row" }, c.abandonBtn)] : []),
      ].filter((x): x is HTMLElement => x !== null);
    }
    case "done":
      return [h("p", { class: "upd-ok", role: "status" }, t("admin.update.done", { version: r.version })), h("p", { class: "hint" }, t("admin.update.done_hint")), h("div", { class: "btn-row" }, c.reloadBtn)];
    case "cancelled":
      return [h("p", { role: "status" }, t("admin.update.cancelled", { version: r.from_version })), h("div", { class: "btn-row" }, c.checkBtn)];
    case "rolled_back":
      return [h("p", { role: "status" }, rolledBackText(r)), showsRestorePoint(r) ? restoreView(r.bookmark) : null, h("div", { class: "btn-row" }, holdsRestorePoint(r) ? c.dismissBtn : c.checkBtn)].filter((x): x is HTMLElement => x !== null);
    case "failed": {
      const why = r.error ? errorText(r.error.code) : t("admin.update.err_other", { code: "unknown" });
      if (r.error?.detail) console.error(`admin update: run ${r.id} failed at ${r.error.step}: ${r.error.code}: ${r.error.detail}`);
      const restore = showsRestorePoint(r) ? restoreView(r.bookmark) : null;
      const title = h("h3", { class: "grp" }, t("admin.update.failed_title"));
      if (rollbackFirst(r)) {
        // One message: what failed, who saw it, what the button does (the screen's only action is the Roll back button).
        // Here it is the way back the message recommends, so the screen's one primary action.
        c.rollbackBtn.className = "btn primary";
        const hint = canaryOnly(r) ? t("admin.update.rollback_hint_canary", { version: r.from_version }) : t("admin.update.rollback_hint", { version: r.from_version });
        return [title, h("p", { class: "err", role: "alert" }, h("span", {}, why), " ", h("span", {}, hint)), restore, ...askToken(c, p), h("div", { class: "btn-row" }, c.rollbackBtn)].filter((x): x is HTMLElement => x !== null);
      }
      const out: (HTMLElement | null)[] = [
        title,
        h("p", { class: "err", role: "alert" }, why),
        r.error ? h("p", { class: "hint" }, t("admin.update.failed_at", { step: stepText(r.error.step, r.detail) })) : null,
        restore,
      ];
      if (holdsRestorePoint(r)) out.push(h("div", { class: "btn-row" }, c.dismissBtn));
      else if (installable(i) && i.admin_updates) out.push(...askToken(c, p), h("div", { class: "btn-row" }, c.tryBtn));
      else if (installable(i)) out.push(h("p", { class: "hint", role: "status" }, t("admin.update.admin_off")));
      return out.filter((x): x is HTMLElement => x !== null);
    }
  }
}
