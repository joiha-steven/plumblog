/**
 * The site's time zone as the admin knows it (`site_timezone`), for dates in the post list, which
 * is in the shell. None: this browser's, which the clock code (zone-clock.ts, loaded with the
 * editor) works out with Intl; it is never sent or stored.
 */

import type { Api } from "./api/client";

let site: string | undefined;
let read: Promise<void> | undefined;

/** The site's zone, undefined while it has none or this browser does not know the name. */
export const siteZone = (): string | undefined => site;

export const setSiteZone = (z: unknown): void => {
  try {
    if (typeof z === "string" && z) new Intl.DateTimeFormat("en", { timeZone: z });
    site = typeof z === "string" && z ? z : undefined;
  } catch {
    site = undefined;
  }
};

/** Reads it once; a failed read is tried again by the next call. */
export const loadSiteZone = (api: Api): Promise<void> =>
  (read ??= api.call<{ settings: Record<string, unknown> }>("GET", "/api/v1/settings").then((r) => {
    if (r.ok) setSiteZone(r.value.settings?.["site_timezone"]);
    else read = undefined;
  }));
