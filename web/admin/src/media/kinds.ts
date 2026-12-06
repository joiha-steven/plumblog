/**
 * The library's types: what a file is by its type or extension, what it is called and drawn as, and what is
 * refused before sending. Everything here is a function or a plain table, so a screen that imports only a
 * little of `logic.ts` (the editor) does not carry it.
 */

import { MEDIA_TYPES } from "../api/media-types.gen";

/** The accepted type of a file: its own type when the library takes it, else the one its extension names. */
export function mimeOf(f: Pick<File, "type" | "name">): string | null {
  const own = MEDIA_TYPES.find((ty) => ty.mime === f.type);
  if (own) return own.mime;
  const dot = f.name.lastIndexOf(".");
  const ext = dot < 0 ? "" : f.name.slice(dot + 1).toLowerCase();
  return MEDIA_TYPES.find((ty) => ty.ext === (ext === "jpeg" ? "jpg" : ext))?.mime ?? null;
}

/** `image/avif` as `AVIF`, `application/pdf` as `PDF` (the extension the server stores it under). */
export const kindOf = (mime: string): string => {
  const known = MEDIA_TYPES.find((ty) => ty.mime === mime);
  if (known && known.kind !== "picture") return known.ext.toUpperCase();
  return mime.replace(/^image\//, "").replace(/\+.*$/, "").toUpperCase();
};

/** The tile and card icon group of an item (document, sheet, slide, archive, video, design, text). */
export const iconOf = (mime: string): string => MEDIA_TYPES.find((ty) => ty.mime === mime)?.icon ?? "document";

/** The library's file picker: every accepted type and its extension (browsers give no type for 7z, RAR or PSD). */
export const mediaAccept = (): string => [...MEDIA_TYPES.flatMap((ty) => [ty.mime, `.${ty.ext}`]), ".jpeg"].join(",");

const MAX_BYTES = 20 * 1024 * 1024;

/** Why a file is not sent to the library at all, or null when it may go (the server still sniffs it). */
export function refuseMedia(f: Pick<File, "type" | "name" | "size">): "type" | "size" | null {
  const ty = MEDIA_TYPES.find((x) => x.mime === mimeOf(f));
  if (!ty) return "type";
  return f.size > Math.min(ty.cap ?? MAX_BYTES, MAX_BYTES) ? "size" : null;
}
