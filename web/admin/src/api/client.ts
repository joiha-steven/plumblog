/**
 * The one way the admin talks to the Worker. Every call resolves to a Result, never throws,
 * and logs what failed, so no error is silent and every screen can show a plain message.
 */

import type { Variant } from "../encode/protocol";
import {
  ERROR_CODES,
  type ErrorCode,
  type LogKind,
  type LogLevel,
  type LogPage,
  type Post,
  type PostCreateInput,
  type PostListQuery,
  type PostPage,
  type PostUpdateInput,
  type Role,
} from "./model.gen";

/**
 * Failures the server cannot name: no answer at all, or an answer that is not ours; the
 * writer dismissed a passkey prompt (`cancelled`), or this browser has no passkeys
 * (`unsupported`).
 */
export type ClientCode = "network" | "bad_response" | "cancelled" | "unsupported";

export interface ApiError {
  code: ErrorCode | ClientCode;
  /** HTTP status; 0 when there was no response. */
  status: number;
  /** The field a 409 `store.conflict` names: `expected_version`, `slug` or `lang`. */
  field?: string;
  /** The server's current version, present on a stale `expected_version`. */
  version?: number;
  /** The posts that use a picture, present on a refused delete (409 `store.conflict`). */
  posts?: number[];
  /** A refused upload that would pass the daily cap (429 `media.daily_quota`): the cap, what is left today and when it resets (ms, next 00:00 UTC); `resets_at` also on 429 `api.daily_write_limit`. */
  limit_bytes?: number;
  left_bytes?: number;
  resets_at?: number;
  /** Seconds the server asked to wait (`Retry-After`); set on 429 `api.rate_limited`. */
  retry_after?: number;
}
type Extra = Omit<ApiError, "code" | "status">;

/** Any JSON value; request bodies are built from it. */
export type Json = string | number | boolean | null | Json[] | { [key: string]: Json };
export type JsonBody = { [key: string]: Json };

export type Result<T> = { ok: true; value: T } | { ok: false; error: ApiError };

/**
 * `GET /api/auth/me` (crates/worker/src/api/auth.rs `user_json`). The Worker writes this JSON
 * by hand today; it moves into the generated types when the API types live in crates/model.
 */
export interface Me {
  id: number;
  login: string;
  slug: string;
  display_name: string;
  bio: string;
  role: Role;
}

/**
 * A stored picture, as an upload returns it. The media API (#10) defines the real shape;
 * width and height let the editor reserve the picture's box before it loads.
 */
export interface Media {
  id: number;
  url: string;
  width: number;
  height: number;
  /** The server's whole answer, for the library to show the new item. */
  item: MediaItem;
  /** 200, not 201: the caller's own identical file (same `sha256`) was already stored. */
  existing: boolean;
}

/** `GET /api/v1/log` filters (owner only). `level` is a minimum; `from` is inclusive and `to` exclusive, in ms. */
export interface LogQuery {
  kind?: LogKind;
  level?: LogLevel;
  code?: ErrorCode;
  actor?: number;
  from?: number;
  to?: number;
  /** 1-100 characters: an exact request id, or text in a subject or field. */
  q?: string;
  cursor?: string;
  limit?: number;
}

/**
 * One library item (`/api/v1/media`, crates/worker/src/api/v1/media.rs `media_json`). `usage`
 * (the ids of the posts that use it) comes only with a single item, never in a list.
 */
export interface MediaItem {
  id: number;
  /** Where the picture is served: `/media/<id>/<name>`. */
  src: string;
  mime: string;
  bytes: number;
  width: number;
  height: number;
  alt: string;
  /** The stored AVIF and WebP sizes; empty for a picture added before sizes were made. */
  variants?: { mime: string; width: number; height?: number; key?: string }[];
  uploaded_by: number | null;
  created_at: number;
  usage?: number[];
}

export interface MediaPage {
  media: MediaItem[];
  next_cursor: string | null;
}

export interface MediaListQuery {
  missing_alt?: boolean;
  unused?: boolean;
  cursor?: string;
  limit?: number;
}

/** Called with the share of an upload sent so far, 0 to 1. */
export type Progress = (sent: number) => void;

export interface Api {
  me(): Promise<Result<Me>>;
  /** One page of summaries; `next_cursor` goes back in as `cursor` for the next. */
  posts(q: PostListQuery): Promise<Result<PostPage>>;
  post(id: number): Promise<Result<Post>>;
  /** One page of the system log, newest first; `next_cursor` goes back in as `cursor`. */
  logList(q: LogQuery): Promise<Result<LogPage>>;
  /** 201 with the saved post. A taken slug or lang is 409 `store.conflict` with `field`. */
  createPost(input: PostCreateInput): Promise<Result<Post>>;
  /** Conditional on `expected_version`; a stale one is 409 `store.conflict` with `version`. */
  updatePost(id: number, input: PostUpdateInput): Promise<Result<Post>>;
  /**
   * Where the editor posts `title`, `body` and `lang` as a form to get the page the draft
   * would publish as, rendered by the Worker with the site's theme; undefined while the Worker
   * has no preview route for this build.
   */
  previewUrl: string | undefined;
  /**
   * Any API route: a flat JSON body (the Worker refuses unknown keys), a Result back. A 204
   * or empty answer resolves to `undefined`. `once`: a write answered 429 `api.rate_limited`
   * comes back at once instead of waiting to retry, for a form that says so and lets the person
   * save again.
   */
  call<T>(method: Method, path: string, body?: JsonBody, once?: boolean): Promise<Result<T>>;
  /** `PUT` of raw bytes (a site icon PNG the settings chunk drew), typed by the blob; empty answer. */
  putBlob(path: string, blob: Blob): Promise<Result<undefined>>;
  /** One page of the media library, newest first; `next_cursor` goes back in as `cursor`. */
  media(q: MediaListQuery): Promise<Result<MediaPage>>;
  /** One item with `usage`. */
  mediaItem(id: number): Promise<Result<MediaItem>>;
  /** Sets the description (alt text); any writer may. */
  setMediaAlt(id: number, alt: string): Promise<Result<MediaItem>>;
  /** 403 `auth.forbidden` unless the caller uploaded it or is the owner; 409 `store.conflict` with `posts` while in use. */
  deleteMedia(id: number): Promise<Result<undefined>>;
  /** Stores a picture; `progress` follows the upload. `sha256` (lowercase hex of the file's bytes) makes a repeat of the same file answer with the stored item. */
  upload(file: File, progress: Progress, signal?: AbortSignal, sha256?: string): Promise<Result<Media>>;
  /**
   * Stores one size of a picture (`POST /api/v1/media/{id}/variants`). 201 added, 200 the same bytes were there;
   * 409 `store.conflict` with `field` `width` (that slot holds other bytes) or `variants` (the list is full);
   * 403 `auth.forbidden` for an item that is not the caller's.
   */
  addVariant(id: number, v: Variant, signal?: AbortSignal): Promise<Result<MediaItem>>;
  /** The stored original's bytes (`GET /api/v1/media/{id}/original`); 403 `auth.forbidden` for an item the caller may not change. */
  original(id: number, signal?: AbortSignal): Promise<Result<Blob>>;
  /** Only the mock sets this: an encoder that needs no wasm. The real screen loads `encode/index.ts`. */
  encoder?: () => Promise<Encoder>;
}

/** What the media screen needs of the image encoder (`encode/index.ts`); the mock swaps in its own. */
export type Encoder = (
  file: Blob,
  opts: { signal?: AbortSignal; onProgress?: (p: { done: number; total: number }) => void },
) => Promise<{ variants: Variant[]; skipped: { reason: string; mime?: string; width?: number }[] }>;

export type Method = "GET" | "POST" | "PUT" | "PATCH" | "DELETE";

/**
 * Set by the sign-in screens: runs when a call outside `/api/auth/` answers 401
 * `auth.unauthenticated`, so an expired session sends the writer to sign in again instead of
 * failing screen by screen. Auth routes answer 401 as part of their own flow.
 */
export const session: { expired: () => void; flush: (() => Promise<unknown>) | undefined } = {
  expired: () => undefined,
  /** Set by an open editor: saves its last keys on this device. Run before the page leaves. */
  flush: undefined,
};

/**
 * Runs the editor's registered flush, waiting at most `ms` (a stuck IndexedDB never keeps the
 * writer from signing in again). Never throws.
 */
export async function flushLocal(ms = 2000): Promise<void> {
  const f = session.flush;
  if (!f) return;
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    await Promise.race([f(), new Promise((ok) => (timer = setTimeout(ok, ms)))]);
  } catch (e) {
    console.error("api: flushing the local draft before sign-in failed", e);
  } finally {
    clearTimeout(timer);
  }
}

/**
 * A request with no answer by then settles as `network`, so a hung one never stalls saving.
 * Not for creates: one that is slow but lands would be sent again as a second post, while a
 * hung create keeps the editor's in-flight guard (sync.ts). A slow PATCH that did land answers
 * the retry with a 409 the editor then resolves (#86).
 */
export const REQUEST_MS = 20_000;

export const fail = <T>(code: ApiError["code"], status: number, extra: Extra = {}): Result<T> => ({
  ok: false,
  error: { code, status, ...extra },
});

const isCode = (c: unknown): c is ErrorCode =>
  typeof c === "string" && (ERROR_CODES as readonly string[]).includes(c);

/** What an error answer carries besides its code: the fields the screens use, and the `Retry-After` seconds. */
function extraOf(err: unknown, retryAfter: string | null | undefined): Extra {
  const e = (err ?? {}) as Record<string, unknown>;
  const extra: Extra = {};
  if (typeof e["field"] === "string") extra.field = e["field"];
  if (Array.isArray(e["posts"])) extra.posts = e["posts"].filter((p): p is number => typeof p === "number");
  // Every number the answer carries: `version`, and the daily cap's `limit_bytes`, `left_bytes`, `resets_at`.
  for (const [k, v] of Object.entries(e)) if (typeof v === "number") (extra as Record<string, number>)[k] = v;
  const secs = Number(retryAfter);
  if (retryAfter && Number.isFinite(secs) && secs >= 0) extra.retry_after = secs;
  return extra;
}

/**
 * A write answered 429 `api.rate_limited` (300 a minute per user, all its tokens and sessions) waits for
 * `Retry-After` and is sent once more (`./retry`, loaded only then); a second 429 is returned as it is, so the
 * screen says so. Only writes come here (GET is never limited), and `send` builds its body each
 * time, so a file or blob is sent whole again. A daily-cap refusal never retries: the cap holds
 * until 00:00 UTC.
 */
function retrying<T>(send: () => Promise<Result<T>>, signal?: AbortSignal): Promise<Result<T>> {
  return send().then((first) =>
    first.ok || first.error.code !== "api.rate_limited"
      ? first
      : import("./retry").then(
          (m) => m.again(first, send, signal),
          (e: unknown) => {
            // The retry code could not load (offline, or a new deploy replaced the chunk): the 429 stands.
            console.error("api: loading the retry code failed", e);
            return first;
          },
        ),
  );
}

function request<T>(method: Method, path: string, body: JsonBody | Blob | undefined, emptyOk: boolean, ms: number): Promise<Result<T>> {
  const once = (): Promise<Result<T>> => requestOnce<T>(method, path, body, emptyOk, ms);
  return method === "GET" ? once() : retrying(once);
}

async function requestOnce<T>(
  method: Method,
  path: string,
  body: JsonBody | Blob | undefined,
  emptyOk: boolean,
  /** The bound, or 0 for none. */
  ms: number,
): Promise<Result<T>> {
  const stop = new AbortController();
  const timer = ms > 0 ? setTimeout(() => stop.abort(), ms) : undefined;
  try {
    return await answer<T>(method, path, body, emptyOk, stop.signal, ms);
  } finally {
    clearTimeout(timer);
  }
}

async function answer<T>(
  method: Method,
  path: string,
  body: JsonBody | Blob | undefined,
  emptyOk: boolean,
  signal: AbortSignal,
  ms: number,
): Promise<Result<T>> {
  const headers: Record<string, string> = { accept: "application/json" };
  const init: RequestInit = { method, credentials: "same-origin", headers, signal };
  if (body instanceof Blob) {
    headers["content-type"] = body.type;
    init.body = body;
  } else if (body !== undefined) {
    headers["content-type"] = "application/json";
    init.body = JSON.stringify(body);
  }
  let res: Response;
  try {
    res = await fetch(path, init);
  } catch (e) {
    console.error(`api: ${method} ${path}: ${signal.aborted ? `no answer within ${ms} ms` : "no response"}`, e);
    return fail("network", 0);
  }
  let parsed: unknown;
  try {
    const text = await res.text();
    if (text.trim() === "" && emptyOk && res.ok) return { ok: true, value: undefined as T };
    parsed = JSON.parse(text);
  } catch (e) {
    // The body stalled past the bound: the same as no answer.
    if (signal.aborted) {
      console.error(`api: ${method} ${path}: ${res.status}, body not read within ${ms} ms`, e);
      return fail("network", 0);
    }
    console.error(`api: ${method} ${path}: ${res.status}, body is not JSON`, e);
    return fail("bad_response", res.status);
  }
  if (!res.ok) {
    const err = parsed as { error?: unknown } | null;
    const code = err?.error;
    console.warn(`api: ${method} ${path}: ${res.status} ${String(code)}`);
    if (res.status === 401 && code === "auth.unauthenticated" && !path.startsWith("/api/auth/")) {
      try {
        session.expired();
      } catch (e) {
        console.error("api: session.expired hook failed", e);
      }
    }
    return fail(isCode(code) ? code : "bad_response", res.status, extraOf(parsed, res.headers.get("retry-after")));
  }
  return { ok: true, value: parsed as T };
}

/** A typed input as a JSON body: keys left undefined are not sent. */
function bodyOf(input: PostCreateInput | PostUpdateInput): JsonBody {
  const out: JsonBody = {};
  for (const [k, v] of Object.entries(input) as [string, Json | undefined][]) if (v !== undefined) out[k] = v;
  return out;
}


/** A list request's `?a=b&c=d` (empty when nothing is set); keys left undefined are not sent. */
const queryOf = (q: object): string => {
  const qs = new URLSearchParams();
  for (const [k, v] of Object.entries(q)) if (v !== undefined) qs.set(k, String(v));
  const s = qs.toString();
  return s ? `?${s}` : "";
};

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
function upload(file: File, progress: Progress, signal?: AbortSignal, sha256?: string): Promise<Result<Media>> {
  return retrying(() => uploadOnce(file, progress, signal, sha256), signal);
}

async function uploadOnce(file: File, progress: Progress, signal?: AbortSignal, sha256?: string): Promise<Result<Media>> {
  if (signal?.aborted) return fail("cancelled", 0);
  const size = await sizeOf(file);
  // Cancelled while the browser was reading the picture: nothing is sent.
  if (signal?.aborted) return fail("cancelled", 0);
  if (!size) return fail("input.invalid", 0);
  const q = new URLSearchParams({ name: file.name, mime: file.type, width: String(size[0]), height: String(size[1]) });
  if (sha256) q.set("sha256", sha256);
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
function addVariant(id: number, v: Variant, signal: AbortSignal | undefined, ms: number): Promise<Result<MediaItem>> {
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
async function original(id: number, signal: AbortSignal | undefined, ms: number): Promise<Result<Blob>> {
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

/** `ms`: the request bound (REQUEST_MS); tests pass a short one. */
export function httpApi(ms = REQUEST_MS): Api {
  const getJson = <T>(path: string): Promise<Result<T>> => request<T>("GET", path, undefined, false, ms);
  return {
    async me() {
      const r = await getJson<{ user: Me }>("/api/auth/me");
      return r.ok ? { ok: true, value: r.value.user } : r;
    },
    posts: (q) => getJson<PostPage>(`/api/v1/posts${queryOf(q)}`),
    post: (id) => getJson<Post>(`/api/v1/posts/${id}`),
    logList(q) {
      const qs = new URLSearchParams();
      for (const [k, v] of Object.entries(q)) if (v !== undefined) qs.set(k, String(v));
      const s = qs.toString();
      return getJson<LogPage>(`/api/v1/log${s ? `?${s}` : ""}`);
    },
    createPost: (input) => request<Post>("POST", "/api/v1/posts", bodyOf(input), false, 0),
    updatePost: (id, input) => request<Post>("PATCH", `/api/v1/posts/${id}`, bodyOf(input), false, ms),
    previewUrl: undefined,
    call: (method, path, body, once) => (once ? requestOnce(method, path, body, true, ms) : request(method, path, body, true, ms)),
    putBlob: (path, blob) => request<undefined>("PUT", path, blob, true, ms),
    media: (q) => getJson<MediaPage>(`/api/v1/media${queryOf(q)}`),
    mediaItem: (id) => getJson<MediaItem>(`/api/v1/media/${id}`),
    setMediaAlt: (id, alt) => request<MediaItem>("PATCH", `/api/v1/media/${id}`, { alt }, false, ms),
    deleteMedia: (id) => request<undefined>("DELETE", `/api/v1/media/${id}`, undefined, true, ms),
    upload,
    addVariant: (id, v, signal) => addVariant(id, v, signal, ms),
    original: (id, signal) => original(id, signal, ms),
  };
}
