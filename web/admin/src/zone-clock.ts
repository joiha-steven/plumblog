/**
 * Wall time and instants in the zone the admin uses (zone.ts): a `datetime-local` value to a time
 * and back, and the offset to say next to a time. Wall time to instant follows the Worker's rule
 * (`plumblog_model::zone`): a time that does not exist (clocks go forward) moves forward by the
 * gap, a time that happens twice is the earlier.
 */

import { setSiteZone, siteZone } from "./zone";

export { loadSiteZone, lostZone, setSiteZone } from "./zone";

/** This browser's zone, "UTC" when it will not say. */
export const browserZone = (): string => {
  try {
    return new Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
  } catch {
    return "UTC";
  }
};

/** Whether the site has its own zone. */
export const hasSiteZone = (): boolean => siteZone() !== undefined;

/** The zone in use: the site's, else this browser's. */
export const activeZone = (): string => siteZone() ?? browserZone();

const MIN = 60_000;
const DAY = 86_400_000;

const formats = new Map<string, Intl.DateTimeFormat | null>();
const build = (timeZone: string): Intl.DateTimeFormat => new Intl.DateTimeFormat("en-US", { timeZone, hourCycle: "h23", year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit" });
/** The formatter for `zone`, null when this browser cannot format it (Safari lacks legacy names like CST6CDT). */
const formatter = (zone: string): Intl.DateTimeFormat | null => {
  let f = formats.get(zone);
  if (f === undefined) {
    try {
      f = build(zone);
    } catch {
      f = null;
    }
    formats.set(zone, f);
  }
  return f;
};
const warned = new Set<string>();
/** Never throws: a zone this browser cannot format counts as UTC, with one warning naming it. */
const wall = (zone: string): Intl.DateTimeFormat => {
  const f = formatter(zone);
  if (f) return f;
  if (!warned.has(zone)) {
    warned.add(zone);
    console.warn(`admin: this browser cannot format the time zone ${zone}; using UTC`);
  }
  return formatter("UTC") ?? build("UTC");
};

/** The zone's wall clock at `ms`, as ms since the epoch read as UTC. */
const clock = (ms: number, zone: string): number => {
  const p: Record<string, number> = {};
  for (const x of wall(zone).formatToParts(ms)) if (x.type !== "literal") p[x.type] = Number(x.value);
  return Date.UTC(p["year"] ?? 1970, (p["month"] ?? 1) - 1, p["day"] ?? 1, p["hour"] ?? 0, p["minute"] ?? 0, p["second"] ?? 0);
};

/** Milliseconds east of UTC at `ms` in `zone`. */
export const offsetAt = (ms: number, zone = activeZone()): number => clock(ms, zone) - Math.floor(ms / 1000) * 1000;

/** A `datetime-local` value ("2026-12-31T14:05") for the instant `ms`, in the zone in use. */
export const localValue = (ms: number, zone = activeZone()): string => new Date(clock(ms, zone)).toISOString().slice(0, 16);

/** The instant of a `datetime-local` value read in the zone in use; NaN for none or a bad one. */
export const atMs = (v: string, zone = activeZone()): number => {
  const m = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})$/.exec(v);
  if (!m) return Number.NaN;
  const local = Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3]), Number(m[4]), Number(m[5]));
  const before = offsetAt(local - DAY, zone);
  const after = offsetAt(local + DAY, zone);
  const a = local - before;
  const b = local - after;
  const fitsA = offsetAt(a, zone) === before;
  const fitsB = offsetAt(b, zone) === after;
  return fitsA && fitsB ? Math.min(a, b) : !fitsA && fitsB ? b : a;
};

/** "UTC+7", "UTC-3:30", "UTC" at the instant `ms` in the zone in use. */
export const offsetText = (ms: number, zone = activeZone()): string => {
  const mins = Math.round(offsetAt(ms, zone) / MIN);
  if (mins === 0) return "UTC";
  const a = Math.abs(mins);
  return `UTC${mins < 0 ? "-" : "+"}${Math.floor(a / 60)}${a % 60 ? `:${String(a % 60).padStart(2, "0")}` : ""}`;
};

/** The place part of an IANA name as people say it: "Asia/Ho_Chi_Minh" is "Ho Chi Minh". */
export const zoneCity = (id: string): string => (id.split("/").pop() ?? id).replaceAll("_", " ");

/**
 * A zone as people read it, with its offset at `ms`: "Ho Chi Minh (UTC+7)". The name alone when it
 * already is that offset ("UTC", not "UTC (UTC)"), or when this browser cannot format the zone.
 */
export const zoneNice = (id: string, ms = Date.now()): string => {
  const city = zoneCity(id);
  const off = formatter(id) ? offsetText(ms, id) : city;
  return off === city ? city : `${city} (${off})`;
};

/** The zone in use named at the instant `ms`: "Ho Chi Minh (UTC+7)". */
export const zoneLabel = (ms: number): string => zoneNice(activeZone(), ms);
