/**
 * The PNG icons of an owner's `site_icon` (apple-touch-icon 180, manifest 192 and 512), drawn here on a
 * canvas because the Worker has no font or rasterizer (docs/ARCHITECTURE.md, Installable web
 * apps). The Worker says what to draw and which sizes are stale; each upload carries the inputs
 * hash it was drawn from, and the reader links a size only while that hash is current.
 * Lazy: only the settings chunks import it, never the shell.
 */

import type { Api, ApiError } from "./api/client";

interface IconSize {
  size: number;
  fresh: boolean;
  /** The owner's `site_icon` URL (without one every size is fresh: nothing to draw). */
  src: string;
  /** The color under the icon (180 only: iOS fills transparency with black), else null. */
  plate: string | null;
}

interface IconStatus {
  hash: string;
  sizes: IconSize[];
}

function isSize(v: unknown): v is IconSize {
  if (typeof v !== "object" || v === null) return false;
  const o = v as Record<string, unknown>;
  return typeof o.size === "number" && typeof o.fresh === "boolean" && typeof o.src === "string" && (o.plate === null || typeof o.plate === "string");
}

/** A drawing that failed, with the message the owner sees. */
class DrawError extends Error {
  constructor(
    readonly crossOrigin: boolean,
    detail: string,
  ) {
    super(detail);
  }
}

/** Saves in a row run one after another, so each draws from the inputs its save left. */
let queue: Promise<unknown> = Promise.resolve();

/** Why a sync failed, for the settings status line: the browser refused to read the theme's colors, or an error code. */
export type IconsFailure = { cross: true } | { code: string; err?: ApiError };

/**
 * Draws and uploads every stale size; nothing when all are current. Resolves to why it failed
 * (settings.ts words it; no i18n import here, which would split i18n out of the shell's chunk
 * now that this module is lazy), or undefined on success. Never throws; failures go to the console.
 */
export function syncIcons(api: Api): Promise<IconsFailure | undefined> {
  // Anything sync did not foresee still ends as a message, never an unhandled rejection.
  const run = queue.then(() => sync(api)).catch((e: unknown) => {
    console.error("icons: sync failed unexpectedly", e);
    return { code: "unexpected" };
  });
  queue = run;
  return run;
}

async function sync(api: Api): Promise<IconsFailure | undefined> {
  const st = await api.call<IconStatus>("GET", "/api/v1/site/icons");
  if (!st.ok) {
    console.error(`icons: GET /api/v1/site/icons failed: ${st.error.code} (${st.error.status})`);
    return { code: st.error.code, err: st.error };
  }
  const { hash, sizes } = st.value ?? {};
  // An answer of another shape (an older Worker, a proxy) is a failure, not a throw.
  if (typeof hash !== "string" || !/^[0-9a-f]{64}$/.test(hash) || !Array.isArray(sizes)) {
    console.error("icons: GET /api/v1/site/icons: not a status answer", st.value);
    return { code: "bad_response" };
  }
  for (const s of sizes as unknown[]) {
    if (!isSize(s)) {
      console.error("icons: GET /api/v1/site/icons: not a size entry", s);
      return { code: "bad_response" };
    }
  }
  // Each stale size is drawn and uploaded at once, side by side: one after another they were a
  // chain of up to six requests. The first failure in size order is the one reported.
  const results = await Promise.all((sizes as IconSize[]).filter((s) => !s.fresh).map((s) => upload(api, s, hash)));
  return results.find((r) => r !== undefined);
}

async function upload(api: Api, s: IconSize, hash: string): Promise<IconsFailure | undefined> {
  let png: Blob;
  try {
    png = await draw(s);
  } catch (e) {
    const cross = e instanceof DrawError && e.crossOrigin;
    console.error(`icons: drawing size=${s.size} src=${s.src} failed${cross ? " (another origin)" : ""}`, e);
    return cross ? { cross: true } : { code: "draw" };
  }
  const r = await api.putBlob(`/api/v1/site/icons/${s.size}?hash=${hash}`, png);
  if (!r.ok) {
    console.error(`icons: upload size=${s.size} src=${s.src} failed: ${r.error.code} (${r.error.status}) field=${r.error.field ?? ""}`);
    return { code: r.error.code, err: r.error };
  }
  return undefined;
}

/** `s.src` contained and centered on a `size` square, on its plate if it has one, as PNG. */
async function draw(s: IconSize): Promise<Blob> {
  const cross = new URL(s.src, location.href).origin !== location.origin;
  const img = new Image();
  // An icon on another site can only be drawn (not tainted) if it allows CORS.
  if (cross) img.crossOrigin = "anonymous";
  img.src = s.src;
  try {
    await img.decode();
  } catch (e) {
    throw new DrawError(cross, `load: ${String(e)}`);
  }
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = s.size;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new DrawError(false, "no 2d context");
  if (s.plate) {
    ctx.fillStyle = s.plate;
    ctx.fillRect(0, 0, s.size, s.size);
  }
  // An SVG without width and height may report no natural size: it is square (viewBox 512).
  const w = img.naturalWidth || s.size;
  const h = img.naturalHeight || s.size;
  const scale = Math.min(s.size / w, s.size / h);
  const dw = w * scale;
  const dh = h * scale;
  ctx.imageSmoothingQuality = "high";
  ctx.drawImage(img, (s.size - dw) / 2, (s.size - dh) / 2, dw, dh);
  const blob = await new Promise<Blob | null>((ok, fail) => {
    try {
      canvas.toBlob(ok, "image/png");
    } catch (e) {
      // A tainted canvas (another origin without CORS) refuses to export.
      fail(new DrawError(cross, `export: ${String(e)}`));
    }
  });
  if (!blob) throw new DrawError(cross, "export: no blob");
  return blob;
}
