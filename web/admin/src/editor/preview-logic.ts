/**
 * The preview's decisions that need no DOM: the device widths, the scale into the pane, the
 * remembered choice, and which messages from the frame to believe (docs/decisions/2026-12-09-exact-preview.md).
 */

export const DEVICES = ["fit", "phone", "tablet", "desktop"] as const;
export type Device = (typeof DEVICES)[number];
export type Scheme = "light" | "dark";

/**
 * The widths a reader's layout is judged at: 390 is the iPhone 14/15 CSS width (the phones most
 * readers hold; also inside every 360-430 breakpoint), 768 is a portrait tablet and the common
 * tablet breakpoint, 1440 is a laptop screen, where the reading layout is at its widest. "fit" is
 * no device: the frame is as wide as the pane, so the text is the reader's size.
 */
export const WIDTH: Record<Exclude<Device, "fit">, number> = { phone: 390, tablet: 768, desktop: 1440 };

export interface Prefs {
  device: Device;
  scheme: Scheme;
  /** The writing column's share of the split screen. */
  split: number;
}

/** The smallest scale: below it a wide device in a narrow pane is a smudge, not a preview. */
const MIN_SCALE = 0.2;

/** How much to shrink a device-wide frame to fit `avail` pixels; never enlarged. */
export function scaleFor(avail: number, device: Device): number {
  const s = device === "fit" ? 1 : avail / WIDTH[device];
  if (!(s > 0)) return 1;
  return Math.max(MIN_SCALE, Math.min(1, Math.floor(s * 1000) / 1000));
}

/** Narrowest writing column and preview the divider allows, in pixels. */
export const MIN_WRITE = 400;
export const MIN_PREVIEW = 360;

/** The writing column's width in a split `total` wide: its share, inside both minimums. */
export function splitWidth(share: number, total: number): number {
  return Math.round(Math.max(MIN_WRITE, Math.min(total - MIN_PREVIEW, share * total)));
}

export const prefsKey = (user: number): string => `pb.preview.${user}`;

function parsed(raw: string | null): Record<string, unknown> {
  try {
    const v: unknown = JSON.parse(raw ?? "null");
    return typeof v === "object" && v !== null ? (v as Record<string, unknown>) : {};
  } catch {
    return {};
  }
}

/**
 * The saved choice; anything unreadable gives the default: fit, half and half, in the system's
 * colors. The size is stored as `size`: the older `device` was written with every color switch,
 * so it says nothing about a chosen size.
 */
export function readPrefs(raw: string | null, systemDark: boolean): Prefs {
  const v = parsed(raw);
  const split = v["split"];
  return {
    device: DEVICES.find((d) => d === v["size"]) ?? "fit",
    scheme: v["scheme"] === "light" || v["scheme"] === "dark" ? v["scheme"] : systemDark ? "dark" : "light",
    split: typeof split === "number" && split > 0 && split < 1 ? split : 0.5,
  };
}

/** The stored entry with one choice changed; the others are kept as they were. */
export function writePrefs(raw: string | null, next: Partial<Prefs>): string {
  const { device, ...rest } = next;
  return JSON.stringify({ ...parsed(raw), ...rest, ...(device ? { size: device } : {}) });
}

/** Where the other side of the split should be: a source line at a height on the screen. */
export interface Place {
  /** Markdown source line, 1-based, with a fraction into its block; below 1 is above the text. */
  line: number;
  /** The screen height (client coordinates) the line sits at. */
  y: number;
  /** A line that must stay in view too: the caret's, while typing. */
  see?: number;
}

export interface FrameMessage {
  k: "ready" | "applied" | "scroll" | "script-error";
  y: number;
  m: string;
  /** The error was a storage call, which only the preview's opaque origin refuses. */
  s: boolean;
  /** The source line the reader of the preview scrolled to; only on a scroll they made. */
  line?: number;
}

/**
 * A message from the preview frame, or undefined when it is not one to believe. The frame has an
 * opaque origin, so `origin` is the string "null"; that alone proves nothing (any sandboxed
 * frame says it), so the sender must also be that frame's window and the message must carry
 * the nonce made for that frame.
 */
export function fromFrame(e: { origin: string; source: unknown; data: unknown }, frameWindow: unknown, nonce: string): FrameMessage | undefined {
  if (e.origin !== "null" || frameWindow === null || frameWindow === undefined || e.source !== frameWindow) return undefined;
  const d = e.data as Record<string, unknown> | null;
  if (typeof d !== "object" || d === null || d["pb"] !== "preview" || d["n"] !== nonce) return undefined;
  const k = d["k"];
  if (k !== "ready" && k !== "applied" && k !== "scroll" && k !== "script-error") return undefined;
  const y = typeof d["y"] === "number" && Number.isFinite(d["y"]) ? Math.max(0, d["y"]) : 0;
  const l = d["line"];
  const line = typeof l === "number" && Number.isFinite(l) ? Math.max(0, l) : undefined;
  return { k, y, m: typeof d["m"] === "string" ? d["m"].slice(0, 200) : "", s: d["s"] === true, ...(line === undefined ? {} : { line }) };
}

/** A frame's nonce: 32 hex characters from the browser's own randomness. */
export function newNonce(fill: (a: Uint8Array<ArrayBuffer>) => void = (a) => void crypto.getRandomValues(a)): string {
  const bytes = new Uint8Array(16);
  fill(bytes);
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}
