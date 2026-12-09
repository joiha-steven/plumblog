/**
 * The preview's decisions that need no DOM: the device widths, the scale into the pane, the
 * remembered choice, and which messages from the frame to believe (docs/decisions/2026-12-09-exact-preview.md).
 */

export const DEVICES = ["phone", "tablet", "desktop"] as const;
export type Device = (typeof DEVICES)[number];
export type Scheme = "light" | "dark";

/**
 * The widths a reader's layout is judged at: 390 is the iPhone 14/15 CSS width (the phones most
 * readers hold; also inside every 360-430 breakpoint), 768 is a portrait tablet and the common
 * tablet breakpoint, 1440 is a laptop screen, where the reading layout is at its widest.
 */
export const WIDTH: Record<Device, number> = { phone: 390, tablet: 768, desktop: 1440 };

export interface Prefs {
  device: Device;
  scheme: Scheme;
}

/** The smallest scale: below it a wide device in a narrow pane is a smudge, not a preview. */
const MIN_SCALE = 0.2;

/** How much to shrink a device-wide frame to fit `avail` pixels; never enlarged. */
export function scaleFor(avail: number, device: Device): number {
  const s = avail / WIDTH[device];
  if (!(s > 0)) return 1;
  return Math.max(MIN_SCALE, Math.min(1, Math.floor(s * 1000) / 1000));
}

export const prefsKey = (user: number): string => `pb.preview.${user}`;

/** The saved choice; anything unreadable gives the default: desktop, in the system's colors. */
export function readPrefs(raw: string | null, systemDark: boolean): Prefs {
  let v: Partial<Prefs> | null = null;
  try {
    v = JSON.parse(raw ?? "null") as Partial<Prefs> | null;
  } catch {
    v = null;
  }
  return {
    device: DEVICES.find((d) => d === v?.device) ?? "desktop",
    scheme: v?.scheme === "light" || v?.scheme === "dark" ? v.scheme : systemDark ? "dark" : "light",
  };
}

export interface FrameMessage {
  k: "ready" | "applied" | "scroll" | "script-error";
  y: number;
  m: string;
  /** The error was a storage call, which only the preview's opaque origin refuses. */
  s: boolean;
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
  return { k, y, m: typeof d["m"] === "string" ? d["m"].slice(0, 200) : "", s: d["s"] === true };
}

/** A frame's nonce: 32 hex characters from the browser's own randomness. */
export function newNonce(fill: (a: Uint8Array<ArrayBuffer>) => void = (a) => void crypto.getRandomValues(a)): string {
  const bytes = new Uint8Array(16);
  fill(bytes);
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}
