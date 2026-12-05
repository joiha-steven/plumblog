/** Pure parts of Settings > Webhooks: no DOM, tested by tools/admin-test/webhooks.test.mjs. */

import type { ApiError } from "../api/client";
import { WEBHOOK_EVENTS, type Webhook, type WebhookDelivery, type WebhookEvent } from "../api/model.gen";

export const EVENTS: readonly WebhookEvent[] = WEBHOOK_EVENTS;

/** What went wrong, as the screen needs it: where to say it and which words to use. */
export type Fault = "url" | "events" | "key" | "limit" | "network" | "forbidden" | "gone" | "input" | "other";

/** Any code the screen does not know falls to `other`, which shows the code, so a new server code is still readable. */
export function classify(e: ApiError): Fault {
  if (e.code === "network") return "network";
  if (e.code === "auth.forbidden") return "forbidden";
  if (e.code === "webhook.url_blocked") return "url";
  if (e.code === "webhook.key_invalid") return "key";
  if (e.code === "webhook.limit_reached") return "limit";
  if (e.code === "input.invalid") return e.field === "events" ? "events" : e.field === "url" ? "url" : "input";
  if (e.status === 404) return "gone";
  return "other";
}

/** Faults that belong under a field; the rest go in the form's alert. */
export const fieldOf = (f: Fault): "url" | "events" | undefined => (f === "url" || f === "events" ? f : undefined);

/** The address as typed, trimmed. The server decides what is allowed; this only catches an empty box. */
export const cleanUrl = (raw: string): string => raw.trim();

/** The chosen events in the API's own order, so the same choice always sends the same body. */
export const pickEvents = (chosen: ReadonlySet<WebhookEvent>): WebhookEvent[] => EVENTS.filter((e) => chosen.has(e));

/** Newest first. */
export const newestFirst = <T extends Webhook>(all: readonly T[]): T[] => [...all].sort((a, b) => b.created_at - a.created_at || b.id - a.id);

/** The host of an address for sentences; the whole text when it does not parse. */
export function hostOf(url: string): string {
  try {
    return new URL(url).host || url;
  } catch {
    return url;
  }
}

/**
 * The port of an https address that names one other than 443, else null. The server sends only to
 * 443 (decision 2026-12-03-webhook-port-443-only), so such a webhook, saved before that rule, is
 * refused at every send; the row says so. `URL` drops an explicit 443, the https default.
 */
export function refusedPort(url: string): string | null {
  try {
    const u = new URL(url);
    return u.protocol === "https:" && u.port !== "" ? u.port : null;
  } catch {
    return null;
  }
}

/** The address with its port removed (so https's 443); null when it does not parse or names none. */
export function withoutPort(url: string): string | null {
  try {
    const u = new URL(url);
    if (u.protocol !== "https:" || u.port === "") return null;
    u.port = "";
    return u.toString();
  } catch {
    return null;
  }
}

/** Which sentence says how the last delivery stands. A retry with neither status nor error is the first attempt, still in flight. */
export type Last = "none" | "waiting" | "sending" | "delivered" | "delivered_status" | "retrying" | "failed";

export function lastKind(d: WebhookDelivery | null): Last {
  if (d === null) return "none";
  switch (d.state) {
    case "waiting":
      return "waiting";
    case "delivered":
      return d.status === null ? "delivered" : "delivered_status";
    case "retrying":
      return d.status === null && d.error === null ? "sending" : "retrying";
    case "failed":
      return "failed";
  }
}
