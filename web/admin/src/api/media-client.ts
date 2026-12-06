/**
 * The picture calls: upload, the encoded variants and the original. Its own module, loaded on
 * the first of them (`httpApi`), so the admin shell every page loads does not carry it.
 */
import type { Variant } from "../encode/protocol";
import { mimeOf } from "../media/kinds";
import { MEDIA_TYPES } from "./media-types.gen";
import { extraOf, fail, isCode, retrying, session, type Media, type MediaItem, type Progress, type Result } from "./client";

/** The picture's pixel size, as the browser decodes it; the API checks it against the file header. */
async function sizeOf(file: File): Promise<[number, number] | undefined> {
  try {
    const bmp = await createImageBitmap(file);
    const size: [number, number] = [bmp.width, bmp.height];
    bmp.close();
    return size;
  } catch (e) {
    console.error(`api: ${file.name} is not a picture this browser can read`, e);
    return undefined;
  }
}

/**
 * `POST /api/v1/media`: the file's own bytes as the body, its metadata in the query. XHR, not
 * fetch: fetch reports no upload progress.
 */
export function upload(file: File, progress: Progress, signal?: AbortSignal, sha256?: string, scrubbed?: boolean): Promise<Result<Media>> {
  return retrying(() => uploadOnce(file, progress, signal, sha256, scrubbed), signal);
}

async function uploadOnce(file: File, progress: Progress, signal?: AbortSignal, sha256?: string, scrubbed?: boolean): Promise<Result<Media>> {
  if (signal?.aborted) return fail("cancelled", 0);
  // The type the library knows the file by: its own, or the one its extension names (browsers give
  // none for 7z, RAR or PSD). The server still sniffs the bytes and refuses a file that is not it.
  const mime = mimeOf(file) ?? file.type;
  const isPicture = MEDIA_TYPES.find((ty) => ty.mime === mime)?.kind === "picture";
  // Only a picture has a pixel size, read by the browser and checked by the API against the header.
  const size = isPicture ? await sizeOf(file) : undefined;
  // Cancelled while the browser was reading the picture: nothing is sent.
  if (signal?.aborted) return fail("cancelled", 0);
  if (isPicture && !size) return fail("input.invalid", 0);
  const q = new URLSearchParams({ name: file.name, mime });
  if (size) {
    q.set("width", String(size[0]));
    q.set("height", String(size[1]));
  }
  if (sha256) q.set("sha256", sha256);
  // The bytes already lost their location here: the Worker stores them without reading them.
  if (scrubbed) q.set("scrubbed", "true");
  const path = `/api/v1/media?${q}`;
  return new Promise((resolve) => {
    const x = new XMLHttpRequest();
    x.open("POST", path);
    x.responseType = "json";
    x.setRequestHeader("accept", "application/json");
    x.upload.onprogress = (e) => {
      if (e.lengthComputable) progress(e.loaded / e.total);
    };
    x.onerror = () => {
      console.error("api: POST /api/v1/media: no response");
      resolve(fail("network", 0));
    };
    x.onload = () => {
      const body: unknown = x.response;
      // 201 for a new item, 200 for the caller's own identical one.
      if (x.status >= 200 && x.status < 300 && body && typeof (body as MediaItem).src === "string") {
        const m = body as MediaItem;
        resolve({ ok: true, value: { id: m.id, url: m.src, width: m.width, height: m.height, item: m, existing: x.status === 200 } });
        return;
      }
      const code = (body as { error?: unknown } | null)?.error;
      console.warn(`api: POST /api/v1/media: ${x.status} ${String(code)}`);
      resolve(fail(isCode(code) ? code : "bad_response", x.status, extraOf(body, x.getResponseHeader("retry-after"))));
    };
    signal?.addEventListener(
      "abort",
      () => {
        x.abort();
        resolve(fail("cancelled", 0));
      },
      { once: true },
    );
    // An abort that came before the listener existed fires no event.
    if (signal?.aborted) return resolve(fail("cancelled", 0));
    x.send(file);
  });
}

/** `POST /api/v1/media/{id}/variants`: the encoded bytes as the body, their description in the query. */
export function addVariant(id: number, v: Variant, signal: AbortSignal | undefined, ms: number): Promise<Result<MediaItem>> {
  return retrying(() => addVariantOnce(id, v, signal, ms), signal);
}

async function addVariantOnce(id: number, v: Variant, signal: AbortSignal | undefined, ms: number): Promise<Result<MediaItem>> {
  if (signal?.aborted) return fail("cancelled", 0);
  // The caller's cancel and the request bound both stop the fetch; only the first is a cancel.
  const stop = new AbortController();
  const timer = ms > 0 ? setTimeout(() => stop.abort(), ms) : undefined;
  signal?.addEventListener("abort", () => stop.abort(), { once: true });
  try {
    return await sendVariant(id, v, signal, stop.signal, ms);
  } finally {
    clearTimeout(timer);
  }
}

/** `GET /api/v1/media/{id}/original`, bounded like the other calls; a 401 reaches `session.expired`. */
export async function original(id: number, signal: AbortSignal | undefined, ms: number): Promise<Result<Blob>> {
  if (signal?.aborted) return fail("cancelled", 0);
  const path = `/api/v1/media/${id}/original`;
  const stop = new AbortController();
  const timer = ms > 0 ? setTimeout(() => stop.abort(), ms) : undefined;
  signal?.addEventListener("abort", () => stop.abort(), { once: true });
  try {
    const res = await fetch(path, { credentials: "same-origin", headers: { accept: "image/*,application/json" }, signal: stop.signal });
    if (res.ok) return { ok: true, value: await res.blob() };
    let err: { error?: unknown } | null = null;
    try {
      err = (await res.json()) as { error?: unknown } | null;
    } catch {
      // Not JSON: the status alone is reported.
    }
    const code: unknown = err?.error;
    console.warn(`api: GET ${path}: ${res.status} ${String(code)}`);
    if (res.status === 401 && code === "auth.unauthenticated") {
      try {
        session.expired();
      } catch (e) {
        console.error("api: session.expired hook failed", e);
      }
    }
    return fail(isCode(code) ? code : "bad_response", res.status);
  } catch (e) {
    if (signal?.aborted) return fail("cancelled", 0);
    console.error(`api: GET ${path}: ${stop.signal.aborted ? `no answer within ${ms} ms` : "no response"}`, e);
    return fail("network", 0);
  } finally {
    clearTimeout(timer);
  }
}

async function sendVariant(id: number, v: Variant, signal: AbortSignal | undefined, bound: AbortSignal, ms: number): Promise<Result<MediaItem>> {
  const q = new URLSearchParams({ mime: v.mime, width: String(v.width), height: String(v.height), sha256: v.sha256 });
  const path = `/api/v1/media/${id}/variants?${q}`;
  let res: Response;
  try {
    res = await fetch(path, { method: "POST", credentials: "same-origin", headers: { accept: "application/json", "content-type": v.mime }, body: new Blob([v.bytes.slice()], { type: v.mime }), signal: bound });
  } catch (e) {
    if (signal?.aborted) return fail("cancelled", 0);
    console.error(`api: POST ${path}: ${bound.aborted ? `no answer within ${ms} ms` : "no response"}`, e);
    return fail("network", 0);
  }
  let body: unknown;
  try {
    body = await res.json();
  } catch (e) {
    if (signal?.aborted) return fail("cancelled", 0);
    console.error(`api: POST ${path}: ${res.status}, body is not JSON${bound.aborted ? ` (not read within ${ms} ms)` : ""}`, e);
    return bound.aborted ? fail("network", 0) : fail("bad_response", res.status);
  }
  if (res.ok && body && typeof (body as MediaItem).src === "string") return { ok: true, value: body as MediaItem };
  const err = body as { error?: unknown; field?: unknown } | null;
  console.warn(`api: POST ${path}: ${res.status} ${String(err?.error)}`);
  if (res.status === 401 && err?.error === "auth.unauthenticated") {
    try {
      session.expired();
    } catch (e) {
      console.error("api: session.expired hook failed", e);
    }
  }
  return fail(isCode(err?.error) ? err.error : "bad_response", res.status, extraOf(body, res.headers.get("retry-after")));
}
