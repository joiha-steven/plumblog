/**
 * The library's types: what a file is by its type or extension, what it is called and drawn as, and what is
 * refused before sending. Everything here is a function or a plain table, so a screen that imports only a
 * little of `logic.ts` (the editor) does not carry it.
 */

import { MEDIA_UPLOAD_MAX_BYTES } from "../api/model.gen";
import { MEDIA_TYPES as ALL_TYPES } from "../api/media-types.gen";

/** The types a person may pick: the server refuses a declared `application/octet-stream` (it is what a picture over 20 MiB is stored as, never an upload type). */
const MEDIA_TYPES = ALL_TYPES.filter((ty) => ty.mime !== "application/octet-stream");

/** The accepted type of a file: its own type when the library takes it, else the one its extension names. */
export function mimeOf(f: Pick<File, "type" | "name">): string | null {
  const own = MEDIA_TYPES.find((ty) => ty.mime === f.type);
  if (own) return own.mime;
  const dot = f.name.lastIndexOf(".");
  const ext = dot < 0 ? "" : f.name.slice(dot + 1).toLowerCase();
  return MEDIA_TYPES.find((ty) => ty.ext === (ext === "jpeg" ? "jpg" : ext))?.mime ?? null;
}

/** Whether the library takes this file as a picture (by its type or extension): the only kind that is scrubbed in the browser or has pixels to read. */
export const isPictureFile = (f: Pick<File, "type" | "name">): boolean => MEDIA_TYPES.find((ty) => ty.mime === mimeOf(f))?.kind === "picture";

/** The mime a picture over 20 MiB is stored under: a file, so its label comes from its name. */
const STORED_BIG = "application/octet-stream";

/** `image/avif` as `AVIF`, `application/pdf` as `PDF` (the extension the server stores it under); a big picture stored as a file, by its name (`.jpg` as `JPEG`). */
export const kindOf = (mime: string, name = ""): string => {
  if (mime === STORED_BIG) {
    const ext = name.slice(name.lastIndexOf(".") + 1).toLowerCase();
    return name.includes(".") && ext ? (ext === "jpg" ? "JPEG" : ext.toUpperCase()) : "FILE";
  }
  const known = MEDIA_TYPES.find((ty) => ty.mime === mime);
  if (known && known.kind !== "picture") return known.ext.toUpperCase();
  return mime.replace(/^image\//, "").replace(/\+.*$/, "").toUpperCase();
};

/** The admin icon a tile and card draw for a type (the table's group, mapped onto the icon set). */
const ICONS: Readonly<Record<string, "posts" | "sheet" | "slide" | "archive" | "video" | "media" | "pages">> = { document: "posts", sheet: "sheet", slide: "slide", archive: "archive", video: "video", design: "media", text: "pages" };
export const iconOf = (mime: string): "posts" | "sheet" | "slide" | "archive" | "video" | "media" | "pages" => mime === STORED_BIG ? "media" : (ICONS[MEDIA_TYPES.find((ty) => ty.mime === mime)?.icon ?? ""] ?? "posts");

/** The library's file picker: every accepted type and its extension (browsers give no type for 7z, RAR or PSD). */
export const mediaAccept = (): string => [...MEDIA_TYPES.flatMap((ty) => [ty.mime, `.${ty.ext}`]), ".jpeg"].join(",");

const MIB = 1024 * 1024;

/** The most a file of this type may weigh, in bytes: the type's own cap, never above the upload cap. */
export const capOf = (mime: string | null): number => Math.min(MEDIA_TYPES.find((ty) => ty.mime === mime)?.cap ?? MEDIA_UPLOAD_MAX_BYTES, MEDIA_UPLOAD_MAX_BYTES);

/** The cap as the number the "too big" message names (MB). */
export const capMb = (mime: string | null): string => String(Math.round(capOf(mime) / MIB));

/** The upload cap for the server's own "too big" answer, which does not say which type. */
export const uploadMaxMb = (): string => String(Math.round(MEDIA_UPLOAD_MAX_BYTES / MIB));

/** Over the single upload's cap: such a file goes in parts (its own check against the largest file is the server's setting, read when it starts). */
export const isLarge = (f: Pick<File, "size">): boolean => f.size > MEDIA_UPLOAD_MAX_BYTES;

/**
 * Why a file is not sent to the library at all, or null when it may go (the server still sniffs it).
 * A type with its own cap (text) keeps it; any other file over the upload cap is not refused here.
 */
export function refuseMedia(f: Pick<File, "type" | "name" | "size">): "type" | "size" | null {
  const ty = MEDIA_TYPES.find((x) => x.mime === mimeOf(f));
  if (!ty) return "type";
  if (ty.cap === null) return null;
  return f.size > capOf(ty.mime) ? "size" : null;
}

/** The largest-file limit as the message names it, in MB. */
export const mbText = (bytes: number): string => String(Math.round(bytes / MIB));
