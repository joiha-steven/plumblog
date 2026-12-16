
import { latest, Unreachable } from "./update-github.mjs";
import { STATE_PREFIX } from "./update-plan.mjs";

export const CRON_KEY = `${STATE_PREFIX}cron-day.json`;

export async function cron(c) {
  const at = c.fields.scheduled_ms;
  if (!Number.isSafeInteger(at) || at < 0) return { error: "internal", detail: "update cron: no scheduled time" };
  const day = new Date(at).toISOString().slice(0, 10);
  const bucket = c.env.MEDIA;
  const mark = await bucket.get(CRON_KEY);
  if (mark && (await mark.json().catch(() => null))?.day === day) return { body: { checked: false } };
  const won = await bucket.put(CRON_KEY, JSON.stringify({ day }), { onlyIf: mark ? { etagMatches: mark.etag } : new Headers({ "if-none-match": "*" }) });
  if (won === null) return { body: { checked: false } };
  try {
    await latest(c, true);
  } catch (e) {
    if (!(e instanceof Unreachable)) throw e;
    console.error(`${c.log} update: daily check: GitHub unreachable: ${e.message}`);
    return { error: "github_unreachable", detail: e.message };
  }
  return { body: { checked: true } };
}
