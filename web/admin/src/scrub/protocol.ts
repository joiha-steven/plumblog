// Messages between scrub/index.ts and scrub/worker.ts. Types only.
export interface Ask {
  file: Blob;
  wasmUrl: string;
  /** Index into the module's type list: jpeg, png, webp, avif, gif. */
  mime: number;
  /** What the browser decoded, as the upload declares it: the module checks the header backs it. */
  width: number;
  height: number;
}

export type Answer =
  /** Nothing to remove: the picture goes as it is. */
  | { type: "clean" }
  | { type: "scrubbed"; bytes: ArrayBuffer }
  /** It cannot be walked, so it cannot be proven free of location. */
  | { type: "unreadable" }
  | { type: "error"; message: string };
