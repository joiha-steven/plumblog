/**
 * The editor's preview pane: the Worker renders the draft with the site's theme into a frame
 * (docs/ARCHITECTURE.md, Editor, Preview; decision 2026-12-09-exact-preview). The frame is an
 * opaque-origin sandbox (`allow-scripts`, never `allow-same-origin`), so the theme's own scripts
 * run as they do for a reader and can touch nothing of the admin. The admin cannot read that
 * document, so the page tells it what happened by postMessage (`preview_boot.js` in the Worker);
 * `fromFrame` (preview-logic.ts) decides which messages to believe.
 *
 * Each preview loads into a fresh frame, laid out but invisible,, swapped in once it has applied the colors and
 * the reading position: a frame's first load replaces its blank page instead of adding to the
 * history, so Back still leaves the editor, and a newer preview removes an older one still
 * loading, so a stale answer never wins. The frame is as wide as the pane ("fit"), or renders at
 * a device's real width and is scaled into the pane (decision 2026-12-14-preview-true-size).
 */
import { h } from "../dom";
import { t } from "../i18n";
import { DEVICES, type Device, type Place, type Prefs, type Scheme, WIDTH, fromFrame, newNonce, prefsKey, readPrefs, writePrefs } from "./preview-logic";
import { createStage } from "./preview-stage";

export interface PreviewOpts {
  /** The signed-in user: the device and colors are remembered per user. */
  user: number;
  url: () => string;
  /** The form fields posted: title, body, lang, id, excerpt, tags, series_id, cover_media_id. */
  fields: () => Record<string, string>;
  offline: () => boolean;
  /** Where focus goes when a note without a button goes away (the pressed mode button). */
  fallbackFocus: () => HTMLElement | null | undefined;
  /** Where the writing side is now, for a new frame to open at; undefined when not side by side. */
  place: () => Place | undefined;
  /** The preview was scrolled by its reader to this source line. */
  moved: (line: number) => void;
}

export interface Preview {
  pane: HTMLElement;
  /** Show the draft as it is now, after a short pause. */
  request: () => void;
  /** Scroll the shown page to the writing side's place. */
  follow: (place: Place) => void;
  /** The editor closed: stop listening and drop the frames. */
  dispose: () => void;
}

interface Slot {
  el: HTMLIFrameElement;
  nonce: string;
  ready: boolean;
  /** Reading position the frame last reported. */
  y: number;
  /** What a script of the theme reported: a failure, or a storage call the preview blocks. */
  notice: "" | "script" | "storage";
  /** The scheme the page was last told. */
  scheme: Scheme | undefined;
  timer: ReturnType<typeof setTimeout> | undefined;
}

const FIELDS = ["nonce", "title", "body", "lang", "id", "excerpt", "tags", "series_id", "cover_media_id"] as const;
/**
 * After the frame's load, how long a page that never says `ready` (JSON, a proxy's page) is waited
 * for. Longer than a slow good render: an engine that fires a stray load for the blank page
 * starts this clock before the answer has come.
 */
const SILENT_MS = 4000;
/** From the submit: a request that never answers shows the note too. */
const HUNG_MS = 30000;
/** After `ready`, how long to wait for `applied` before showing the frame anyway. */
const APPLY_MS = 2500;

function stored(user: number): string | null {
  try {
    return localStorage.getItem(prefsKey(user));
  } catch {
    // A browser that keeps nothing: the default shows.
    return null;
  }
}

export function loadPrefs(user: number): Prefs {
  return readPrefs(stored(user), typeof matchMedia === "function" && matchMedia("(prefers-color-scheme: dark)").matches);
}

export function savePrefs(user: number, next: Partial<Prefs>): void {
  try {
    localStorage.setItem(prefsKey(user), writePrefs(stored(user), next));
  } catch {
    // Kept for this visit only.
  }
}

/** The bar's two groups of keys; `pick` is told the one value that changed. */
function previewKeys(pick: (next: Partial<Prefs>) => void) {
  const names: Record<Device, string> = { fit: t("admin.editor.preview_fit"), phone: t("admin.editor.preview_phone"), tablet: t("admin.editor.preview_tablet"), desktop: t("admin.editor.preview_desktop") };
  const tip = (d: Device) => (d === "fit" ? t("admin.editor.preview_fit_tip") : t("admin.editor.preview_device_tip", { name: names[d], w: WIDTH[d] }));
  const schemes: Record<Scheme, string> = { light: t("admin.editor.preview_light"), dark: t("admin.editor.preview_dark") };
  const deviceKeys = DEVICES.map((d) =>
    h("button", { type: "button", title: tip(d), onclick: () => pick({ device: d }) }, names[d]),
  );
  const schemeKeys = (["light", "dark"] as const).map((s) => h("button", { type: "button", onclick: () => pick({ scheme: s }) }, schemes[s]));
  const bar = h(
    "div",
    { class: "pv-bar" },
    h("div", { class: "seg", role: "group", "aria-label": t("admin.editor.preview_device") }, ...deviceKeys),
    h("div", { class: "seg", role: "group", "aria-label": t("admin.editor.preview_scheme") }, ...schemeKeys),
  );
  /** Marks the keys of the current choice. */
  const draw = (p: Prefs) => {
    DEVICES.forEach((d, i) => deviceKeys[i]?.setAttribute("aria-pressed", String(d === p.device)));
    (["light", "dark"] as const).forEach((s, i) => schemeKeys[i]?.setAttribute("aria-pressed", String(s === p.scheme)));
  };
  return { bar, draw };
}

/** The one-line notice above the page, and what it says for each kind. */
function previewWarn() {
  const el = h("div", { class: "pv-warn", role: "status", hidden: true });
  const set = (n: Slot["notice"]) => {
    el.hidden = n === "";
    el.textContent = n === "storage" ? t("admin.editor.preview_storage_blocked") : n === "script" ? t("admin.editor.preview_script_error") : "";
  };
  return { el, set };
}

export function createPreview(o: PreviewOpts): Preview {
  let prefs = loadPrefs(o.user);
  const inputs = Object.fromEntries(FIELDS.map((n) => [n, h("input", { type: "hidden", name: n })])) as Record<(typeof FIELDS)[number], HTMLInputElement>;
  const form = h("form", { method: "post", class: "sr", "aria-hidden": "true" }, ...Object.values(inputs));
  const stage = createStage();
  const { view } = stage;
  const { el: warn, set: setWarn } = previewWarn();

  /* ---------- the device and color switches ---------- */
  const keys = previewKeys((next) => pick({ ...prefs, ...next }));
  const { bar, draw } = keys;
  const pane = h("div", { class: "pane ed-preview" }, form, bar, warn, stage.el);

  let frame: Slot | undefined;
  /** The frame still loading; a newer preview removes it, which cancels its request. */
  let pending: Slot | undefined;
  let count = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  const post = (s: Slot | undefined, msg: Record<string, unknown>) => s?.el.contentWindow?.postMessage({ pb: "preview", n: s.nonce, ...msg }, "*");
  const fit = () => stage.fit(prefs.device);
  const follow = (place: Place) => post(frame, { k: "goto", ...stage.toFrame(place) });
  const pick = (next: Prefs) => {
    const schemeChanged = next.scheme !== prefs.scheme;
    prefs = next;
    savePrefs(o.user, { device: prefs.device, ...(schemeChanged ? { scheme: prefs.scheme } : {}) });
    draw(prefs);
    fit();
    // The page is told, not reloaded: a switch of colors keeps the reading position. A frame still
    // loading is told too once it has taken its `init` (before that, `init` carries the new one).
    if (!schemeChanged) return;
    for (const s of [frame, pending]) {
      if (s && (s === frame || s.ready)) {
        post(s, { k: "scheme", scheme: prefs.scheme });
        s.scheme = prefs.scheme;
      }
    }
  };
  draw(prefs);
  fit();
  const resize = typeof ResizeObserver === "function" ? new ResizeObserver(fit) : undefined;
  resize?.observe(stage.el);

  /* ---------- notes and swaps ---------- */
  const drop = (s: Slot | undefined) => {
    if (!s) return;
    clearTimeout(s.timer);
    s.el.remove();
  };
  /** `late` keeps the frame still loading: its answer, if it comes after all, replaces the note. */
  const showNote = (k: "offline" | "error", late?: Slot) => {
    if (!late) {
      drop(pending);
      pending = undefined;
    }
    drop(frame);
    frame = undefined;
    setWarn("");
    stage.showNote(k, () => request(), o.fallbackFocus);
  };
  const commit = (s: Slot) => {
    if (pending !== s) return;
    clearTimeout(s.timer);
    pending = undefined;
    drop(frame);
    frame = s;
    s.el.removeAttribute("data-wait");
    setWarn(s.notice);
    if (s.scheme !== prefs.scheme) post(s, { k: "scheme", scheme: prefs.scheme });
    stage.showPage(s.el);
    const place = o.place();
    if (place) follow(place);
  };
  const fail = (s: Slot, why: string) => {
    if (pending !== s) return;
    console.warn(`preview failed: ${why}`);
    showNote(o.offline() ? "offline" : "error", s);
  };

  /* ---------- what the frame says ---------- */
  const onMessage = (e: MessageEvent) => {
    for (const s of [pending, frame]) {
      if (!s) continue;
      const m = fromFrame(e, s.el.contentWindow, s.nonce);
      if (!m) continue;
      if (m.k === "scroll") {
        s.y = m.y;
        if (s === frame && m.line !== undefined) o.moved(m.line);
      }
      else if (m.k === "script-error") {
        const n = m.s ? "storage" : "script";
        console.warn(`preview: a script of the theme ${m.s ? "used storage, which the preview blocks" : "failed"}: ${m.m}`);
        if (s.notice !== "script") s.notice = n;
        if (s === frame) setWarn(s.notice);
      } else if (m.k === "ready" && s === pending) {
        s.ready = true;
        clearTimeout(s.timer);
        s.scheme = prefs.scheme;
        const place = o.place();
        post(s, { k: "init", scheme: prefs.scheme, y: frame?.y ?? 0, ...(place && stage.toFrame(place)) });
        s.timer = setTimeout(() => commit(s), APPLY_MS);
      } else if (m.k === "applied" && s === pending) commit(s);
      return;
    }
  };
  addEventListener("message", onMessage);

  const load = () => {
    drop(pending);
    const nonce = newNonce();
    const el = h("iframe", { class: "pv-frame", name: `pb-preview-${++count}`, title: t("admin.editor.preview_label"), sandbox: "allow-scripts" });
    el.setAttribute("data-wait", "");
    const s: Slot = { el, nonce, ready: false, y: 0, notice: "", scheme: undefined, timer: undefined };
    pending = s;
    inputs.nonce.value = nonce;
    view.append(el);
    form.target = el.name;
    form.submit();
    s.timer = setTimeout(() => fail(s, `no answer in ${HUNG_MS / 1000} s`), HUNG_MS);
    // After the submit, so the blank page's own load is not taken; a page that never says `ready` is no preview.
    el.addEventListener("load", () => {
      if (pending !== s || s.ready) return;
      clearTimeout(s.timer);
      s.timer = setTimeout(() => fail(s, "the frame never said ready (an API error, a proxy page or no connection)"), SILENT_MS);
    });
  };
  const request = () => {
    clearTimeout(timer);
    timer = setTimeout(() => {
      if (o.offline()) return showNote("offline");
      form.action = o.url();
      for (const [k, v] of Object.entries(o.fields())) if (k in inputs && k !== "nonce") inputs[k as (typeof FIELDS)[number]].value = v;
      load();
    }, 350);
  };
  const dispose = () => {
    removeEventListener("message", onMessage);
    resize?.disconnect();
    clearTimeout(timer);
    drop(pending);
    drop(frame);
    pending = frame = undefined;
  };
  return { pane, request, follow, dispose };
}
