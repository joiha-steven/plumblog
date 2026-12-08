/**
 * Adding pictures to the library: the Upload button, drag-and-drop onto the screen and paste.
 * Each file gets a row in the upload tray (fixed, so nothing on the page moves) with progress and
 * Cancel; two at a time go out, the rest wait. A file over 20 MB goes in parts (no hashing, scrubbing or sizes);
 * a picture that big is stored as a file, which the owner is told before it goes. Every
 * other file is hashed first, so a repeat of one the caller already stored answers with that item
 * (the API's `sha256` dedupe) and the screen says so instead of adding a second tile.
 */

import type { Api, ApiError, MediaItem } from "../api/client";
import type { UploadUsage } from "../api/model.gen";
import { h } from "../dom";
import { icon } from "../icons";
import { lang, t } from "../i18n";
import { scrub } from "../scrub/index";
import { limitText, toast } from "../ui";
import type { Tray, TrayRow } from "../tray";
import { isPictureFile, isLarge, mbText, capMb, uploadMaxMb, mediaAccept, Pool, mimeOf, UPLOAD_PARALLEL, faultOf, quotaMessage, refuseMedia, sha256Of, sizesNote, faultFor } from "./logic";

export interface UploadHost {
  api: Api;
  /** The whole screen; pasting works while it is on the page. */
  box: HTMLElement;
  /** The column that takes dropped files. */
  main: HTMLElement;
  /** Where the rows of files being sent, or that failed, go. */
  tray: Tray;
  /** A new picture, for the top of the grid. */
  added(item: MediaItem): void;
  /** A picture the caller already had; `quiet` when other uploads are still showing their rows. */
  existing(item: MediaItem, quiet: boolean): void;
  /** Opens a picture's details. */
  show(item: MediaItem): void;
}

export interface Uploader {
  /** The button and its hidden file input. */
  button: HTMLElement;
  /** "Drop pictures here". */
  hint: HTMLElement;
  /** Sends files as a drop would: those dropped before this module had loaded. */
  add(files: File[]): void;
}

const pct = (n: number): string => String(Math.round(n * 100));

/** The server's refusal of one field. The field name is for the log; the writer gets what it means. */
function refusedText(name: string, field: string | undefined): string {
  if (field === "sha256") return t("admin.media.up_bad_hash", { name });
  if (field === "width" || field === "height") return t("admin.media.up_bad_size", { name });
  if (field === "mime") return t("admin.media.up_bad_type", { name });
  return t("admin.media.up_failed", { name });
}

export function mountUpload(host: UploadHost): Uploader {
  const pool = new Pool(UPLOAD_PARALLEL);
  /** Set once the server refuses a scrubbed body (anonymity mode on): later files go the old way at once. */
  let scrubOff = false;
  /** Files that are sending or waiting and not cancelled: what "other work" means to the screen. */
  let live = 0;

  const input = h("input", { type: "file", multiple: true, accept: mediaAccept(), class: "sr", tabindex: -1, "aria-hidden": "true" });
  input.addEventListener("change", () => {
    add([...(input.files ?? [])]);
    // The same file can be picked again.
    input.value = "";
  });
  // In the page header, its label folding away on phones like "New post"'s: the name is on the button too.
  const button = h("span", { class: "up-add" }, h("button", { type: "button", class: "btn primary", "aria-label": t("admin.media.up_button"), onclick: () => input.click() }, icon("upload"), h("span", { class: "new-label" }, t("admin.media.up_button"))), input);
  const hint = h("p", { class: "drop-hint hint" }, icon("upload"), t("admin.media.up_drop"));

  /** The words for a refused or failed file. */
  const faultText = (fault: ReturnType<typeof faultOf>, name: string, field?: string, err?: ApiError, big = false): string => {
    switch (fault) {
      case "type_refused":
        return t("admin.media.up_type_refused", { name });
      case "anonymity":
        return big ? t("admin.media.up_anonymity_big", { name }) : t("admin.media.up_anonymity", { name });
      case "scrub":
        return t("admin.media.up_scrub", { name });
      case "too_heavy":
        return t("admin.media.up_heavy", { name });
      case "unreadable":
        return t("admin.media.up_unreadable", { name });
      case "too_big":
        // The server's own limit when it names one (a file in parts), else the single upload's.
        return err?.limit_bytes ? t("admin.media.up_size_max", { name, max: mbText(err.limit_bytes) }) : t("admin.media.up_size", { name, max: uploadMaxMb() });
      case "offline":
        return t("admin.media.up_offline", { name });
      case "outdated":
        return t("admin.media.up_outdated", { name });
      case "forbidden":
        return t("admin.media.up_forbidden");
      case "daily_quota": {
        const q = quotaMessage(err ?? {}, lang(), Date.now());
        if (q.key === "up_daily_quota_over") return t("admin.media.up_daily_quota_over", q.args);
        if (q.key === "up_daily_quota_off") return t("admin.media.up_daily_quota_off");
        return q.key === "up_daily_quota" ? t("admin.media.up_daily_quota", q.args) : t("admin.media.up_daily_quota_short", q.args);
      }
      case "db_limit":
        return (err && limitText(err)) ?? t("admin.media.up_failed", { name });
      case "rate_limited":
        return t("admin.media.up_rate_limited");
      case "refused":
        return refusedText(name, field);
      default:
        return t("admin.media.up_failed", { name });
    }
  };

  /** A picture over 20 MB is stored as a file: the row says so while it goes up. */
  const asFile = (file: File): boolean => isLarge(file) && isPictureFile(file);

  /** What a Retry keeps: the server's upload, and the bytes it holds (a picture's are the scrubbed ones). */
  interface Session {
    id?: number;
    body?: File;
  }

  /** Gives back what an unfinished upload in parts reserved; the server's cleanup does it after a day if this fails. */
  function drop(session: Session): void {
    const id = session.id;
    delete session.id;
    if (id === undefined) return;
    void host.api.call("DELETE", `/api/v1/media/uploads/${id}`, undefined, true).then((r) => {
      if (!r.ok) console.warn(`admin media: cancelling upload ${id} failed: ${r.error.code} (${r.error.status}); the server's cleanup will remove it`);
    });
  }

  /** `session` carries an upload in parts across Retry: the same upload goes on, the file is not reserved twice. */
  function send(file: File, row: TrayRow, session: Session = {}): void {
    const ctl = new AbortController();
    // Once the upload is being completed a cancel can no longer stop it: the row stays until the answer.
    let completing = false;
    live++;
    let ended = false;
    const end = (): void => {
      if (!ended) live--;
      ended = true;
    };
    row.run(file.name, () => completing || (ctl.abort(), end(), row.remove(), drop(session)), undefined, asFile(file) ? t("admin.media.up_big_row") : undefined);
    row.progress({ share: 0, status: t("admin.media.up_waiting") });
    const progress = (sent: number): void => row.progress({ share: sent, status: sent >= 1 ? t("admin.media.up_saving") : t("admin.media.up_sending", { percent: pct(sent) }) });
    pool.add(async () => {
      try {
        await run();
      } finally {
        end();
      }
    });
    /** Scrubs (when asked to) and hashes the bytes that will be sent, then sends them. */
    async function attempt(original: File, scrubIt: boolean): Promise<Awaited<ReturnType<UploadHost["api"]["upload"]>>> {
      let body = original;
      let scrubbed = false;
      if (scrubIt) {
        const s = await scrub(original, ctl.signal).catch(() => ({ kind: "server" as const }));
        if (s.kind === "ok") [body, scrubbed] = [s.file, true];
      }
      let sha: string | undefined;
      try {
        sha = await sha256Of(body);
      } catch (e) {
        // Without the hash the file still goes; only the repeat check is lost.
        console.error(`admin media: hashing ${original.name} failed`, e);
      }
      if (sha === undefined) console.error(`admin media: ${original.name} is sent without a sha256 (no hash from this browser); a repeat will not be recognised`);
      // A scrubbed body needs its hash (R2 checks it): without one it goes the old way.
      if (scrubbed && sha === undefined) [body, scrubbed] = [original, false];
      if (ctl.signal.aborted) return { ok: false, error: { code: "cancelled", status: 0 } };
      progress(0);
      return host.api.upload(body, progress, ctl.signal, sha, scrubbed);
    }

    /** The whole file in parts: no hash, scrub or sizes. A lost connection shows "Reconnecting" and resumes. */
    async function parts(): Promise<Awaited<ReturnType<UploadHost["api"]["uploadParts"]>>> {
      let body = file;
      const picture = isPictureFile(file);
      if (picture && session.body) body = session.body;
      else if (picture) {
        // Location comes off in the browser before the file is split (owner rule), never on the server: it cannot hold 20 MB+ of picture.
        // The scrub reads the file's own type; a picture the browser gave none (it is named by its extension) is told it.
        const mime = mimeOf(file) ?? file.type;
        const typed = file.type === mime ? file : new File([file], file.name, { type: mime, lastModified: file.lastModified });
        const s = await scrub(typed, ctl.signal).catch(() => ({ kind: "server" as const }));
        if (ctl.signal.aborted) return { ok: false, error: { code: "cancelled", status: 0 } };
        if (s.kind !== "ok") {
          console.error(`admin media: ${file.name} could not be scrubbed here, and a picture this big cannot be scrubbed on the server: nothing is sent`);
          return { ok: false, error: { code: "input.invalid", status: 0, field: "scrub" } };
        }
        body = s.file;
        session.body = body;
        // Under 20 MB now it goes as an ordinary picture, not as a file: the row's note about files no longer holds.
        if (!isLarge(body)) row.progress({ hint: "" });
      }
      const total = mbText(body.size);
      let share = 0;
      const sending = (): string => (share >= 1 ? t("admin.media.up_saving") : t("admin.media.up_sending_mb", { percent: pct(share), total }));
      if (!isLarge(body)) {
        // Scrubbing took it under 20 MB: it is an ordinary picture now, and goes the single way.
        const sha = await sha256Of(body).catch(() => undefined);
        if (sha === undefined) return { ok: false, error: { code: "input.invalid", status: 0 } };
        return host.api.upload(body, (sent) => row.progress({ share: sent, status: t("admin.media.up_sending", { percent: pct(sent) }) }), ctl.signal, sha, true);
      }
      return host.api.uploadParts(body, {
        scrubbed: picture,
        session,
        completing: () => (completing = true),
        signal: ctl.signal,
        progress: (sent) => ((share = sent), row.progress({ share, status: sending() })),
        waiting: (on) => row.progress({ status: on ? t("admin.media.up_reconnecting") : sending() }),
      });
    }

    async function run(): Promise<void> {
      if (ctl.signal.aborted) return;
      row.progress({ status: t("admin.media.up_preparing") });
      if (isLarge(file)) return finish(await parts());
      // Location comes off here, so the Worker can store the body unread (decision 2026-12-07-upload-stream);
      // where this cannot (no worker, an unreadable file, anonymity mode on) the old path sends the original.
      // Only a picture is scrubbed: a PDF or video (up to 20 MB) goes as it is.
      let r = await attempt(file, !scrubOff && isPictureFile(file));
      if (!r.ok && r.error.field === "scrubbed" && (r.error.status === 409 || r.error.status === 403)) {
        // Anonymity mode is on (or the session may not): the server scrubs everything itself.
        scrubOff = true;
        r = await attempt(file, false);
      }
      return finish(r);
    }

    async function finish(r: Awaited<ReturnType<UploadHost["api"]["upload"]>>): Promise<void> {
      if (ctl.signal.aborted || (!r.ok && r.error.code === "cancelled")) return row.remove();
      if (!r.ok) {
        if (r.error.code === "auth.unauthenticated") return row.remove();
        console.error(`admin media: uploading ${file.name} failed: ${r.error.code} (${r.error.status})${r.error.field ? ` on ${r.error.field}` : ""}`);
        const fault = await faultFor(host.api, r.error, file.size);
        const text = faultText(fault, file.name, r.error.field, r.error, isLarge(file));
        // The screen was left (or the row removed) while it was out: a toast, as for a success.
        if (!row.el.isConnected) return (drop(session), toast(text, 8000));
        // Past the daily cap another try is refused until 00:00 UTC: no Retry button. The same for
        // D1's limit, but only when the text names its reset (no `resets_at`: the plain failure, with Retry).
        // After a deploy only a reload loads the picture code again: Retry reloads (as `chunkFailed` does).
        if (fault === "outdated") return row.fail(text, () => location.reload(), () => drop(session));
        // Over the largest file: the same file fails the same way, so no Retry.
        const spent = fault === "daily_quota" || fault === "too_big" || (fault === "db_limit" && limitText(r.error) !== undefined) || fault === "scrub";
        // No Retry means the upload cannot go on: what it reserved is given back now. With Retry it is kept, and Dismiss gives it back.
        if (spent) drop(session);
        return row.fail(text, spent ? undefined : () => send(file, row, session), () => drop(session));
      }
      const item = r.value.item;
      if (r.value.existing) {
        const open = h("button", { type: "button", class: "btn quiet", onclick: () => host.show(item) }, t("admin.media.up_show"));
        row.note("dup", t("admin.media.up_exists", { name: file.name }), { actions: [open] });
        // On a phone the details replace the grid, and the row clears itself, so the message is also a toast.
        toast(t("admin.media.up_exists", { name: file.name }), 6000);
        end();
        host.existing(item, live > 0);
        return;
      }
      host.added(item);
      toast(t("admin.media.up_added", { name: file.name }));
      // The picture is usable now. The sizes go on after the pool slot is free, so the next
      // file's original is not held back by encoding (the encoder queues its own work).
      // Only a picture has sizes; a file or video is done once it is stored.
      if (item.kind === "picture") void sizes(file, item, row, ctl);
      else row.done();
    }
  }

  /**
   * Makes and stores the AVIF and WebP sizes of a picture just stored. Never throws and never
   * leaves the original in doubt: whatever fails ends as one plain message in the row.
   */
  async function sizes(file: File, item: MediaItem, row: TrayRow, ctl: AbortController): Promise<void> {
    row.run(file.name, () => ctl.abort());
    row.progress({ share: 0, status: t("admin.media.up_sizing") });
    const show = (done: number, total: number, storing: boolean): void => {
      const n = { done: String(done), total: String(total) };
      row.progress({ share: total > 0 ? done / total : 0, status: storing ? t("admin.media.up_storing", n) : t("admin.media.up_sizing_n", n) });
    };
    let made = 0;
    let skipped: { reason: string; mime?: string; width?: number }[] = [];
    let storeFailed = false;
    try {
      // The encoder is its own chunk (and its wasm a file of its own), fetched only here.
      const make = host.api.encoder ? await host.api.encoder() : (await import("../encode/index")).makeVariants;
      const r = await make(file, { signal: ctl.signal, onProgress: (p) => show(p.done, p.total, false) });
      skipped = r.skipped;
      if (skipped.length) console.warn(`admin media: ${file.name}: sizes skipped: ${skipped.map((s) => `${s.reason}${s.mime ? ` ${s.mime}` : ""}${s.width ? ` ${s.width}` : ""}`).join(", ")}`);
      for (const [i, v] of r.variants.entries()) {
        if (ctl.signal.aborted) break;
        show(i, r.variants.length, true);
        const res = await host.api.addVariant(item.id, v, ctl.signal);
        if (ctl.signal.aborted) break;
        // 409 on the width: that slot already holds these sizes' place, which is as good as stored.
        if (res.ok || (res.error.code === "store.conflict" && res.error.field === "width")) {
          made++;
          continue;
        }
        console.error(`admin media: storing the ${v.mime} ${v.width} size of ${file.name} failed: ${res.error.code} (${res.error.status})${res.error.field ? ` on ${res.error.field}` : ""}`);
        storeFailed = true;
        break;
      }
    } catch (e) {
      if (!ctl.signal.aborted) {
        // A chunk that would not load, or a bug: the original stays and the row says so.
        console.error(`admin media: making the sizes of ${file.name} failed`, e);
        skipped = [{ reason: "encoder_unavailable" }];
      }
    }
    const note = sizesNote({ cancelled: ctl.signal.aborted, storeFailed, made, skipped });
    if (!note) return row.done();
    // i18n: admin.media.up_sizes_cancelled admin.media.up_sizes_store admin.media.up_sizes_none admin.media.up_sizes_big admin.media.up_sizes_slow admin.media.up_sizes_unreadable admin.media.up_sizes_no_avif admin.media.up_sizes_some
    const text = t(`admin.media.up_sizes_${note}`, { name: file.name });
    if (!row.el.isConnected) return toast(text, 8000);
    row.note("note", text);
  }

  /**
   * A file over 20 MB: refused before anything is sent when it is over the largest file (the setting,
   * read now; unreadable, the server decides), and a picture is first told it will be attached as a file.
   */
  async function gate(file: File, row: TrayRow): Promise<void> {
    const ctl = new AbortController();
    row.run(file.name, () => (ctl.abort(), row.remove()));
    row.progress({ status: t("admin.media.up_preparing") });
    const u = await host.api.call<UploadUsage>("GET", "/api/v1/media/usage");
    if (ctl.signal.aborted) return;
    if (!u.ok) console.warn(`admin media: the largest file could not be read (${u.error.code}); the server will decide`);
    if (u.ok && file.size > u.value.file_max_bytes) return row.fail(t("admin.media.up_size_max", { name: file.name, max: mbText(u.value.file_max_bytes) }));
    if (!isPictureFile(file)) return send(file, row);
    const go = h("button", { type: "button", class: "btn", onclick: () => send(file, row) }, t("admin.media.up_big_go"));
    row.note("note", t("admin.media.up_big", { name: file.name }), { actions: [go], dismissLabel: t("admin.media.cancel"), pending: true });
  }

  /** Checks each file, then queues it; a refused one says why and nothing is sent. */
  function add(files: File[]): void {
    for (const file of files) {
      const row = host.tray.add();
      const no = refuseMedia(file);
      if (no) row.fail(no === "type" ? t("admin.media.up_type", { name: file.name }) : t("admin.media.up_size", { name: file.name, max: capMb(mimeOf(file)) }));
      else if (isLarge(file)) void gate(file, row);
      else send(file, row);
    }
  }

  // ---- drop -----------------------------------------------------------------------------
  const hasFiles = (e: DragEvent): boolean => e.dataTransfer?.types.includes("Files") ?? false;
  let depth = 0;
  host.main.classList.add("drop");
  host.main.addEventListener("dragenter", (e) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    depth++;
    host.main.classList.add("over");
  });
  host.main.addEventListener("dragover", (e) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
  });
  host.main.addEventListener("dragleave", (e) => {
    if (!hasFiles(e)) return;
    depth = Math.max(0, depth - 1);
    if (depth === 0) host.main.classList.remove("over");
  });
  host.main.addEventListener("drop", (e) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    depth = 0;
    host.main.classList.remove("over");
    add([...(e.dataTransfer?.files ?? [])]);
  });

  // ---- paste ----------------------------------------------------------------------------
  const onPaste = (e: ClipboardEvent): void => {
    // The screen is gone: this listener goes with it.
    if (!host.box.isConnected) return document.removeEventListener("paste", onPaste);
    // Words pasted into the description (or any field) stay words.
    if (e.target instanceof HTMLElement && e.target.closest("input, textarea, [contenteditable]")) return;
    // The full-screen viewer is open over the screen.
    if (document.querySelector(".lb")) return;
    const files = [...(e.clipboardData?.files ?? [])];
    if (!files.length) return;
    e.preventDefault();
    add(files);
  };
  document.addEventListener("paste", onPaste);

  return { button, hint, add };
}
