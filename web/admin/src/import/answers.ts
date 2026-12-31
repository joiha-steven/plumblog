/** What a refused request means for the import: this item's end, a wait, or a stop, and until when. */
import { waitSecs, type ApiError } from "../api/client.ts";

export const DAY_MS = 86_400_000;
/** The next 00:00 UTC, when Cloudflare's daily limits start again. */
export const nextDay = (now: number): number => (Math.floor(now / DAY_MS) + 1) * DAY_MS;

/**
 * `day_ceiling`: the import's own share of the day's rows. `daily_limit`: the database's or the
 * API's. `daily_requests`: Cloudflare's own page in place of the Worker's answer.
 * `other_user`, `other_file`, `lock_lost` and the state codes end a run instead (`RunCode`).
 */
export type PauseCode = "offline" | "server_error" | "rate_limited" | "signed_out" | "forbidden" | "read_only" | "day_ceiling" | "daily_limit" | "media_limit" | "daily_requests" | "file_unreadable";
export interface Stop {
  code: PauseCode;
  /** When it is worth going on (ms); null when a person has to do something first. */
  until: number | null;
}
export type Verdict = { kind: "refused" } | { kind: "retry"; stop: Stop } | { kind: "wait"; stop: Stop & { until: number } } | { kind: "stop"; stop: Stop };

/** When a day's limit ends. The site's own count of seconds comes first: this clock may be wrong. */
function reset(e: ApiError, now: number): number {
  const secs = Number(e.retry_after);
  return secs > 0 && secs * 1000 <= DAY_MS ? now + secs * 1000 : (e.resets_at ?? nextDay(now));
}

export function judge(e: ApiError, now: number): Verdict {
  const stop = (code: PauseCode, until: number | null = null): Verdict => ({ kind: "stop", stop: { code, until } });
  switch (e.code) {
    case "api.rate_limited":
      return { kind: "wait", stop: { code: "rate_limited", until: now + waitSecs(e.retry_after) * 1000 } };
    case "store.daily_limit":
    case "api.daily_write_limit":
      return stop("daily_limit", reset(e, now));
    case "media.daily_quota":
      return stop("media_limit", reset(e, now));
    case "auth.unauthenticated":
    case "auth.reauth_required":
      return stop("signed_out");
    case "auth.forbidden":
      return stop("forbidden");
    case "demo.read_only":
      return stop("read_only");
    case "network":
      return { kind: "retry", stop: { code: "offline", until: null } };
  }
  if (e.status === 401) return stop("signed_out");
  // Not the Worker's answer: over the plan's requests for the day Cloudflare sends a page of its own.
  if (e.status === 429) return e.code === "bad_response" ? stop("daily_requests", nextDay(now)) : { kind: "wait", stop: { code: "rate_limited", until: now + waitSecs(e.retry_after) * 1000 } };
  if (e.status >= 500 || e.status === 0 || (e.code === "bad_response" && e.status < 400)) return { kind: "retry", stop: { code: "server_error", until: null } };
  return { kind: "refused" };
}
