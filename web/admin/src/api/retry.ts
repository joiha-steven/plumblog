/**
 * The wait before a rate-limited write's one retry. Its own module, loaded only when a 429
 * `api.rate_limited` arrives, so the admin shell every page loads does not carry it.
 */
import { fail, type Result } from "./client";

/** The longest a rate-limited write waits before its one retry (the server asks for 60). */
const MAX_RETRY_WAIT_S = 60;

/** How a rate-limited write waits; tests replace `sleep` so none really does. Resolves false when `signal` aborted first. */
export const pause = {
  sleep: (ms: number, signal?: AbortSignal): Promise<boolean> =>
    new Promise((done) => {
      if (signal?.aborted) return done(false);
      const timer = setTimeout(() => done(true), ms);
      signal?.addEventListener("abort", () => (clearTimeout(timer), done(false)), { once: true });
    }),
};

/** After a first 429 `api.rate_limited`: waits for its `Retry-After` (at most 60 s, 60 when it gave none) and sends once more. */
export async function again<T>(first: Result<T> & { ok: false }, send: () => Promise<Result<T>>, signal?: AbortSignal): Promise<Result<T>> {
  const asked = Number(first.error.retry_after);
  // Absent or unreadable (not a number, negative): the longest wait.
  const secs = Math.min(first.error.retry_after && Number.isFinite(asked) && asked >= 0 ? asked : MAX_RETRY_WAIT_S, MAX_RETRY_WAIT_S);
  console.warn(`api: rate limited, one retry in ${secs} s`);
  return (await pause.sleep(secs * 1000, signal)) ? send() : fail("cancelled", 0);
}
