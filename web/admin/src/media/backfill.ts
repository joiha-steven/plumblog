/**
 * "Make sizes" for pictures stored before the encoder existed. The server is the only state:
 * the pictures without `variants` are the work, so a stop, a reload or a crash loses nothing and
 * a rerun picks up what is left. One picture at a time (its bytes are dropped before the next),
 * in the browser, through the same encoder and `addVariant` the upload uses.
 */

import type { Api, Encoder, MediaItem, Me } from "../api/client";
import { h } from "../dom";
import { icon } from "../icons";
import { t } from "../i18n";
import { type BackfillWhy, SCAN_PAGE, backfillOutcome, lacksSizes, nameOf, planBackfill } from "./logic";

export interface BackfillHost {
  api: Api;
  me: Me;
  /** The whole screen; a run ends when it leaves the page. */
  box: HTMLElement;
  /**
   * Puts the panel under the grid ("bottom": where the count appears late without moving anything
   * on screen) or under the filters ("top": while a run or its result needs to be seen).
   */
  place(panel: HTMLElement, where: "top" | "bottom"): void;
}

interface Totals {
  made: number;
  failed: { name: string; why: BackfillWhy }[];
  /** Pictures the server refused with 403 mid-run (the list said they were ours). */
  refused: number;
}

/** Every picture without sizes, paging through the library; null if a page could not be read. */
async function scan(api: Api, alive: () => boolean): Promise<MediaItem[] | null> {
  const found: MediaItem[] = [];
  let cursor: string | undefined;
  for (;;) {
    const r = await api.media(cursor === undefined ? { limit: SCAN_PAGE } : { limit: SCAN_PAGE, cursor });
    if (!alive()) return null;
    if (!r.ok) {
      console.error(`admin media: looking for pictures without sizes failed: ${r.error.code} (${r.error.status})`);
      return null;
    }
    found.push(...r.value.media.filter(lacksSizes));
    if (r.value.next_cursor === null) return found;
    cursor = r.value.next_cursor;
  }
}

/** The stored original's bytes (the API's `original` route). */
async function fetchOriginal(id: number, signal: AbortSignal): Promise<Blob | { status: number }> {
  try {
    const res = await fetch(`/api/v1/media/${id}/original`, { credentials: "same-origin", signal });
    return res.ok ? await res.blob() : { status: res.status };
  } catch (e) {
    if (!signal.aborted) console.error(`admin media: reading the original of picture ${id} failed`, e);
    return { status: 0 };
  }
}

/** Mounts the panel; the returned function starts the look for pictures without sizes (call it once the grid is drawn, so the walk never competes with it). */
export function mountBackfill(host: BackfillHost): () => void {
  const { api } = host;
  const panel = h("div", { class: "bf" });
  panel.hidden = true;
  const place = (where: "top" | "bottom"): void => {
    panel.classList.toggle("bf-top", where === "top");
    host.place(panel, where);
  };
  const alive = (): boolean => host.box.isConnected;
  let running = false;
  place("bottom");

  const show = (...rows: HTMLElement[]): void => {
    panel.replaceChildren(...rows);
    panel.hidden = rows.length === 0;
  };

  async function idle(): Promise<void> {
    const found = await scan(api, alive);
    if (!found || running) return;
    place("bottom");
    const { todo, notYours } = planBackfill(found, host.me);
    if (!todo.length && !notYours) return show();
    const text = [t("admin.media.bf_count", { n: String(todo.length + notYours) })];
    if (notYours) text.push(t("admin.media.bf_others", { n: String(notYours) }));
    const acts = h("div", { class: "up-acts" });
    if (todo.length) acts.append(h("button", { type: "button", class: "btn", onclick: () => void run(todo, notYours) }, t("admin.media.bf_button")));
    show(h("div", { class: "bf-row" }, h("p", { class: "up-msg", role: "status" }, text.join(" ")), acts));
  }

  async function run(todo: MediaItem[], notYours: number): Promise<void> {
    if (running) return;
    running = true;
    // A click moved things anyway: the run is shown where it is seen.
    place("top");
    const ctl = new AbortController();
    // Leaving the screen ends the run (the next visit shows what is left); a local check, no request.
    const watch = setInterval(() => void over(), 400);
    // Also checked between steps, so a quick picture cannot start the next one after the screen is gone.
    const over = (): boolean => {
      if (!alive()) ctl.abort();
      return ctl.signal.aborted;
    };
    const totals: Totals = { made: 0, failed: [], refused: 0 };

    const bar = h("i", {});
    bar.style.transform = "scaleX(0)";
    const track = h("div", { class: "up-bar", role: "progressbar", "aria-label": t("admin.media.bf_button"), "aria-valuemin": 0, "aria-valuemax": 100, "aria-valuenow": 0 }, bar);
    const label = h("b", { class: "up-name", role: "status" });
    const stop = h("button", { type: "button", class: "btn quiet", onclick: () => ctl.abort() }, t("admin.media.bf_stop"));
    show(h("div", { class: "bf-row" }, h("div", { class: "up-head" }, label), track, h("div", { class: "up-acts" }, stop)));
    panel.scrollIntoView({ block: "nearest" });

    const step = (i: number, name: string): void => {
      label.textContent = t("admin.media.bf_running", { done: String(i), total: String(todo.length), name });
      const share = todo.length ? i / todo.length : 0;
      bar.style.transform = `scaleX(${share})`;
      track.setAttribute("aria-valuenow", String(Math.round(share * 100)));
    };

    let make: Encoder | undefined;
    async function one(item: MediaItem, name: string): Promise<"done" | "refused" | BackfillWhy> {
      let blob: Blob | { status: number } | undefined = await fetchOriginal(item.id, ctl.signal);
      if (ctl.signal.aborted) return "done";
      if (!(blob instanceof Blob)) {
        console.error(`admin media: sizes for ${name}: the original could not be read (${blob.status})`);
        return "original";
      }
      let made = 0;
      let skipped: { reason: string; mime?: string; width?: number }[] = [];
      let storeFailed = false;
      try {
        // The encoder is its own chunk, fetched when the first picture needs it.
        make ??= api.encoder ? await api.encoder() : (await import("../encode/index")).makeVariants;
        const r = await make(blob, { signal: ctl.signal });
        blob = undefined;
        skipped = r.skipped;
        if (skipped.length) console.warn(`admin media: ${name}: sizes skipped: ${skipped.map((s) => `${s.reason}${s.mime ? ` ${s.mime}` : ""}${s.width ? ` ${s.width}` : ""}`).join(", ")}`);
        for (const v of r.variants) {
          if (over()) return "done";
          const res = await api.addVariant(item.id, v, ctl.signal);
          if (ctl.signal.aborted) return "done";
          // 409 on the width: that size is already there, which is as good as stored.
          if (res.ok || (res.error.code === "store.conflict" && res.error.field === "width")) {
            made++;
            continue;
          }
          console.error(`admin media: storing the ${v.mime} ${v.width} size of ${name} failed: ${res.error.code} (${res.error.status})${res.error.field ? ` on ${res.error.field}` : ""}`);
          // Not ours after all: nothing more is sent for this picture.
          if (res.error.code === "auth.forbidden") return "refused";
          storeFailed = true;
          break;
        }
      } catch (e) {
        if (ctl.signal.aborted) return "done";
        console.error(`admin media: making the sizes of ${name} failed`, e);
        skipped = [{ reason: "encoder_unavailable" }];
      }
      return backfillOutcome({ storeFailed, made, skipped });
    }

    try {
      for (const [i, item] of todo.entries()) {
        if (over()) break;
        const name = nameOf(item.src);
        step(i + 1, name);
        const why = await one(item, name);
        if (over()) break;
        if (why === "done") totals.made++;
        else if (why === "refused") totals.refused++;
        else totals.failed.push({ name, why });
      }
    } finally {
      clearInterval(watch);
      running = false;
    }
    if (!alive()) return;
    finish(totals, notYours + totals.refused, ctl.signal.aborted);
  }

  function finish(totals: Totals, notYours: number, stopped: boolean): void {
    const dismiss = h("button", { type: "button", class: "btn quiet", onclick: () => void idle() }, t("admin.media.up_dismiss"));
    const made = { made: String(totals.made) };
    const line = stopped ? t("admin.media.bf_stopped", made) : t("admin.media.bf_done", made);
    const msg = h("p", { class: "up-msg", role: "status" }, icon(totals.failed.length ? "alert" : "check"), line);
    const extra: HTMLElement[] = [];
    if (notYours) extra.push(h("p", { class: "bf-line" }, t("admin.media.bf_not_yours", { n: String(notYours) })));
    if (totals.failed.length) {
      // i18n: admin.media.bf_why_original admin.media.bf_why_store admin.media.bf_why_none admin.media.bf_why_big admin.media.bf_why_slow admin.media.bf_why_unreadable
      const items = totals.failed.map((f) => h("li", {}, t(`admin.media.bf_why_${f.why}`, { name: f.name })));
      extra.push(h("p", { class: "bf-line" }, t("admin.media.bf_failed", { n: String(totals.failed.length) })), h("ul", { class: "bf-list" }, ...items));
    }
    show(h("div", { class: `bf-row bf-end${totals.failed.length ? " is-note" : ""}` }, h("div", { class: "bf-text" }, msg, ...extra), h("div", { class: "up-acts" }, dismiss)));
  }

  return () => void idle();
}
