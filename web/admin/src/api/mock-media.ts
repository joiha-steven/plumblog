//! The mock's media library: list, alt text, delete, uploads (whole and in parts) and the AVIF encoder stub.

import me from "../../fixtures/me.json";
import { MEDIA_TYPES } from "./media-types.gen";
import { mimeOf } from "../media/kinds";
import posts from "../../fixtures/posts.json";
import { type Api, type Encoder, type MediaItem, type MediaPage, type Result, fail } from "./client";

export const PAGE = 20;
export const nextResetAt = (now: number): number => (Math.floor(now / 86_400_000) + 1) * 86_400_000;

/** What the media methods share with the rest of the mock: its delay, its offline/error answers, its library and role. */
interface Shared {
  settle: () => Promise<void>;
  down: <T>() => Result<T> | undefined;
  library: MediaItem[];
  role: string;
}

type MediaApi = Pick<Api, "media" | "mediaItem" | "setMediaAlt" | "deleteMedia" | "upload" | "uploadParts" | "addVariant" | "original" | "encoder">;

export function mediaMock(params: URLSearchParams, { settle, down, library, role }: Shared): MediaApi {
  const mode = params.get("mock");
  const up = params.get("upload");
  let mediaId = 100;
  const sizes = params.get("sizes");
  const encoder: Encoder = async (_file, { signal, onProgress }) => {
    const total = 4;
    for (let done = 1; done <= total; done++) {
      await new Promise((r) => {
        const id = setTimeout(r, sizes === "slow" ? 5000 : 200);
        signal?.addEventListener("abort", () => (clearTimeout(id), r(undefined)), { once: true });
      });
      if (signal?.aborted) throw new DOMException("aborted", "AbortError");
      if (sizes === "none") return { variants: [], skipped: [{ reason: "encoder_unavailable" }] };
      onProgress?.({ done, total });
    }
    const v = (mime: "image/avif" | "image/webp", width: number) => ({ mime, width, height: width, bytes: new Uint8Array(4), sha256: "0".repeat(64) });
    if (sizes === "part") return { variants: [v("image/webp", 480), v("image/webp", 960)], skipped: [{ reason: "encoder_unavailable", mime: "image/avif" }] };
    return { variants: [v("image/avif", 480), v("image/webp", 480)], skipped: [] };
  };
  return {
    // The library lives in memory like the posts; `usage` is kept beside each item and sent only with one.
    async media(q) {
      await settle();
      // `?media=error`: the library fails while the rest of the admin works.
      if (params.get("media") === "error") return fail("internal", 500);
      const bad = down<MediaPage>();
      if (bad) return bad;
      // Keyset like the server: newest first, the cursor is the last item's "created_at.id".
      let before: [number, number] | undefined;
      if (q.cursor !== undefined) {
        const [at, id] = atob(q.cursor).split(".").map(Number);
        if (!Number.isInteger(at) || !Number.isInteger(id)) return fail("input.invalid", 400, { field: "cursor" });
        before = [at as number, id as number];
      }
      const limit = q.limit ?? PAGE;
      const all = (mode === "empty" ? [] : library)
        .filter((m) => (!q.missing_alt || m.alt === "") && (!q.unused || !m.usage?.length) && (q.kind === undefined || q.kind.split(",").includes(m.kind)))
        .sort((a, b) => b.created_at - a.created_at || b.id - a.id)
        .filter((m) => !before || m.created_at < before[0] || (m.created_at === before[0] && m.id < before[1]));
      const page = all.slice(0, limit);
      const last = page[page.length - 1];
      const media = page.map(({ usage: _u, ...m }) => m);
      return { ok: true, value: { media, next_cursor: all.length > limit && last ? btoa(`${last.created_at}.${last.id}`) : null } };
    },
    async mediaItem(id) {
      await settle();
      const bad = down<MediaItem>();
      if (bad) return bad;
      const m = library.find((x) => x.id === id);
      return m ? { ok: true, value: structuredClone(m) } : fail("store.not_found", 404);
    },
    async setMediaAlt(id, alt) {
      await settle();
      const bad = down<MediaItem>();
      if (bad) return bad;
      const m = library.find((x) => x.id === id);
      if (!m) return fail("store.not_found", 404);
      m.alt = alt;
      return { ok: true, value: structuredClone(m) };
    },
    async deleteMedia(id) {
      await settle();
      const bad = down<undefined>();
      if (bad) return bad;
      const m = library.find((x) => x.id === id);
      if (!m) return fail("store.not_found", 404);
      if (m.uploaded_by !== me.user.id && role !== "owner") return fail("auth.forbidden", 403);
      if (m.usage?.length) return fail("store.conflict", 409, { posts: [...m.usage] });
      library.splice(library.indexOf(m), 1);
      return { ok: true, value: undefined };
    },
    // Sends nothing: progress over a second or two, then the picture from this browser.
    async upload(file, progress, signal) {
      if (mode === "offline") return fail("network", 0);
      const steps = 12;
      for (let i = 1; i <= steps; i++) {
        await new Promise((r) => {
          const id = setTimeout(r, up === "slow" ? 1700 : 120);
          signal?.addEventListener("abort", () => (clearTimeout(id), r(undefined)), { once: true });
        });
        if (signal?.aborted) return fail("cancelled", 0);
        if (up === "fail" && i > steps / 2) return fail("internal", 500);
        // `?upload=heavy`: Cloudflare's error page for a Worker out of CPU.
        if (up === "heavy" && i > steps / 2) return fail("bad_response", 503);
        if (up === "quota" && i > 2) return fail("media.daily_quota", 429, { limit_bytes: 2 * 2 ** 30, left_bytes: Math.round(0.1 * 2 ** 30), resets_at: nextResetAt(Date.now()) });
        progress(i / steps);
      }
      const url = URL.createObjectURL(file);
      const size = await new Promise<[number, number]>((resolve) => {
        const img = new Image();
        img.onload = () => resolve([img.naturalWidth, img.naturalHeight]);
        img.onerror = () => resolve([0, 0]);
        img.src = url;
      });
      if (up === "refuse") return fail("input.invalid", 400, { field: "sha256" });
      // `?upload=dup`: the caller's own first picture answers, as the server does for a known hash.
      const known = up === "dup" ? library[0] : undefined;
      if (known) return { ok: true, value: { id: known.id, url: known.src, width: known.width, height: known.height, item: known, existing: true } };
      const mime = mimeOf(file) ?? file.type;
      const kind = MEDIA_TYPES.find((x) => x.mime === mime)?.kind ?? "picture";
      const px = kind === "picture" ? size : null;
      const item: MediaItem = { id: ++mediaId, src: url, mime, bytes: file.size, kind, width: px?.[0] ?? null, height: px?.[1] ?? null, alt: "", variants: [], uploaded_by: me.user.id, created_at: Date.now() };
      library.unshift(item);
      return { ok: true, value: { id: item.id, url, width: item.width, height: item.height, item, existing: false } };
    },
    // Sends nothing: a part at a time, then the file as a file (a picture over 20 MB is one). `?upload=half` stops at 40% until cancelled.
    async uploadParts(file, o) {
      if (mode === "offline") return fail("network", 0);
      const steps = 10;
      for (let i = 1; i <= steps; i++) {
        await new Promise((r) => {
          const id = setTimeout(r, up === "slow" ? 1700 : 300);
          o.signal?.addEventListener("abort", () => (clearTimeout(id), r(undefined)), { once: true });
        });
        if (o.signal?.aborted) return fail("cancelled", 0);
        if (up === "fail" && i > steps / 2) return fail("internal", 500);
        o.progress(i / steps);
        if (up === "half" && i === 4) await new Promise((r) => o.signal?.addEventListener("abort", () => r(undefined), { once: true }));
      }
      const mime = mimeOf(file) ?? file.type;
      const known = MEDIA_TYPES.find((x) => x.mime === mime);
      // As the server stores it: a picture this big is a file with no sizes.
      const stored = known?.kind === "picture" ? "application/octet-stream" : mime;
      const item: MediaItem = { id: ++mediaId, src: `/media/${mediaId}/${encodeURIComponent(file.name)}`, mime: stored, bytes: file.size, kind: known?.kind === "picture" ? "file" : (known?.kind ?? "file"), width: null, height: null, alt: "", variants: [], uploaded_by: me.user.id, created_at: Date.now() };
      library.unshift(item);
      return { ok: true, value: { id: item.id, url: item.src, width: null, height: null, item, existing: false } };
    },
    async addVariant(id, v, signal) {
      await new Promise((r) => setTimeout(r, 150));
      if (signal?.aborted) return fail("cancelled", 0);
      if (sizes === "store") return fail("internal", 500);
      const m = library.find((x) => x.id === id);
      if (!m) return fail("store.not_found", 404);
      m.variants = [...(m.variants ?? []).filter((x) => !(x.mime === v.mime && x.width === v.width)), { mime: v.mime, width: v.width }];
      return { ok: true, value: structuredClone(m) };
    },
    async original(id, signal) {
      if (signal?.aborted) return fail("cancelled", 0);
      const m = library.find((x) => x.id === id);
      if (!m) return fail("store.not_found", 404);
      if (m.uploaded_by !== me.user.id && role !== "owner") return fail("auth.forbidden", 403);
      // The mock's encoder needs no real picture.
      return { ok: true, value: new Blob([], { type: m.mime }) };
    },
    // `?sizes=slow` makes sizes for 20 s, `none` finds no encoder, `part` makes WebP only, `store` fails every size's POST.
    encoder: async () => encoder,
  };
}
