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
const PROMOTE = STEPS.indexOf("promote");

export const isFinal = (r: Run): boolean => r.status !== "running";

/** The server's answer, never the step's position: cancel is refused once a restore point or a migration exists. */
export const canCancel = (r: Run): boolean => r.status === "running" && r.can_cancel;

/** The server's answer: stuck after the restore point, before the test version, and idle for a while. */
export const canAbandon = (r: Run): boolean => r.status === "running" && r.can_abandon;

/** From the canary on there is a deployed version to take back (`update.cannot_rollback` before). */
export const canRollback = (r: Run): boolean => r.can_roll_back;

/** A failed run that still holds the rollback: a new update cannot start until it is rolled back. */
export const rollbackFirst = (r: Run | null): boolean => r !== null && r.status === "failed" && r.can_roll_back;

/** A finished run whose database restore point must stay on screen until the owner clears it. */
export const holdsRestorePoint = (r: Run): boolean => (r.status === "failed" || r.status === "rolled_back") && r.bookmark !== null;

/** The restore point card is for a run that changed the database; a bookmark alone (no migration ran) undoes nothing. */
export const showsRestorePoint = (r: Run): r is Run & { bookmark: string } => r.bookmark !== null && r.migrated;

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
export const restoreCommand = (bookmark: string): string => `blog rollback --db ${bookmark} --yes`;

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
export const openRun = (r: Run | null): r is Run => r !== null && (r.status === "running" || rollbackFirst(r) || holdsRestorePoint(r));

/** Why the newest release must never be installed (a failed signature or checksum, a broken pack): the status's `error`. */
export const unsafe = (i: UpdateInfo): boolean => i.error !== null && i.error !== "";

/** The server's code without a namespace ("update.token_rejected" and "token_rejected" are one code). */
export const plainCode = (code: string): string => code.replace(/^update\./, "");

