/**
 * The post fields in the settings panel (docs/ARCHITECTURE.md, Admin and editor): tags, series,
 * cover image and excerpt. Part of the publish chunk. Every change goes through
 * `host.setFields`, which keeps it with the local draft like a keystroke (index.ts); sending it
 * is autosave's job for a draft and Update's for a live post, never this module's.
 *
 * One field structure: a `.prow` with the label `.k`, the control, an error `p.err` (hidden
 * while empty) and the help `.hint`.
 */

import type { Api, ApiError, MediaItem, Result } from "../api/client";
import type { TagUse } from "../api/model.gen";
import { h } from "../dom";
import { icon } from "../icons";
import { t } from "../i18n";
import { nameOf, refuseFile, sizedSrc } from "../media/logic";
import { closePop, errorHint, limitText, openPop } from "../ui";
import { type TagCache, mountTagPicker, newTagCache } from "../tags/pick";
import { announce, shift } from "../reorder";
import { loadSections, tagChip } from "./tag-chip";
import { EXCERPT_COUNT_FROM, EXCERPT_MAX, excerptLines, excerptPlaceholder } from "./fields-logic";
import { libraryContent } from "./library";
import type { Fields } from "./meta";

/** What the fields keep for one editor mount, across panel redraws. */
export interface FieldsUi {
  /** Tag list pages the picker read, kept while the editor is open. */
  tagCache: TagCache;
  /** Ids of the site's sections (a chip says so in its name), read once; `sectionsAsked` guards the read. */
  sections: Set<number>;
  sectionsAsked: boolean;
  /**
   * Names of tags on the post, by id: the editor's map of `tag_names` from the server copies
   * (index.ts), plus picks and creates; `GET /api/v1/tags/{id}` only for ids none of those named
   * (a local draft's tags from an earlier session).
   */
  names: Map<number, string>;
  /**
   * Tags whose name is not known: "asked" while its one request is out, "gone" after a 404 (deleted
   * elsewhere while its id sat in the draft), "failed" otherwise (offline...: asked again on the next draw).
   */
  nameState: Map<number, "asked" | "gone" | "failed">;
  series?: { list: { id: number; title: string }[]; state: "loading" | "done" | "failed"; wait: Promise<void> };
  /** A cover picture by id; "asked" while its request is out; a failure (its code) until Try again or the next draw. */
  covers: Map<number, MediaItem | "asked" | { failed: string; text?: string | undefined }>;
  /** Stops the excerpt field's size observer of the last draw. */
  unobserve?: (() => void) | undefined;
}

export interface FieldsHost {
  api: Api;
  fieldsUi: FieldsUi;
  fields(): Fields;
  setFields(f: Partial<Fields>): void;
  /** The server's automatic excerpt ("" when none is known). */
  autoExcerpt(): string;
  canUpload: boolean;
  offline(): boolean;
}

export const newFieldsUi = (names = new Map<number, string>()): FieldsUi => ({ tagCache: newTagCache(), sections: new Set(), sectionsAsked: false, names, nameState: new Map(), covers: new Map() });

const errLine = (id: string): HTMLElement => {
  const p = h("p", { class: "err", id, role: "alert" });
  p.hidden = true;
  return p;
};
const say = (p: HTMLElement, text: string): void => {
  p.textContent = text;
  p.hidden = !text;
};
const failText = (e: ApiError): string => (e.code === "network" ? t("admin.state.network_hint") : errorHint(e));

/* ---------- tags ---------- */

/**
 * Names of the post's tags not known yet: from the tag list read so far, else one request per id
 * (a post has few), never repeated within a draw. `then` runs once they settled.
 */
export function loadNames(ui: FieldsUi, api: Api, ids: readonly number[], then: () => void): void {
  for (const id of ids) {
    const known = ui.names.has(id) ? undefined : ui.tagCache.list.find((x) => x.id === id);
    if (known) ui.names.set(id, known.name);
  }
  const missing = ids.filter((id) => !ui.names.has(id) && !ui.nameState.has(id));
  if (!missing.length) return;
  for (const id of missing) ui.nameState.set(id, "asked");
  void Promise.all(
    missing.map(async (id) => {
      const r = await api.call<TagUse>("GET", `/api/v1/tags/${id}`);
      if (r.ok) {
        ui.names.set(id, r.value.name);
        ui.nameState.delete(id);
        return;
      }
      console.warn(`admin editor: tag ${id} name did not load: ${r.error.code} (${r.error.status})`);
      ui.nameState.set(id, r.error.status === 404 ? "gone" : "failed");
    }),
  ).then(then);
}

/** Chips in a well around the shared tag picker (tags/pick.ts), which adds on pick and may create. */
function tagsField(host: FieldsHost): HTMLElement {
  const ui = host.fieldsUi;
  const well = h("div", { class: "tags" });
  const err = errLine("pf-tags-err");
  const remove = (id: number) => {
    host.setFields({ tags: host.fields().tags.filter((x) => x !== id) });
    chips();
    picker.input.focus();
    picker.refresh();
  };
  /** Moves a chip one place; the primary tag is whichever is first. */
  const move = (id: number, d: -1 | 1) => {
    const cur = host.fields().tags;
    const to = shift(cur, cur.indexOf(id), d);
    if (!to) return;
    host.setFields({ tags: to });
    chips();
    const keys = well.querySelectorAll<HTMLElement>(`.tag[data-id="${id}"] button:not(:disabled)`);
    (well.querySelector<HTMLElement>(`.tag[data-id="${id}"] button[data-d="${d}"]:not(:disabled)`) ?? keys[0])?.focus();
    announce(t("admin.editor.fields.tag_moved", { name: ui.names.get(id) ?? t("admin.editor.fields.tag_unknown", { id: String(id) }), n: String(to.indexOf(id) + 1), m: String(to.length) }));
  };
  const picker = mountTagPicker(well, {
    api: host.api,
    id: "pf-tags",
    label: t("admin.editor.fields.tags"),
    placeholder: t("admin.editor.fields.tags_add"),
    exclude: () => host.fields().tags,
    create: true,
    offline: host.offline,
    cache: ui.tagCache,
    onChange: (tag) => {
      ui.names.set(tag.id, tag.name);
      if (tag.section) ui.sections.add(tag.id);
      const cur = host.fields().tags;
      if (!cur.includes(tag.id)) host.setFields({ tags: [...cur, tag.id] });
      chips();
      picker.input.focus();
    },
    onError: (text) => say(err, text),
    onEmptyBackspace: () => {
      const last = host.fields().tags.at(-1);
      if (last !== undefined) remove(last);
    },
  });
  picker.input.setAttribute("aria-describedby", err.id);
  const order = h("p", { class: "hint", id: "pf-tags-order" }, t("admin.editor.fields.tags_order_hint"));
  function chips(): void {
    if (!well.isConnected && drawn) return; // the panel closed or was redrawn
    for (const old of well.querySelectorAll(":scope > .tag")) old.remove();
    const ids = host.fields().tags;
    let gone = false;
    let pending = false;
    for (const id of ids) {
      const name = ui.names.get(id);
      const state = ui.nameState.get(id);
      gone ||= state === "gone";
      // Still loading (asked, or about to be by loadNames below, on this very draw). A failed or
      // deleted one shows a plain label and its remove key, so it can always be taken off.
      const n = { id: String(id) };
      const loading = name === undefined && (state === undefined || state === "asked");
      pending ||= loading;
      const label = name ?? (loading ? "\u2026" : state === "gone" ? t("admin.editor.fields.tag_gone", n) : t("admin.editor.fields.tag_unknown", n));
      well.insertBefore(tagChip({ id, label, index: ids.indexOf(id), total: ids.length, section: ui.sections.has(id), gone: state === "gone", hint: "pf-tags-order", move, remove }), picker.input);
    }
    // A name still loading holds the whole row out of sight (its frame keeps at least one control
    // row): the chips then show at once, never one by one pushing the input along.
    well.classList.toggle("is-pending", pending);
    const goneText = t("admin.editor.fields.tags_gone");
    if (gone) say(err, goneText);
    else if (err.textContent === goneText) say(err, "");
    order.hidden = ids.length < 2;
    loadNames(ui, host.api, ids, chips);
    if (ids.length) void loadSections(ui, host.api, chips);
  }
  // A new draw asks again for names that failed (offline then); deleted ones stay known as such.
  for (const [id, state] of ui.nameState) if (state === "failed") ui.nameState.delete(id);
  let drawn = false;
  chips();
  drawn = true;
  return h("div", { class: "prow" }, h("label", { class: "k", for: "pf-tags" }, t("admin.editor.fields.tags")), well, err, order);
}

/* ---------- series ---------- */

type SeriesPage = { series: { id: number; title: string }[]; next_cursor: string | null };

function loadSeries(host: FieldsHost, then: () => void): void {
  const ui = host.fieldsUi;
  if (ui.series && ui.series.state !== "failed") return void ui.series.wait.then(then);
  const c: NonNullable<FieldsUi["series"]> = { list: [], state: "loading", wait: Promise.resolve() };
  ui.series = c;
  c.wait = (async () => {
    let cursor: string | null = null;
    // A site has few series; the bound only stops a runaway cursor.
    for (let i = 0; i < 50; i++) {
      const qs = new URLSearchParams({ limit: "100" });
      if (cursor) qs.set("cursor", cursor);
      const r: Result<SeriesPage> = await host.api.call<SeriesPage>("GET", `/api/v1/series?${qs}`);
      if (!r.ok) {
        console.error(`admin editor: the series list did not load: ${r.error.code} (${r.error.status})`);
        c.state = "failed";
        return;
      }
      c.list.push(...r.value.series.map(({ id, title }) => ({ id, title })));
      cursor = r.value.next_cursor;
      if (cursor === null) break;
    }
    c.list.sort((a, b) => a.title.localeCompare(b.title, "vi", { numeric: true }) || a.id - b.id);
    c.state = "done";
  })();
  void c.wait.then(then);
}

function seriesField(host: FieldsHost): HTMLElement {
  const select = h("select", { class: "select", id: "pf-series", onchange: () => host.setFields({ series_id: select.value ? Number(select.value) : null }) });
  const err = errLine("pf-series-err");
  select.setAttribute("aria-describedby", err.id);
  const fill = () => {
    const c = host.fieldsUi.series;
    const cur = host.fields().series_id;
    const items = c?.state === "done" ? [...c.list] : [];
    // The current value shows at once, so the field never changes size or value when the list arrives.
    if (cur !== null && !items.some((s) => s.id === cur)) {
      items.unshift({ id: cur, title: c?.state === "done" ? t("admin.editor.fields.series_gone") : t("admin.editor.fields.series_loading") });
    }
    select.replaceChildren(
      h("option", { value: "" }, t("admin.editor.fields.series_none")),
      ...items.map((s) => h("option", { value: String(s.id) }, s.title)),
    );
    select.value = cur === null ? "" : String(cur);
    // Offline with a series set: its name cannot load, so say why it reads "Loading".
    say(err, c?.state === "failed" || (cur !== null && c?.state !== "done" && host.offline()) ? t("admin.editor.fields.series_failed") : "");
  };
  fill();
  if (!host.offline()) loadSeries(host, fill);
  return h("div", { class: "prow" }, h("label", { class: "k", for: "pf-series" }, t("admin.editor.fields.series")), select, err);
}

/* ---------- cover image ---------- */

/**
 * Stores a new picture for the cover. The one place the cover uploads: the shared upload tray
 * (#227) is meant to replace this function's body, so it keeps this signature.
 */
export async function uploadCover(api: Api, file: File): Promise<Result<MediaItem> | "type" | "size"> {
  const refused = refuseFile(file);
  if (refused) return refused;
  const r = await api.upload(file, () => undefined);
  return r.ok ? { ok: true, value: r.value.item } : r;
}

function coverField(host: FieldsHost): HTMLElement {
  const ui = host.fieldsUi;
  const err = errLine("pf-cover-err");
  const hint = h("span", { class: "hint", id: "pf-cover-hint" }, t("admin.editor.fields.cover_hint"));
  const slot = h("div", {});
  const label = h("label", { class: "k", for: "pf-cover" }, t("admin.editor.fields.cover"));
  const file = h("input", { type: "file", accept: "image/*", hidden: true, tabindex: "-1" });
  let uploading = false;

  const set = (m: MediaItem) => {
    ui.covers.set(m.id, m);
    host.setFields({ cover_media_id: m.id });
    draw();
    slot.querySelector<HTMLElement>("#pf-cover")?.focus();
  };
  const choose = (anchor: HTMLElement) => {
    say(err, "");
    openPop(
      anchor,
      libraryContent({
        api: host.api,
        canUpload: host.canUpload,
        onUpload: () => (closePop(false), file.click()),
        onPick: (m) => (closePop(false), set(m)),
      }),
      t("admin.editor.fields.cover"),
      { below: true },
    );
  };
  file.addEventListener("change", () => {
    const f = file.files?.[0];
    file.value = "";
    if (!f || uploading) return;
    if (host.offline()) return say(err, t("admin.editor.upload.offline"));
    uploading = true;
    draw();
    void uploadCover(host.api, f).then((r) => {
      uploading = false;
      if (r === "type" || r === "size") {
        draw();
        return say(err, r === "type" ? t("admin.editor.upload.not_picture", { name: f.name }) : t("admin.editor.upload.too_big", { name: f.name }));
      }
      if (!r.ok) {
        console.error(`admin editor: uploading the cover ${f.name} failed: ${r.error.code} (${r.error.status})`);
        draw();
        if (r.error.code === "outdated") return say(err, t("admin.editor.upload.outdated", { name: f.name }));
        return say(err, r.error.code === "network" ? t("admin.editor.upload.offline") : (limitText(r.error) ?? t("admin.editor.upload.failed", { name: f.name })));
      }
      set(r.value);
    });
  });

  const draw = () => {
    const id = host.fields().cover_media_id;
    const busyText = uploading ? t("admin.editor.fields.cover_uploading") : null;
    if (id === null) {
      const b: HTMLButtonElement = h("button", { type: "button", class: "btn", id: "pf-cover", "aria-describedby": "pf-cover-hint pf-cover-err", disabled: uploading, onclick: () => choose(b) }, icon("image"), busyText ?? t("admin.editor.fields.cover_choose"));
      slot.replaceChildren(b);
      return;
    }
    const m = ui.covers.get(id);
    if (m === undefined) {
      ui.covers.set(id, "asked");
      void host.api.mediaItem(id).then((r) => {
        if (r.ok) ui.covers.set(id, r.value);
        else {
          console.error(`admin editor: cover picture ${id} did not load: ${r.error.code}`);
          ui.covers.set(id, { failed: r.error.code, text: limitText(r.error) });
        }
        if (host.fields().cover_media_id === id && slot.isConnected) draw();
      });
    }
    const item = typeof m === "object" && "id" in m ? m : undefined;
    const failed = typeof m === "object" && "failed" in m ? m : undefined;
    say(err, failed ? (failed.text ?? t("admin.editor.fields.cover_failed", { code: failed.failed })) : "");
    const retry = failed
      ? h(
          "button",
          {
            type: "button",
            class: "btn quiet",
            onclick: () => {
              ui.covers.delete(id);
              draw();
            },
          },
          t("admin.state.retry"),
        )
      : null;
    const change: HTMLButtonElement = h("button", { type: "button", class: "btn", id: "pf-cover", "aria-describedby": "pf-cover-hint pf-cover-err", disabled: uploading, onclick: () => choose(change) }, busyText ?? t("admin.editor.fields.cover_change"));
    const remove = h(
      "button",
      {
        type: "button",
        class: "btn quiet",
        disabled: uploading,
        onclick: () => {
          host.setFields({ cover_media_id: null });
          say(err, "");
          draw();
          slot.querySelector<HTMLElement>("#pf-cover")?.focus();
        },
      },
      t("admin.editor.fields.cover_remove"),
    );
    slot.replaceChildren(
      h(
        "div",
        { class: "cover" },
        // Same box before and after the picture loads: nothing moves.
        item ? h("img", { src: sizedSrc(item, 144), width: item.width, height: item.height, alt: "" }) : h("span", { class: "cover-empty", "aria-hidden": "true" }, icon("image")),
        h("div", { class: "cover-body" }, h("span", { class: "cover-name" }, item ? nameOf(item.src) : "\u00a0"), h("div", { class: "btn-row" }, change, remove, retry)),
      ),
    );
  };
  // A new draw asks again for a picture that failed to load.
  const cur = host.fields().cover_media_id;
  if (cur !== null && typeof ui.covers.get(cur) === "object" && "failed" in (ui.covers.get(cur) as object)) ui.covers.delete(cur);
  draw();
  return h("div", { class: "prow" }, label, slot, file, err, hint);
}

/* ---------- excerpt ---------- */

function excerptField(host: FieldsHost): HTMLElement {
  const generic = t("admin.editor.fields.excerpt_placeholder");
  const auto = excerptPlaceholder(host.autoExcerpt(), generic);
  // The browser cuts typing and pastes at the server's cap, so a save is never refused for length.
  const ta = h("textarea", { class: "textarea grow", id: "pf-excerpt", rows: 3, maxlength: EXCERPT_MAX, "aria-describedby": "pf-excerpt-hint pf-excerpt-count", placeholder: auto });
  ta.value = host.fields().excerpt;
  const count = h("span", { class: "count", id: "pf-excerpt-count" });
  const counted = () => {
    const n = ta.value.length;
    count.textContent = n >= EXCERPT_COUNT_FROM ? t("admin.editor.fields.excerpt_count", { n, max: EXCERPT_MAX }) : "";
    count.hidden = n < EXCERPT_COUNT_FROM;
  };
  counted();
  let width = 0;
  /**
   * Content height in px at the current width: of the value, or of `text` put in for the
   * measurement while the field is empty (a value is never reassigned, so the caret stays).
   */
  const measure = (pad: number, text?: string): number => {
    if (text !== undefined) ta.value = text;
    ta.style.height = "0px";
    const px = ta.scrollHeight - pad;
    if (text !== undefined) ta.value = "";
    return px;
  };
  // Whole lines, 3 to 8, for the text or (empty) the placeholder; a longer placeholder is cut at
  // a word with an ellipsis so no part of a ninth line shows in the bottom padding.
  const fit = () => {
    const cs = getComputedStyle(ta);
    const line = Number.parseFloat(cs.lineHeight);
    if (!line || !ta.isConnected) return;
    const pad = Number.parseFloat(cs.paddingTop) + Number.parseFloat(cs.paddingBottom);
    const edge = Number.parseFloat(cs.borderTopWidth) + Number.parseFloat(cs.borderBottomWidth);
    const max = 8 * line + 1;
    let px: number;
    if (ta.value) px = measure(pad);
    else {
      ta.placeholder = auto;
      px = measure(pad, auto);
      if (px > max) {
        const words = auto.split(/\s+/);
        let lo = 1;
        let hi = words.length;
        while (lo < hi) {
          const mid = Math.ceil((lo + hi) / 2);
          if (measure(pad, `${words.slice(0, mid).join(" ")}\u2026`) <= max) lo = mid;
          else hi = mid - 1;
        }
        ta.placeholder = `${words.slice(0, lo).join(" ")}\u2026`;
        px = measure(pad, ta.placeholder);
      }
    }
    ta.style.height = `${excerptLines(px, line) * line + pad + edge}px`;
    ta.classList.toggle("is-full", !!ta.value && px > max);
  };
  ta.addEventListener("input", () => {
    // Blank is the automatic excerpt: "" is what the server takes for it.
    host.setFields({ excerpt: ta.value.trim() ? ta.value : "" });
    counted();
    fit();
  });
  // One observer per editor: the last draw's goes when the panel is drawn again or closed.
  host.fieldsUi.unobserve?.();
  const seen = new ResizeObserver(() => {
    if (!ta.isConnected) return seen.disconnect();
    if (ta.clientWidth === width) return;
    width = ta.clientWidth;
    fit();
  });
  seen.observe(ta);
  host.fieldsUi.unobserve = () => seen.disconnect();
  // Once the panel holds it (same task): the observer's first call can come late in a background tab.
  queueMicrotask(fit);
  return h(
    "div",
    { class: "prow" },
    h("label", { class: "k", for: "pf-excerpt" }, t("admin.editor.fields.excerpt")),
    ta,
    h("span", { class: "hint", id: "pf-excerpt-hint" }, t("admin.editor.fields.excerpt_hint")),
    count,
  );
}

/** The two panel sections: Tags + Series, then Cover image + Excerpt. */
export const fieldSections = (host: FieldsHost): HTMLElement[] => [
  h("div", { class: "psec" }, tagsField(host), seriesField(host)),
  h("div", { class: "psec" }, coverField(host), excerptField(host)),
];
