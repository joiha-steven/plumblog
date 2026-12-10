// The weekly backup's status, `GET /api/v1/backup` (docs/decisions/2026-12-10-weekly-backup.md):
// a lazy module (crates/worker/src/lazy_js.rs) the wasm calls after checking plugin.manage. The
// job's state is an internal setting; this is its only way out, and only the fields below leave
// (never the cursor, part names or hashes, or the free text of a failure).
import { KEY, PLUGIN, inProgress, stale } from "./backup-state.mjs";

const READ = `SELECT (SELECT value_json FROM settings WHERE key = '${KEY}') s, (SELECT enabled FROM plugins WHERE id = '${PLUGIN}') e, (SELECT updated_at FROM plugins WHERE id = '${PLUGIN}') u`;
/**
 * The reasons the admin words; any other stored reason (`backup.key_invalid`, named in the
 * system log) is answered as the plain failure.
 */
const CODES = new Set(["backup.failed", "backup.schema_changed", "backup.verify_failed", "backup.row_too_large"]);
const int = (v) => (Number.isSafeInteger(v) && v >= 0 ? v : 0);
const when = (v) => Number.isSafeInteger(v) && v > 0;

/** The run under way: parts written so far, and while verifying, how many were read back. */
function progress(st) {
  const verify = st.phase === "verify";
  const parts = verify ? (Array.isArray(st.parts) ? st.parts.length : 0) : int(st.part_no);
  return { phase: st.phase, parts, checked: verify ? Math.min(int(st.verify?.i), parts) : 0, started_at: int(st.started_at) };
}

/**
 * The answer for state `st` (parsed, or null when no run ever started), the switch `on`, when it
 * was last switched (`onSinceMs`, `plugins.updated_at`) and `nowMs`. Off: no progress and never
 * stale, so the admin shows nothing.
 */
export function status(st, on, onSinceMs, nowMs) {
  const ok = st?.last_ok && when(st.last_ok_at) ? { at: st.last_ok_at, run: String(st.last_ok.run ?? ""), bytes: int(st.last_ok.bytes), parts: int(st.last_ok.parts), encrypted: st.last_ok.encrypted === true } : null;
  const e = st?.last_error;
  const error = e && when(e.at) ? { at: e.at, code: CODES.has(e.reason) ? e.reason : "backup.failed" } : null;
  return {
    enabled: on,
    in_progress: on && inProgress(st) ? progress(st) : null,
    last_ok: ok,
    last_error: error,
    stale: on && stale(ok ? st : null, Math.floor(nowMs / 1000), Math.floor(onSinceMs / 1000)),
  };
}

export async function handle(_input, { DB }) {
  const r = (await DB.prepare(READ).first()) ?? {};
  let st = null;
  try {
    st = r.s ? JSON.parse(r.s) : null;
  } catch (e) {
    return { error: "internal", detail: `backup.status_unreadable: ${e}` };
  }
  return { body: status(st, r.e === 1, Number(r.u ?? 0), Date.now()) };
}
