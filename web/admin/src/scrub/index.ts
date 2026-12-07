// The browser's half of "scrub, then stream" (decision 2026-12-07-upload-stream): removes location
// from a picture before it is uploaded, so the Worker can store the body without reading it.
// The work is crates/strip-wasm (the Worker's own `image_strip`) in a Web Worker, fetched on the
// first upload only. Never throws; whatever goes wrong ends as "failed", and the upload then
// takes the old path, where the server scrubs.
import type { Answer, Ask } from "./protocol.ts";

/** Set by scripts/admin-build (content-hashed, so cached for good). */
declare const SCRUB_WORKER_URL: string;
declare const SCRUB_WASM_URL: string;

/** The types the module knows, in its order (crates/strip-wasm `MIMES`). */
const MIMES = ["image/jpeg", "image/png", "image/webp", "image/avif", "image/gif"];
const TIMEOUT_MS = 60_000;

export type Scrubbed =
  /** Send `file`, which is the picture without its location (or the picture itself when it had none), as scrubbed. */
  | { kind: "ok"; file: File }
  /** Send the original the old way: the server scrubs it (it could not be walked, or no scrub ran). */
  | { kind: "server" };

export async function scrub(file: File, signal?: AbortSignal): Promise<Scrubbed> {
  const mime = MIMES.indexOf(file.type);
  if (mime < 0 || typeof SCRUB_WORKER_URL === "undefined") return { kind: "server" };
  // The size the upload will declare (api/media-client.ts decodes the same way): the module checks
  // the header backs it, as the server does on the old path. A file this browser cannot decode goes
  // that way silently: the upload says so, in words, and logs it.
  let width: number, height: number;
  try {
    const bmp = await createImageBitmap(file);
    [width, height] = [bmp.width, bmp.height];
    bmp.close();
  } catch {
    return { kind: "server" };
  }
  let a: Answer;
  try {
    a = await ask({ file, wasmUrl: SCRUB_WASM_URL, mime, width, height }, signal);
  } catch (e) {
    // A cancel is the user's own doing, not a failure to report.
    if (signal?.aborted) return { kind: "server" };
    console.error(`scrub: ${file.name} was not scrubbed here; the server will do it`, e);
    return { kind: "server" };
  }
  switch (a.type) {
    case "clean":
      return { kind: "ok", file };
    case "scrubbed":
      return { kind: "ok", file: new File([a.bytes], file.name, { type: file.type, lastModified: file.lastModified }) };
    case "unreadable":
      console.warn(`scrub: ${file.name} cannot be walked; sent the old way, where the server refuses it`);
      return { kind: "server" };
    case "error":
      console.error(`scrub: ${file.name}: ${a.message}`);
      return { kind: "server" };
  }
}

/** One picture on a worker of its own, which ends with the answer (its memory goes with it). */
function ask(job: Ask, signal?: AbortSignal): Promise<Answer> {
  return new Promise<Answer>((resolve, reject) => {
    if (signal?.aborted) return reject(new DOMException("aborted", "AbortError"));
    const worker = new Worker(SCRUB_WORKER_URL, { type: "module" });
    const end = (settle: () => void): void => {
      clearTimeout(timer);
      signal?.removeEventListener("abort", onAbort);
      worker.terminate();
      settle();
    };
    const onAbort = (): void => end(() => reject(new DOMException("aborted", "AbortError")));
    const timer = setTimeout(() => end(() => reject(new Error(`no answer in ${TIMEOUT_MS} ms`))), TIMEOUT_MS);
    signal?.addEventListener("abort", onAbort, { once: true });
    worker.onmessage = (e: MessageEvent<Answer>) => end(() => resolve(e.data));
    worker.onerror = (e) => end(() => reject(new Error(e.message)));
    worker.postMessage(job);
  });
}
