/**
 * A file over 20 MiB goes in parts (decision 2026-12-07-chunked-upload): create the upload, send
 * each part one at a time (a slice of the file, never the whole file in memory), then complete.
 * A lost connection waits, then asks the server which parts it has and sends only the rest.
 * Its own module, loaded on the first large file, so the media client stays small.
 */
import { mimeOf } from "../media/kinds";
import type { MediaUpload } from "./model.gen";
import { extraOf, fail, isCode, waitSecs, type Api, type Media, type MediaItem, type Result } from "./client";

export interface PartsOptions {
  /** Share of the whole file sent so far, 0 to 1. */
  progress: (sent: number) => void;
  signal?: AbortSignal;
  /** The picture's location was removed in the browser (the server requires it for a picture type). */
  scrubbed?: boolean;
  /**
   * The caller's hold on the server's upload. Set once it exists, cleared when it is completed or deleted; a
   * second call with the same session resumes that upload (GET, the missing parts, complete) instead of
   * reserving the file against the daily cap again. If the server no longer has it, a new one starts.
   */
  session?: { id?: number };
  /** Called just before the upload is completed: from then on a cancel can no longer stop it. */
  completing?: () => void;
  /** True while the upload waits for the connection to come back, false when it goes on. */
  waiting?: (on: boolean) => void;
}

/** After a failure with the connection up: tries, and the wait before each (ms, doubling). */
export const BACKOFF = { tries: 5, first: 2000 };

/** Resolves true when the browser says it is online again (or `ms` passed while it says it is), false when cancelled. */
export const pause = {
  until(ms: number, signal?: AbortSignal): Promise<boolean> {
    return new Promise((done) => {
      if (signal?.aborted) return done(false);
      const off = (): void => {
        clearTimeout(timer);
        window.removeEventListener("online", on);
        signal?.removeEventListener("abort", stop);
      };
      const on = (): void => (off(), done(true));
      const stop = (): void => (off(), done(false));
      const offline = globalThis.navigator?.onLine === false;
      // Offline: only the browser's word ends the wait. Online: the backoff does.
      const timer = setTimeout(() => (off(), done(true)), offline ? 2 ** 31 - 1 : ms);
      window.addEventListener("online", on);
      signal?.addEventListener("abort", stop, { once: true });
    });
  },
};

/** The bytes of part `n` (1-based) of a file: every part `part` long but the last. */
export function partRange(total: number, part: number, n: number): [number, number] {
  return [(n - 1) * part, Math.min(total, n * part)];
}

/** `PUT` of raw bytes, with the share sent as it goes (XHR: fetch reports no upload progress). */
function putPart(path: string, body: Blob, sent: (n: number) => void, signal?: AbortSignal): Promise<Result<MediaUpload>> {
  return new Promise((resolve) => {
    if (signal?.aborted) return resolve(fail("cancelled", 0));
    const x = new XMLHttpRequest();
    x.open("PUT", path);
    x.responseType = "json";
    x.setRequestHeader("accept", "application/json");
    x.upload.onprogress = (e) => {
      if (e.lengthComputable) sent(e.loaded);
    };
    x.onerror = () => {
      console.error(`api: PUT ${path}: no response`);
      resolve(fail("network", 0));
    };
    x.onload = () => {
      const res: unknown = x.response;
      if (x.status >= 200 && x.status < 300 && res && Array.isArray((res as MediaUpload).done)) return resolve({ ok: true, value: res as MediaUpload });
      const code = (res as { error?: unknown } | null)?.error;
      console.warn(`api: PUT ${path}: ${x.status} ${String(code)}`);
      resolve(fail(isCode(code) ? code : "bad_response", x.status, extraOf(res, x.getResponseHeader("retry-after"))));
    };
    signal?.addEventListener("abort", () => (x.abort(), resolve(fail("cancelled", 0))), { once: true });
    x.send(body);
  });
}

type Call = Api["call"];

export async function uploadParts(file: File, o: PartsOptions, call: Call): Promise<Result<Media>> {
  const { signal } = o;
  const mime = mimeOf(file) ?? file.type;
  let tries = 0;
  /** A connection failure waits for the network (or the backoff) and says true to try again; false when it is time to give up. */
  const reconnect = async (): Promise<boolean> => {
    if (signal?.aborted) return false;
    const offline = globalThis.navigator?.onLine === false;
    if (!offline && tries >= BACKOFF.tries) return false;
    o.waiting?.(true);
    const ok = await pause.until(BACKOFF.first * 2 ** tries, signal);
    tries = offline ? 0 : tries + 1;
    o.waiting?.(false);
    return ok;
  };
  /** A call that waits out a lost connection and asks again. */
  const sure = async <T>(send: () => Promise<Result<T>>, late = false): Promise<Result<T>> => {
    for (;;) {
      // `late`: the last step, which a cancel can no longer stop.
      if (signal?.aborted && !late) return fail("cancelled", 0);
      const r = await send();
      if (r.ok || r.error.code !== "network") return r;
      if (!(await reconnect())) return signal?.aborted ? fail("cancelled", 0) : r;
    }
  };

  const session = o.session ?? {};
  let completing = false;
  let made: Result<MediaUpload> | undefined;
  if (session.id !== undefined) {
    made = await sure(() => call<MediaUpload>("GET", `/api/v1/media/uploads/${session.id}`));
    // Gone (done, expired or deleted): start over.
    if (!made.ok && made.error.status === 404) (made = undefined), delete session.id;
    // Another file under the same id cannot happen, but a changed size must not be spliced into old parts.
    else if (made.ok && made.value.bytes !== file.size) (made = undefined), delete session.id;
  }
  // The start is not repeated on a lost connection: its answer may have been lost after the server reserved the bytes, and a second start would reserve them again. Retry starts it once more.
  made ??= await call<MediaUpload>("POST", "/api/v1/media/uploads", { mime, name: file.name, bytes: file.size, ...(o.scrubbed ? { scrubbed: true } : {}) });
  if (!made.ok) return made;
  const up = made.value;
  session.id = up.id;
  const base = `/api/v1/media/uploads/${up.id}`;
  let done = new Set(up.done);
  /** Parts to send even though the server lists them (R2 refused one of them at complete). */
  const again = new Set<number>();
  const end = async (r: Result<Media>): Promise<Result<Media>> => {
    // Cancelled: the server gives the reserved bytes back (the cron does it too after a day if this fails).
    if (signal?.aborted && !completing) {
      const d = await call<undefined>("DELETE", base, undefined, true);
      if (!d.ok) console.warn(`api: DELETE ${base}: ${d.error.code} (${d.error.status}); the server's cleanup will remove it`);
      delete session.id;
    }
    return r;
  };
  const sentOf = (current: number): number => {
    let n = current;
    for (const p of done) {
      if (again.has(p)) continue;
      const [a, b] = partRange(file.size, up.part_bytes, p);
      n += b - a;
    }
    return n;
  };
  o.progress(sentOf(0) / file.size);

  /** Sends every part the server does not hold, one at a time; a failure that ends the upload. */
  const send = async (): Promise<Result<Media> | undefined> => {
    for (let n = 1; n <= up.parts; ) {
      if (done.has(n) && !again.has(n)) {
        n++;
        continue;
      }
      const [a, b] = partRange(file.size, up.part_bytes, n);
      const r = await putPart(`${base}/parts/${n}`, file.slice(a, b), (loaded) => o.progress(sentOf(loaded) / file.size), signal);
      if (r.ok) {
        done = new Set(r.value.done);
        again.delete(n);
        tries = 0;
        n++;
        continue;
      }
      if (r.error.code === "api.rate_limited" && tries < BACKOFF.tries) {
        // The server asked for a pause (300 writes a minute): wait what it said, send the same part again.
        tries++;
        if (await pause.until(waitSecs(r.error.retry_after) * 1000, signal)) continue;
      }
      if (r.error.code !== "network" || !(await reconnect())) return end(signal?.aborted ? fail("cancelled", 0) : r);
      // Back on line: the server says which parts it holds, and only the rest are sent.
      const have = await sure(() => call<MediaUpload>("GET", base));
      if (!have.ok) return end(have);
      done = new Set(have.value.done);
      n = 1;
    }
    return signal?.aborted ? end(fail("cancelled", 0)) : undefined;
  };
  let fin: Result<MediaItem>;
  for (let round = 0; ; round++) {
    const failed = await send();
    if (failed) return failed;
    o.progress(1);
    completing = true;
    o.completing?.();
    fin = await sure(() => call<MediaItem>("POST", `${base}/complete`, {}), true);
    // 409: parts are missing. With every part held, R2 refused one (a part sent twice at the same moment can leave the
    // server the losing copy's tag) and cannot say which: all are sent again. Twice at most, then it fails as before.
    if (fin.ok || fin.error.status !== 409 || round === 2) break;
    const have = await sure(() => call<MediaUpload>("GET", base), true);
    if (!have.ok) break;
    done = new Set(have.value.done);
    if (done.size === up.parts) for (let n = 1; n <= up.parts; n++) again.add(n);
    completing = false;
  }
  if (!fin.ok) return end(fin);
  delete session.id;
  const item = fin.value;
  return { ok: true, value: { id: item.id, url: item.src, width: item.width, height: item.height, item, existing: false } };
}
