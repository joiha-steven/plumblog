/** The media screen's pure parts: filters, paging, who may delete, how sizes read. No DOM. */

import type { MediaItem, MediaPage } from "../api/client";
import type { Role } from "../api/model.gen";
import { MEDIA_UPLOAD_MAX_BYTES, PERMISSION_ROLES } from "../api/model.gen";
import { pickWidths } from "../encode/plan";
import { clock, resetPhrase, unitText } from "../units";

export { FILTERS, type Filter, PAGE, filterOf, queryFor } from "./query";
export * from "./kinds";

/** `items` plus a page's items, skipping any already shown (an item can slide across a page edge). */
export function mergePage(items: readonly MediaItem[], page: MediaPage): MediaItem[] {
  const seen = new Set(items.map((m) => m.id));
  return [...items, ...page.media.filter((m) => !seen.has(m.id))];
}

/**
 * Whether the delete button is offered: the uploader, or a role with `media.delete_any`. The
 * server decides in the end; this only keeps the button away from people it would refuse.
 */
export function canDelete(m: Pick<MediaItem, "uploaded_by">, me: { id: number; role: Role }): boolean {
  return m.uploaded_by === me.id || PERMISSION_ROLES["media.delete_any"].includes(me.role);
}

/** Width asked of the stored sizes for a tile: at most about 240 CSS px, shown at up to 2x density. */
export const TILE_PX = 480;
/** Tiles loaded first: two rows on a phone, the first row on a wide screen. */
export const FIRST_TILES = 4;

/**
 * The address of a stored WebP size at least `want` pixels wide (the widest when none is), for
 * screens that show the picture small: the original can be several megabytes, and a grid of them
 * is what made the library slow on a phone. The original when no size is stored yet.
 */
export function sizedSrc(m: Pick<MediaItem, "src" | "variants">, want: number): string {
  const webp = (m.variants ?? []).filter((v) => v.mime === "image/webp" && v.key).sort((a, b) => a.width - b.width);
  const pick = webp.find((v) => v.width >= want) ?? webp[webp.length - 1];
  if (!pick?.key) return m.src;
  // Sizes are served next to the original: `/media/<id>/` plus the last part of their key.
  return m.src.slice(0, m.src.lastIndexOf("/") + 1) + pick.key.slice(pick.key.lastIndexOf("/") + 1);
}

/** The file name from `/media/<id>/<name>`. */
export function nameOf(src: string): string {
  const last = src.slice(src.lastIndexOf("/") + 1);
  try {
    return decodeURIComponent(last);
  } catch {
    return last;
  }
}

/** A picture is the only kind with pixels (width and height are null for the others). */
export const isPicture = (m: Pick<MediaItem, "kind">): boolean => m.kind === "picture";

/** 1536 as "1.5 kB" in the page language (1024-based, as file managers show it); number and unit stay on one line. */
export function formatBytes(bytes: number, locale: string): string {
  const units = ["byte", "kilobyte", "megabyte", "gigabyte"] as const;
  let n = bytes;
  let i = 0;
  while (n >= 1024 && i < units.length - 1) {
    n /= 1024;
    i++;
  }
  // Bytes spelled out ("1 byte", "509 bytes"): the short form has no plural in English.
  return unitText(n, units[i] ?? "byte", locale, { maximumFractionDigits: i === 0 ? 0 : 1, ...(i === 0 ? { unitDisplay: "long" } : {}) });
}

/** `1200x800` with the multiplication sign (\u00d7); empty for a file or video, which has none. */
export const dimensions = (m: Pick<MediaItem, "width" | "height">): string => (m.width === null || m.height === null ? "" : `${m.width}\u00d7${m.height}`);

// ---- upload ---------------------------------------------------------------------------

/** The picture types, for the editor's cover and paste uploads; the library takes every type of `MEDIA_TYPES`. */
export const UPLOAD_TYPES = ["image/avif", "image/webp", "image/jpeg", "image/png", "image/gif"] as const;
export const UPLOAD_MAX_BYTES = MEDIA_UPLOAD_MAX_BYTES;
/** Files in flight at once; the rest wait their turn. */
export const UPLOAD_PARALLEL = 2;

/** Whether the upload controls are offered: the API's `media.upload` permission. */
export const canUpload = (me: { role: Role }): boolean => PERMISSION_ROLES["media.upload"].includes(me.role);

/** Why a picture is not sent at all, or null when it may go (the editor's cover and paste uploads). */
export function refuseFile(f: Pick<File, "type" | "size">): "type" | "size" | null {
  if (!(UPLOAD_TYPES as readonly string[]).includes(f.type)) return "type";
  return f.size > UPLOAD_MAX_BYTES ? "size" : null;
}

/** Lowercase hex of a digest, the form the API's `sha256` takes. */
export const toHex = (bytes: ArrayBuffer): string => [...new Uint8Array(bytes)].map((b) => b.toString(16).padStart(2, "0")).join("");

/** Hex SHA-256 of a file's bytes; undefined where the browser has no `crypto.subtle` (the upload then goes without it). */
export async function sha256Of(file: Blob): Promise<string | undefined> {
  if (!globalThis.crypto?.subtle) return undefined;
  return toHex(await crypto.subtle.digest("SHA-256", await file.arrayBuffer()));
}

/** How a failed upload reads to the writer; the screen turns each into its own words. */
export type UploadFault = "too_heavy" | "scrub" | "type_refused" | "anonymity" | "unreadable" | "too_big" | "offline" | "outdated" | "forbidden" | "refused" | "daily_quota" | "db_limit" | "rate_limited" | "failed";
/** The largest upload the Worker read on the Free plan without ever running out of CPU (issue #347). */
export const FREE_PLAN_READ_BYTES = 8_000_000;
export function faultOf(e: { code: string; status: number; field?: string }, bytes = 0): UploadFault {
  // Cloudflare's own error page, not the blog's answer: the Worker was stopped while reading a large body.
  if (e.code === "bad_response" && (e.status === 503 || e.status === 500) && bytes > FREE_PLAN_READ_BYTES) return "too_heavy";
  if (e.code === "network") return "offline";
  if (e.code === "media.type_refused") return "type_refused";
  if (e.code === "media.anonymity_files") return "anonymity";
  if (e.code === "outdated") return "outdated";
  if (e.code === "media.daily_quota") return "daily_quota";
  if (e.code === "store.daily_limit") return "db_limit";
  if (e.code === "api.rate_limited") return "rate_limited";
  if (e.code === "api.body_too_large") return "too_big";
  if (e.code === "auth.forbidden") return "forbidden";
  // The browser could not take the location off a big picture, and the server cannot either.
  if (e.code === "input.invalid" && e.status === 0 && e.field === "scrub") return "scrub";
  // Status 0 is the client's own check: the browser could not read the picture.
  if (e.code === "input.invalid") return e.status === 0 ? "unreadable" : "refused";
  return "failed";
}

/** The size advice is about the Free plan: a paid blog gets the plain failure. The plan is read only then; unread counts as Free. */
export async function faultFor(api: { call: (method: "GET", path: string) => Promise<unknown> }, e: { code: string; status: number; field?: string }, bytes: number): Promise<UploadFault> {
  const fault = faultOf(e, bytes);
  if (fault !== "too_heavy") return fault;
  const r = (await api.call("GET", "/api/v1/settings")) as { ok: boolean; value?: { settings?: Record<string, unknown> } };
  return r.ok && r.value?.settings?.["cloudflare_plan"] === "paid" ? "failed" : fault;
}

const GIB = 2 ** 30;
const MIB = 2 ** 20;

/** A size in the admin's language: whole MB below 1 GB, else GB with one decimal ("2 GB", "0.1 GB"); number and unit on one line. */
export function sizeText(bytes: number, lang: string): string {
  if (bytes < GIB) return unitText(bytes / MIB, "megabyte", lang, { maximumFractionDigits: 0 });
  return unitText(bytes / GIB, "gigabyte", lang, { maximumFractionDigits: 1 });
}

/** The next 00:00 UTC after `now` (ms), when the daily cap starts over. */
export const nextResetAt = (now: number): number => (Math.floor(now / 86_400_000) + 1) * 86_400_000;

/**
 * The reset as one unbreakable phrase, local time then UTC ("07:00 (00:00 UTC)"), plus the UTC time
 * alone. The messages take `{time}` whole, so no translation can let the line break before "(".
 * `timeZone` is for tests, the reader's own by default.
 */
export function resetTimes(resetsAt: number, lang: string, timeZone?: string): { time: string; utc: string } {
  return { time: resetPhrase(resetsAt, lang, timeZone), utc: clock(resetsAt, lang, "UTC") };
}

/**
 * The locale message (`admin.media.<key>`) and values for an upload refused by the daily cap:
 * `up_daily_quota_off` when the limit is 0, `up_daily_quota` when nothing is left today, `up_daily_quota_over` when the picture is bigger
 * than what is left, `up_daily_quota_short` when the server's answer lacks the numbers (then the
 * reset is the next 00:00 UTC after `now`). `timeZone` is for tests.
 */
export function quotaMessage(
  e: { limit_bytes?: number; left_bytes?: number; resets_at?: number },
  lang: string,
  now: number,
  timeZone?: string,
): { key: "up_daily_quota" | "up_daily_quota_over" | "up_daily_quota_off" | "up_daily_quota_short"; args: Record<string, string> } {
  // A limit of 0 is uploads turned off: no reset time, since it does not open at 00:00 UTC.
  if (e.limit_bytes === 0) return { key: "up_daily_quota_off", args: {} };
  if (e.limit_bytes === undefined || e.left_bytes === undefined || e.resets_at === undefined) return { key: "up_daily_quota_short", args: resetTimes(nextResetAt(now), lang, timeZone) };
  const args = { limit: sizeText(e.limit_bytes, lang), left: sizeText(e.left_bytes, lang), ...resetTimes(e.resets_at, lang, timeZone) };
  return { key: e.left_bytes > 0 ? "up_daily_quota_over" : "up_daily_quota", args };
}

/** Which single message a picture's sizes end with; each is the locale key `admin.media.up_sizes_<note>`. */
export type SizesNote = "cancelled" | "store" | "none" | "big" | "slow" | "unreadable" | "no_avif" | "some";

/**
 * The one message for a finished sizes run, or null when every size was made and stored.
 * Order: a cancel, then a size the server would not take, then nothing made, then a partial run.
 */
export function sizesNote(r: { cancelled: boolean; storeFailed: boolean; made: number; skipped: readonly { reason: string; mime?: string }[] }): SizesNote | null {
  // A cancel after some sizes were stored must not claim there are none.
  if (r.cancelled) return r.made > 0 ? "some" : "cancelled";
  if (r.storeFailed) return "store";
  if (r.made === 0) {
    switch (r.skipped[0]?.reason) {
      case "too_large":
        return "big";
      case "timeout":
        return "slow";
      case "decode_failed":
        return "unreadable";
      default:
        return "none";
    }
  }
  if (!r.skipped.length) return null;
  return r.skipped.every((s) => s.mime === "image/avif") ? "no_avif" : "some";
}

/** First in, first out, at most `limit` jobs running; `count` is how many run or wait. */
export class Pool {
  private running = 0;
  private readonly waiting: (() => Promise<void>)[] = [];
  constructor(private readonly limit: number) {}
  /** Jobs running or waiting. */
  get count(): number {
    return this.running + this.waiting.length;
  }
  get idle(): boolean {
    return this.count === 0;
  }
  add(job: () => Promise<void>): void {
    this.waiting.push(job);
    this.pump();
  }
  private pump(): void {
    while (this.running < this.limit) {
      const job = this.waiting.shift();
      if (!job) return;
      this.running++;
      // A job that throws must not stall the queue; its own code reports its failure.
      void job()
        .catch((e: unknown) => console.error("admin media: an upload job threw", e))
        .finally(() => {
          this.running--;
          this.pump();
        });
    }
  }
}

// ---- sizes for pictures stored before the encoder (the backfill) -----------------------

/** Items asked per request while looking for pictures without sizes (the API's largest page). */
export const SCAN_PAGE = 100;

/** The sizes `makeVariants` makes for a picture `width` wide: each width it picks, in AVIF and in WebP. */
const expectedSizes = (width: number): string[] => pickWidths(width).flatMap((w) => [`image/avif ${w}`, `image/webp ${w}`]);

/**
 * Whether a picture is missing any of its sizes: none at all, or a set left part-way (a stop, a
 * failed store, a cancelled upload). A JPEG or AVIF may be stored in header order while the encoder
 * works in display order (EXIF turn); a stored size whose shape matches the turned picture says so,
 * and then the sizes are counted for the turned width.
 */
export function lacksSizes(m: Pick<MediaItem, "kind" | "variants" | "width" | "height">): boolean {
  // A file or video has no pixels (the server answers null) and never gets sizes.
  const { width, height } = m;
  if (m.kind !== "picture" || width === null || height === null) return false;
  const list = m.variants ?? [];
  if (list.length === 0) return true;
  const fits = (v: { width: number; height?: number }, w: number, h: number): boolean => v.height !== undefined && Math.abs(v.height * w - v.width * h) <= w;
  const turned = list.some((v) => !fits(v, width, height) && fits(v, height, width));
  const have = new Set(list.map((v) => `${v.mime} ${v.width}`));
  return !expectedSizes(turned ? height : width).every((k) => have.has(k));
}

/**
 * Splits the pictures that lack sizes into those this person may add sizes to (the server's rule
 * is the delete rule: the uploader, or `media.delete_any`) and those that are someone else's.
 */
export function planBackfill<T extends Pick<MediaItem, "kind" | "uploaded_by" | "variants" | "width" | "height">>(items: readonly T[], me: { id: number; role: Role }): { todo: T[]; notYours: number } {
  const todo: T[] = [];
  let notYours = 0;
  for (const m of items) {
    if (!lacksSizes(m)) continue;
    if (canDelete(m, me)) todo.push(m);
    else notYours++;
  }
  return { todo, notYours };
}

/** What ends a whole run at once: the session is gone, or the blog cannot be reached. */
export type BackfillHalt = "session" | "offline" | "outdated" | "daily_quota" | "uploads_off" | "db_limit";

/** The run-ending reason for an API error, or null when only that picture is affected. */
export function haltOf(e: { code: string; limit_bytes?: number }): BackfillHalt | null {
  if (e.code === "auth.unauthenticated") return "session";
  if (e.code === "network") return "offline";
  if (e.code === "outdated") return "outdated";
  // D1 refuses every query until 00:00 UTC, so every further picture would fail the same way.
  if (e.code === "store.daily_limit") return "db_limit";
  // Every further size would be refused too, until 00:00 UTC.
  if (e.code !== "media.daily_quota") return null;
  return e.limit_bytes === 0 ? "uploads_off" : "daily_quota";
}

/** A backfill step that ends the whole run. */
export type HaltStep = `halt_${BackfillHalt}`;
const HALT_STEPS: Record<HaltStep, BackfillHalt> = { halt_session: "session", halt_offline: "offline", halt_outdated: "outdated", halt_daily_quota: "daily_quota", halt_uploads_off: "uploads_off", halt_db_limit: "db_limit" };
export const isHaltStep = (s: string): s is HaltStep => Object.hasOwn(HALT_STEPS, s);
export const haltOfStep = (s: HaltStep): BackfillHalt => HALT_STEPS[s];

/** Why one picture's sizes failed in a backfill; each is the locale key `admin.media.bf_why_<why>`. */
export type BackfillWhy = "original" | "store" | "none" | "big" | "slow" | "unreadable";

/**
 * How one picture ended: "done" when at least one size is stored (a missing AVIF or a partial
 * set still serves, and the picture is not asked for again), else why not. A cancel is not an outcome.
 */
export function backfillOutcome(r: { storeFailed: boolean; made: number; skipped: readonly { reason: string; mime?: string }[] }): "done" | BackfillWhy {
  const note = sizesNote({ cancelled: false, ...r });
  if (r.made > 0 && !r.storeFailed) return "done";
  if (note === "store" || note === "none" || note === "big" || note === "slow" || note === "unreadable") return note;
  return "done";
}
