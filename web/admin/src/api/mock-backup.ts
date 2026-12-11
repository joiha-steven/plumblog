/**
 * The mock's weekly backup status (`GET /api/v1/backup`). `?backup=` picks the state: `healthy` (the default),
 * `off`, `never` (on, no copy yet), `progress` (writing parts), `verify` (reading them back), `failed`, `stale`, `encrypted`,
 * `error` (the read fails). `?mock=loading|error|offline` act as everywhere.
 */

import { type JsonBody, type Method, type Result, fail } from "./client";
import type { BackupStatus } from "./model.gen";

const DAY = 86_400;

function state(which: string | null, now: number): BackupStatus {
  const ok = { at: now - 2 * DAY - 4000, run: "20261208T032000Z", bytes: 54_300_000, parts: 102, encrypted: which === "encrypted" };
  const base: BackupStatus = { enabled: true, in_progress: null, last_ok: ok, last_error: null, stale: false };
  switch (which) {
    case "off":
      return { ...base, enabled: false };
    case "never":
      return { ...base, last_ok: null };
    case "progress":
      return { ...base, in_progress: { phase: "dump", parts: 37, checked: 0, started_at: now - 5400 } };
    case "verify":
      return { ...base, in_progress: { phase: "verify", parts: 102, checked: 64, started_at: now - 9 * 3600 } };
    case "failed":
      return { ...base, last_error: { at: now - 3 * 3600, code: "backup.verify_failed" } };
    case "stale":
      return { ...base, last_ok: { ...ok, at: now - 12 * DAY }, stale: true };
    default:
      return base;
  }
}

export function backupMock(params: URLSearchParams) {
  return async <T>(method: Method, path: string, _body?: JsonBody): Promise<Result<T> | undefined> => {
    if (method !== "GET" || path !== "/api/v1/backup") return undefined;
    const mode = params.get("mock");
    if (mode === "loading") await new Promise(() => undefined);
    await new Promise((r) => setTimeout(r, 150));
    if (mode === "offline") return fail("network", 0);
    if (mode === "error" || params.get("backup") === "error") return fail("internal", 500);
    if (params.get("role") === "writer") return fail("auth.forbidden", 403);
    return { ok: true, value: state(params.get("backup"), Math.floor(Date.now() / 1000)) as T };
  };
}
