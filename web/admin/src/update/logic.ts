/** Settings > Update, the parts with no DOM: step order, what a run state allows, and error mapping. */

import type { Blocked, Run, UpdateInfo } from "./types";

/** The server's step order (the contract's StepName list). */
export const STEPS: readonly string[] = [
  "verify_sums",
  "fetch_index",
  "fetch_blob",
  "assets_session",
  "upload_assets",
  "bookmark",
  "migrate",
  "upload_version",
  "deploy_canary",
  "health",
  "promote",
  "cleanup",
];

const rank = (step: string): number => STEPS.indexOf(step);
const CANARY = STEPS.indexOf("deploy_canary");
const PROMOTE = STEPS.indexOf("promote");

export const isFinal = (r: Run): boolean => r.status !== "running";

/** Before the new version goes live to anyone, an update can still be dropped. */
export const canCancel = (r: Run): boolean => r.status === "running" && rank(r.step) >= 0 && rank(r.step) < CANARY;

/** A failure after the new version reached visitors can be undone by putting the old version back. */
export const canRollback = (r: Run): boolean => r.status === "failed" && r.previous_version_id !== null && rank(r.error?.step ?? r.step) >= CANARY;

/** A failure while the new version sits at 0% (canary, health): no visitor has seen it yet. */
export const canaryOnly = (r: Run): boolean => ["deploy_canary", "health"].includes(r.error?.step ?? r.step);

/** Whether the new version already serves everyone (or some). */
export const isLive = (r: Run): boolean => rank(r.step) >= PROMOTE;

/** 0 to 100. */
export function percent(r: Run): number {
  if (r.status === "done") return 100;
  if (r.total <= 0) return 0;
  // index is the step's position; a repeating step adds its own fraction (files uploaded so far).
  const within = r.step === "upload_assets" && (r.detail.files_total ?? 0) > 0 ? Math.min(1, (r.detail.files_done ?? 0) / (r.detail.files_total ?? 1)) : 0;
  return Math.max(0, Math.min(100, Math.round(((r.index + within) / r.total) * 100)));
}

/** The CLI line that puts the database back to the run's restore point. */
export const restoreCommand = (bookmark: string): string => `blog rollback --db ${bookmark}`;

export type BlockKind = "none" | "uptodate" | "tool" | "min_from" | "github" | "deploy";

/** What the screen says about why there is nothing to install. "older" and "same" are just up to date. */
export function blockKind(blocked: Blocked | null): BlockKind {
  switch (blocked) {
    case null:
      return "none";
    case "older":
    case "same":
      return "uptodate";
    case "min_from":
      return "min_from";
    case "no_pack":
    case "format":
      return "tool";
    case "github_unreachable":
      return "github";
    case "needs_deploy":
      return "deploy";
  }
}

/** A version to offer: a newer release this admin may install. */
export const installable = (i: UpdateInfo): boolean => i.available && i.latest !== null && blockKind(i.blocked) === "none";

/** A run that was running when the screen opened, or one that failed and can still be rolled back. */
export const openRun = (r: Run | null): r is Run => r !== null && (r.status === "running" || canRollback(r));

/** The server's code without a namespace ("update.token_rejected" and "token_rejected" are one code). */
export const plainCode = (code: string): string => code.replace(/^update\./, "");

