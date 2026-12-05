/**
 * The site's time zone as the admin knows it (`site_timezone`), for dates in the post list, which
 * is in the shell. None: this browser's, which the clock code (zone-clock.ts, loaded with the
 * editor) works out with Intl; it is never sent or stored.
 */

import type { Api } from "./api/client";

let site: string | undefined;
let lost: string | undefined;
let read: Promise<void> | undefined;

/** The site's zone, undefined while it has none or this browser does not know the name. */
export const siteZone = (): string | undefined => site;

/** The site's zone when this browser's Intl does not know it: times then fall back to the device's. */
export const lostZone = (): string | undefined => lost;

export const setSiteZone = (z: unknown): void => {
  lost = undefined;
  try {
    if (typeof z === "string" && z) new Intl.DateTimeFormat("en", { timeZone: z });
    site = typeof z === "string" && z ? z : undefined;
  } catch {
    site = undefined;
    lost = String(z);
    console.warn(`admin: this browser does not know the site's time zone ${lost}; times use the device's zone`);
  }
};

/** Reads it once; a failed read is tried again by the next call. */
export const loadSiteZone = (api: Api): Promise<void> =>
  (read ??= api.call<{ settings: Record<string, unknown> }>("GET", "/api/v1/settings").then((r) => {
    if (r.ok) setSiteZone(r.value.settings?.["site_timezone"]);
    else read = undefined;
  }));
