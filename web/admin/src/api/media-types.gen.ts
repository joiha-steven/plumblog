// Generated from crates/model by crates/model/tests/ts.rs. Do not edit;
// run `BLESS=1 cargo test -p plumblog-model --test ts` after changing the Rust types.

/** What the media library accepts (`media_types::TYPES`). `cap` is below the upload cap, in bytes. */
export const MEDIA_TYPES: readonly { mime: string; ext: string; kind: "picture" | "file" | "video"; icon: string; cap: number | null; anonymous_ok: boolean }[] = [
  { mime: "image/avif", ext: "avif", kind: "picture", icon: "picture", cap: null, anonymous_ok: true },
  { mime: "image/webp", ext: "webp", kind: "picture", icon: "picture", cap: null, anonymous_ok: true },
  { mime: "image/jpeg", ext: "jpg", kind: "picture", icon: "picture", cap: null, anonymous_ok: true },
  { mime: "image/png", ext: "png", kind: "picture", icon: "picture", cap: null, anonymous_ok: true },
  { mime: "image/gif", ext: "gif", kind: "picture", icon: "picture", cap: null, anonymous_ok: true },
  { mime: "application/pdf", ext: "pdf", kind: "file", icon: "document", cap: null, anonymous_ok: false },
  { mime: "application/vnd.openxmlformats-officedocument.wordprocessingml.document", ext: "docx", kind: "file", icon: "document", cap: null, anonymous_ok: false },
  { mime: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", ext: "xlsx", kind: "file", icon: "sheet", cap: null, anonymous_ok: false },
  { mime: "application/vnd.openxmlformats-officedocument.presentationml.presentation", ext: "pptx", kind: "file", icon: "slide", cap: null, anonymous_ok: false },
  { mime: "application/zip", ext: "zip", kind: "file", icon: "archive", cap: null, anonymous_ok: false },
  { mime: "application/x-7z-compressed", ext: "7z", kind: "file", icon: "archive", cap: null, anonymous_ok: false },
  { mime: "application/vnd.rar", ext: "rar", kind: "file", icon: "archive", cap: null, anonymous_ok: false },
  { mime: "video/mp4", ext: "mp4", kind: "video", icon: "video", cap: null, anonymous_ok: false },
  { mime: "video/webm", ext: "webm", kind: "video", icon: "video", cap: null, anonymous_ok: false },
  { mime: "image/vnd.adobe.photoshop", ext: "psd", kind: "file", icon: "design", cap: null, anonymous_ok: false },
  { mime: "image/svg+xml", ext: "svg", kind: "file", icon: "design", cap: null, anonymous_ok: false },
  { mime: "text/plain", ext: "txt", kind: "file", icon: "text", cap: 5242880, anonymous_ok: true },
  { mime: "text/csv", ext: "csv", kind: "file", icon: "text", cap: 5242880, anonymous_ok: true },
  { mime: "application/octet-stream", ext: "bin", kind: "file", icon: "picture", cap: null, anonymous_ok: false },
];
