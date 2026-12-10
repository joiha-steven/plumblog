// The daily update check (decision 2026-12-08-update-site-count): the cron's daily run asks
// for the newest release once a day (via=cron), which counts this site and refreshes the same
// R2 cache the admin reads. The day is marked in R2 BEFORE the check, with a conditional put, so
// a second cron run the same day, a restart or two isolates racing never check twice, and a
// failed check is not retried until tomorrow (the admin's own visit refreshes the cache anyway).

import { latest, Unreachable } from "./update-github.mjs";
import { STATE_PREFIX } from "./update-plan.mjs";

export const CRON_KEY = `${STATE_PREFIX}cron-day.json`;

/** `{ body: { checked } }`; `fields.scheduled_ms` is the cron run's scheduled time, which names the UTC day. */
export async function cron(c) {
  const at = c.fields.scheduled_ms;
  if (!Number.isSafeInteger(at) || at < 0) return { error: "internal", detail: "update cron: no scheduled time" };
  const day = new Date(at).toISOString().slice(0, 10);
  const bucket = c.env.MEDIA;
  const mark = await bucket.get(CRON_KEY);
  if (mark && (await mark.json().catch(() => null))?.day === day) return { body: { checked: false } };
  // Only the run that still sees the mark it read may write the new one.
  const won = await bucket.put(CRON_KEY, JSON.stringify({ day }), { onlyIf: mark ? { etagMatches: mark.etag } : new Headers({ "if-none-match": "*" }) });
  if (won === null) return { body: { checked: false } };
  try {
    await latest(c, true);
  } catch (e) {
    if (!(e instanceof Unreachable)) throw e;
    console.error(`${c.log} update: daily check: GitHub unreachable: ${e.message}`);
    // The wasm logs it for the owner (system log); the day stays marked, tomorrow tries again.
    return { error: "github_unreachable", detail: e.message };
  }
  return { body: { checked: true } };
}
