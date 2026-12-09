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
 * loading, so a stale answer never wins. The frame renders at a device's real width and is
 * scaled into the pane, so the layout and the type are the device's.
 */
import { h } from "../dom";
import { icon } from "../icons";
import { t } from "../i18n";
import { DEVICES, type Device, type Prefs, type Scheme, WIDTH, fromFrame, newNonce, prefsKey, readPrefs, scaleFor } from "./preview-logic";

export interface PreviewOpts {
  /** The signed-in user: the device and colors are remembered per user. */
  user: number;
  url: () => string;
  /** The form fields posted: title, body, lang, id, excerpt, tags, series_id, cover_media_id. */
  fields: () => Record<string, string>;
  offline: () => boolean;
  /** Where focus goes when a note without a button goes away (the pressed mode button). */
  fallbackFocus: () => HTMLElement | null | undefined;
}

export interface Preview {
  pane: HTMLElement;
  /** Show the draft as it is now, after a short pause. */
  request: () => void;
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

function loadPrefs(user: number): Prefs {
  let raw: string | null = null;
  try {
    raw = localStorage.getItem(prefsKey(user));
  } catch {
    // A browser that keeps nothing: the default shows.
  }
  return readPrefs(raw, typeof matchMedia === "function" && matchMedia("(prefers-color-scheme: dark)").matches);
}

function savePrefs(user: number, p: Prefs): void {
  try {
    localStorage.setItem(prefsKey(user), JSON.stringify(p));
  } catch {
    // Kept for this visit only.
  }
}

/** The plain note that stands in for the page: offline, or a failure with Try again. */
function previewNote(k: "offline" | "error", retry: () => void): HTMLElement {
  const off = k === "offline";
  return h(
    "div",
    { class: "pv-note" },
    h(
      "div",
      { class: "empty full", role: off ? "status" : "alert" },
      icon(off ? "offline" : "eye"),
      h("strong", {}, off ? t("admin.editor.preview_offline_title") : t("admin.editor.preview_error_title")),
      h("span", {}, off ? t("admin.editor.preview_offline_hint") : t("admin.editor.preview_error_hint")),
      off ? null : h("button", { type: "button", class: "btn", onclick: retry }, t("admin.state.retry")),
    ),
  );
}

/** The bar's two groups of keys; `pick` is told the one value that changed. */
function previewKeys(pick: (next: Partial<Prefs>) => void) {
  const names: Record<Device, string> = { phone: t("admin.editor.preview_phone"), tablet: t("admin.editor.preview_tablet"), desktop: t("admin.editor.preview_desktop") };
  const schemes: Record<Scheme, string> = { light: t("admin.editor.preview_light"), dark: t("admin.editor.preview_dark") };
  const deviceKeys = DEVICES.map((d) =>
    h("button", { type: "button", title: t("admin.editor.preview_device_tip", { name: names[d], w: WIDTH[d] }), onclick: () => pick({ device: d }) }, names[d]),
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

/** Lays the stage out for the device: its width and the scale that fits the pane. */
function fitStage(stage: HTMLElement, device: Device): void {
  stage.style.setProperty("--pv-w", `${WIDTH[device]}px`);
  stage.style.setProperty("--pv-s", String(scaleFor(stage.clientWidth, device)));
}

export function createPreview(o: PreviewOpts): Preview {
  let prefs = loadPrefs(o.user);
  const inputs = Object.fromEntries(FIELDS.map((n) => [n, h("input", { type: "hidden", name: n })])) as Record<(typeof FIELDS)[number], HTMLInputElement>;
  const form = h("form", { method: "post", class: "sr", "aria-hidden": "true" }, ...Object.values(inputs));
  const view = h("div", { class: "pv-view" });
  const stage = h("div", { class: "pv-stage" }, view);
  const { el: warn, set: setWarn } = previewWarn();

  /* ---------- the device and color switches ---------- */
  const keys = previewKeys((next) => pick({ ...prefs, ...next }));
  const { bar, draw } = keys;
  const pane = h("div", { class: "pane ed-preview" }, form, bar, warn, stage);

  let frame: Slot | undefined;
  /** The frame still loading; a newer preview removes it, which cancels its request. */
  let pending: Slot | undefined;
  let count = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  const post = (s: Slot | undefined, msg: Record<string, unknown>) => s?.el.contentWindow?.postMessage({ pb: "preview", n: s.nonce, ...msg }, "*");
  const fit = () => fitStage(stage, prefs.device);
  const pick = (next: Prefs) => {
    const schemeChanged = next.scheme !== prefs.scheme;
    prefs = next;
    savePrefs(o.user, prefs);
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
  resize?.observe(stage);

  /* ---------- notes and swaps ---------- */
  const note = () => stage.querySelector<HTMLElement>(":scope > .pv-note");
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
    const focused = note()?.contains(document.activeElement) ?? false;
    const n = previewNote(k, () => request());
    note()?.remove();
    view.hidden = true;
    stage.append(n);
    // Try again pressed and failed again: focus goes to the new note's button (the offline note
    // has none: the pressed mode button), never to the page.
    if (focused) (n.querySelector("button") ?? o.fallbackFocus())?.focus();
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
    // Focus in the note about to go (its Try again) moves to the page, never drops to the body.
    const focused = note()?.contains(document.activeElement) ?? false;
    note()?.remove();
    view.hidden = false;
    if (focused) s.el.focus();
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
      if (m.k === "scroll") s.y = m.y;
      else if (m.k === "script-error") {
        const n = m.s ? "storage" : "script";
        console.warn(`preview: a script of the theme ${m.s ? "used storage, which the preview blocks" : "failed"}: ${m.m}`);
        if (s.notice !== "script") s.notice = n;
        if (s === frame) setWarn(s.notice);
      } else if (m.k === "ready" && s === pending) {
        s.ready = true;
        clearTimeout(s.timer);
        s.scheme = prefs.scheme;
        post(s, { k: "init", scheme: prefs.scheme, y: frame?.y ?? 0 });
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
  return { pane, request, dispose };
}
