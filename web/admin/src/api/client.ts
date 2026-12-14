/**
 * The one way the admin talks to the Worker. Every call resolves to a Result, never throws,
 * and logs what failed, so no error is silent and every screen can show a plain message.
 */

import type { Variant } from "../encode/protocol";
import {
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
 * (`unsupported`); a lazy part of the admin is gone online, since a deploy renamed it (`outdated`:
 * only a reload helps).
 */
export type ClientCode = "network" | "bad_response" | "cancelled" | "unsupported" | "outdated";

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
  /** The site image settings that name it, on the same refusal. */
  settings?: string[];
  /** A refused upload that would pass the daily cap (429 `media.daily_quota`): the cap, what is left today and when it resets (ms, next 00:00 UTC); `resets_at` also on 429 `api.daily_write_limit`. */
  limit_bytes?: number;
  left_bytes?: number;
  resets_at?: number;
  /** A refused change of site languages (429 `settings.languages_over_d1`, `settings.languages_over_budget`): the database rows it would write, the day's limit and what is left; `resets_at` only when waiting helps. */
  estimated_rows?: number;
  limit_rows?: number;
  left_rows?: number;
  /** 409 `store.conflict` at `slug` while multiple languages is off: the post that has the address. */
  post_id?: number;
  /** 409 `settings.multilang_slug_clash`: pairs of post ids that would share an address. */
  clashes?: [number, number][];
  /** The posts named in `clashes`, with what a person needs to know them (hand-typed until model.gen.ts has it). */
  clash_posts?: { id: number; title: string; slug: string; lang: string }[];
  /** 413 `api.body_too_large` on a post's `markdown`: its cap and its size, in UTF-8 bytes. */
  max_bytes?: number;
  bytes?: number;
  /** The raw `Retry-After` header (seconds); set on 429 `api.rate_limited`. Kept unparsed: only the retry and the settings message read it, and neither is in the shell. */
  retry_after?: string;
  /** The Worker version that answered (`x-plumblog-version`), on answers that name it (the update probe's). */
  served_by?: string;
  /** Which rule a refused package broke (400 `package.invalid`: `hash`, `size`, a zip rule) or why a download failed. */
  reason?: string;
  /** 409 `package.hosts_added`: the outside hosts and permissions a plugin version adds, as sent (packages/update.ts checks them). */
  hosts?: unknown[];
  permissions_added?: unknown[];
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
  /** Null for a file or video (the server keeps no pixel size for them). */
  width: number | null;
  height: number | null;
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
  /** `picture`, `file` or `video`; width and height are null for the last two (never read them before this). */
  kind: "picture" | "file" | "video";
  width: number | null;
  height: number | null;
  alt: string;
  /** The stored AVIF and WebP sizes; empty for a picture added before sizes were made. */
  variants?: { mime: string; width: number; height?: number; key?: string }[];
  uploaded_by: number | null;
  created_at: number;
  usage?: number[];
  /** The site image settings naming it; with `usage`, only when there are any. */
  settings?: string[];
}

export interface MediaPage {
  media: MediaItem[];
  next_cursor: string | null;
}

export interface MediaListQuery {
  missing_alt?: boolean;
  unused?: boolean;
  /** Kinds to list, comma-separated: `picture`, `file`, `video`. */
  kind?: string;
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
   * would publish as, rendered by the Worker with the site's theme (`POST /api/preview`).
   */
  previewUrl: string;
  /**
   * Any API route: a flat JSON body (the Worker refuses unknown keys), a Result back. A 204
   * or empty answer resolves to `undefined`. `once`: a write answered 429 `api.rate_limited`
   * comes back at once instead of waiting to retry, for a form that says so and lets the person
   * save again. `headers`: extra request headers (the update probe's version override).
   */
  call<T>(method: Method, path: string, body?: JsonBody, once?: boolean, headers?: Record<string, string>): Promise<Result<T>>;
  /** Raw bytes typed by the blob: a site icon PNG the settings chunk drew (`PUT`, empty answer), or a package zip (`POST`, the installed row). */
  putBlob<T = undefined>(path: string, blob: Blob, method?: "PUT" | "POST"): Promise<Result<T>>;
  /** One page of the media library, newest first; `next_cursor` goes back in as `cursor`. */
  media(q: MediaListQuery): Promise<Result<MediaPage>>;
  /** One item with `usage`. */
  mediaItem(id: number): Promise<Result<MediaItem>>;
  /** Sets the description (alt text); any writer may. */
  setMediaAlt(id: number, alt: string): Promise<Result<MediaItem>>;
  /** 403 `auth.forbidden` unless the caller uploaded it or is the owner; 409 `store.conflict` with `posts` while in use. */
  deleteMedia(id: number): Promise<Result<undefined>>;
  /** Stores a picture; `progress` follows the upload. `sha256` (lowercase hex of the file's bytes) makes a repeat of the same file answer with the stored item. */
  upload(file: File, progress: Progress, signal?: AbortSignal, sha256?: string, scrubbed?: boolean): Promise<Result<Media>>;
  /**
   * Stores a file over 20 MiB in parts, one at a time, and resumes after a lost connection
   * (`/api/v1/media/uploads`, decision 2026-12-07-chunked-upload). `progress` is the share of the whole file sent; `waiting` is true while it waits for the connection.
   */
  uploadParts(file: File, o: { progress: Progress; signal?: AbortSignal; scrubbed?: boolean; session?: { id?: number }; completing?: () => void; waiting?: (on: boolean) => void }): Promise<Result<Media>>;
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
export const session: { expired: () => void; demo: () => void; flush: (() => Promise<unknown>) | undefined } = {
  expired: () => undefined,
  /** Runs when a write is refused on the demo site (`demo.read_only`): the one toast that says so. */
  demo: () => undefined,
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
/** About 256 kbit/s: a 25 MiB theme zip gets ~14 min on top of the bound, a dead connection still ends. */
const UPLINK_BYTES_PER_MS = 32;

export const fail = <T>(code: ApiError["code"], status: number, extra: Extra = {}): Result<T> => {
  if (code === "demo.read_only") session.demo();
  return { ok: false, error: { code, status, ...extra } };
};

/**
 * An error code's shape (`area.reason`, lowercase), not membership in ERROR_CODES: the list would put every code
 * in app.js, which is at its size cap. The admin ships with its Worker, so a code it does not know only comes from a
 * cached older admin, and every screen falls back to a plain message for a code it does not handle.
 */
export const isCode = (c: unknown): c is ErrorCode => typeof c === "string" && /^[a-z][a-z0-9_]*(\.[a-z0-9_]+)?$/.test(c);

/** What an error answer carries besides its code: the fields the screens use, and the raw `Retry-After`. */
export function extraOf(err: unknown, retryAfter: string | null | undefined): Extra {
  const e = (err ?? {}) as Record<string, unknown>;
  const extra: Extra = {};
  if (typeof e["field"] === "string") extra.field = e["field"];
  if (typeof e["reason"] === "string") extra.reason = e["reason"];
  // Every number the answer carries: `version`, and the daily cap's `limit_bytes`, `left_bytes`, `resets_at`. Lists are
  // passed as sent: only the chunk that reads one (Settings: `clashes`, `clash_posts`; packages: `hosts`) checks its shape
  // there (the shell stays small); `posts` is checked below.
  for (const [k, v] of Object.entries(e)) if ((typeof v === "number" && k !== "retry_after") || Array.isArray(v)) (extra as Record<string, unknown>)[k] = v;
  if (Array.isArray(e["posts"])) extra.posts = e["posts"].filter((p): p is number => typeof p === "number");
  if (retryAfter) extra.retry_after = retryAfter;
  return extra;
}

/**
 * A raw `Retry-After` as the seconds a rate-limited write waits: at most 60 (what the server asks
 * for), 60 when absent or unreadable. Here because both the retry (./retry) and the settings
 * message read it, and settings must not load the retry code.
 */
export function waitSecs(raw: string | undefined): number {
  const n = Number(raw);
  return Math.min(raw && Number.isFinite(n) && n >= 0 ? n : 60, 60);
}

/**
 * A write answered 429 `api.rate_limited` (300 a minute per user, all its tokens and sessions) waits for
 * `Retry-After` and is sent once more (`./retry`, loaded only then); a second 429 is returned as it is, so the
 * screen says so. Only writes come here (GET is never limited), and `send` builds its body each
 * time, so a file or blob is sent whole again. A daily-cap refusal never retries: the cap holds
 * until 00:00 UTC.
 */
export function retrying<T>(send: () => Promise<Result<T>>, signal?: AbortSignal): Promise<Result<T>> {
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

function request<T>(method: Method, path: string, body: JsonBody | Blob | undefined, emptyOk: boolean, ms: number, extra?: Record<string, string>): Promise<Result<T>> {
  const once = (): Promise<Result<T>> => requestOnce<T>(method, path, body, emptyOk, ms, extra);
  return method === "GET" ? once() : retrying(once);
}

async function requestOnce<T>(
  method: Method,
  path: string,
  body: JsonBody | Blob | undefined,
  emptyOk: boolean,
  /** The bound, or 0 for none. */
  ms: number,
  extra?: Record<string, string>,
): Promise<Result<T>> {
  const stop = new AbortController();
  const timer = ms > 0 ? setTimeout(() => stop.abort(), ms) : undefined;
  try {
    return await answer<T>(method, path, body, emptyOk, stop.signal, ms, extra);
  } finally {
    clearTimeout(timer);
  }
}

const servedBy = (res: Response): Extra => {
  const v = res.headers.get("x-plumblog-version");
  return v ? { served_by: v } : {};
};

async function answer<T>(
  method: Method,
  path: string,
  body: JsonBody | Blob | undefined,
  emptyOk: boolean,
  signal: AbortSignal,
  ms: number,
  extra?: Record<string, string>,
): Promise<Result<T>> {
  const headers: Record<string, string> = { accept: "application/json", ...extra };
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
    return fail("bad_response", res.status, servedBy(res));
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
    return fail(isCode(code) ? code : "bad_response", res.status, { ...extraOf(parsed, res.headers.get("retry-after")), ...servedBy(res) });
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

/** The picture calls load on first use (`./media-client`), never with the page. */
const media = (): Promise<typeof import("./media-client")> => import("./media-client");
/**
 * The chunk did not load. Cancelled when the call was; offline, a dropped connection (a retry
 * fetches it again: a failed import is not cached); online, a deploy renamed it, and a retry
 * would ask for the old name forever (the `chunkFailed` rule in ui.ts).
 */
const lost = (signal?: AbortSignal) => (e: unknown): Result<never> => {
  console.error("api: loading the media client failed", e);
  if (signal?.aborted) return fail("cancelled", 0);
  return fail(globalThis.navigator?.onLine === false ? "network" : "outdated", 0);
};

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
    previewUrl: "/api/preview",
    call: (method, path, body, once, headers) => (once ? requestOnce(method, path, body, true, ms, headers) : request(method, path, body, true, ms, headers)),
    // The bound covers sending the body: a big one gets time for its bytes at a slow uplink (UPLINK_BYTES_PER_MS).
    putBlob: (path, blob, method = "PUT") => request(method, path, blob, true, ms + Math.ceil(blob.size / UPLINK_BYTES_PER_MS)),
    media: (q) => getJson<MediaPage>(`/api/v1/media${queryOf(q)}`),
    mediaItem: (id) => getJson<MediaItem>(`/api/v1/media/${id}`),
    setMediaAlt: (id, alt) => request<MediaItem>("PATCH", `/api/v1/media/${id}`, { alt }, false, ms),
    deleteMedia: (id) => request<undefined>("DELETE", `/api/v1/media/${id}`, undefined, true, ms),
    upload: (file, progress, signal, sha256, scrubbed) => media().then((m) => m.upload(file, progress, signal, sha256, scrubbed), lost(signal)),
    uploadParts: (file, o) => import("./media-parts").then((m) => m.uploadParts(file, o, (method, path, body, once) => (once ? requestOnce(method, path, body, true, ms) : request(method, path, body, true, ms))), lost(o.signal)),
    addVariant: (id, v, signal) => media().then((m) => m.addVariant(id, v, signal, ms), lost(signal)),
    original: (id, signal) => media().then((m) => m.original(id, signal, ms), lost(signal)),
  };
}
