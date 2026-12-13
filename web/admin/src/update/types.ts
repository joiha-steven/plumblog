/** Shapes of `/api/v1/update` (docs/decisions: self-update, issue #457). Narrower than model.gen.ts's UpdateStatus (code unions, the Run); the worker test checks the real answer against that shape. */

export type StepName =
  | "verify_sums"
  | "fetch_index"
  | "fetch_blob"
  | "assets_session"
  | "upload_assets"
  | "bookmark"
  | "migrate"
  | "upload_version"
  | "deploy_canary"
  | "health"
  | "promote"
  | "cleanup";

export type RunStatus = "running" | "done" | "failed" | "rolled_back" | "cancelled";

export type Blocked = "older" | "same" | "min_from" | "no_pack" | "format" | "github_unreachable" | "needs_deploy";

export interface RunDetail {
  files_done?: number;
  files_total?: number;
  migration?: string;
  /** Health checks so far. */
  health_tries?: number;
  /** Probes in a row that reached the new version. */
  health_passes?: number;
  /** Milliseconds since the canary went out, at the last check. */
  health_ms?: number;
}

/** The call the browser makes at `health`: the new version answers it through the override header. */
export interface Probe {
  path: string;
  header: string;
  value: string;
  nonce: string;
}

export interface RunError {
  code: string;
  step: string;
  /** For the log only: it can carry Cloudflare's own text. */
  detail?: string | null;
}

export interface Run {
  id: string;
  version: string;
  from_version: string;
  /** A step name; a newer Worker may send one this admin does not know. */
  step: string;
  index: number;
  total: number;
  status: RunStatus;
  detail: RunDetail;
  error: RunError | null;
  /** The database restore point saved before the first migration. */
  bookmark: string | null;
  /** True once at least one migration of this run was applied: only then the restore point undoes anything. */
  migrated: boolean;
  previous_version_id: string | null;
  /** What the run allows now, computed by the server (never guessed from the step). */
  can_cancel: boolean;
  can_roll_back: boolean;
  /** A failed (after its rollback), rolled back or cancelled run the owner may clear. */
  can_dismiss: boolean;
  /** Stuck between the restore point and the test version for a while, no request working on it: the owner may stop it. */
  can_abandon: boolean;
  /** Set only at `health`, while running. */
  probe?: Probe | null;
}

export interface Latest {
  version: string;
  published_at: number;
  url: string;
  /** Rendered by the blog's own sanitizing renderer. */
  notes_html: string;
}

export interface UpdateInfo {
  running: { version: string; version_id: string | null };
  latest: Latest | null;
  available: boolean;
  blocked: Blocked | null;
  /** Why `latest` can never be installed: signature_invalid, hash_mismatch or pack_invalid. */
  error: string | null;
  min_from: string | null;
  remember_token: boolean;
  /** The owner's switch "Allow updates from the admin": while false the server refuses a start. */
  admin_updates: boolean;
  /** Anonymity mode: the blog asks for a new version only on "Check now" (`?refresh=true`). */
  manual_check?: boolean;
  /** Asset files per upload step on the Free plan; null on a paid plan (the whole bucket). */
  batch_files: number | null;
  run: Run | null;
}
