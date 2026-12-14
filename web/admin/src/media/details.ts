/**
 * The media screen's details card and full-screen viewer: a lazy module, started when the first
 * page is drawn (or by the first click, whichever is earlier), so the first view stays small.
 * It reaches the screen's state through `Ctx`.
 */

import type { Api, Me, MediaItem } from "../api/client";
import { h } from "../dom";
import { icon } from "../icons";
import { lang, t } from "../i18n";
import { editHref } from "../router";
import { closePop, limitText, openPop, toast } from "../ui";
import { type Filter, canDelete, dimensions, formatBytes, iconOf, isPicture, kindOf, nameOf, sizedSrc } from "./logic";
import { lamp, metaOf } from "./shared";

/** What the screen lends to its details; live state goes through functions, since the screen reassigns it. */
export interface Ctx {
  api: Api;
  me: Me;
  box: HTMLElement;
  inspector: HTMLElement;
  tail: HTMLElement;
  tiles: Map<number, HTMLElement>;
  buttons: Map<Filter, HTMLButtonElement>;
  items: () => MediaItem[];
  cursor: () => string | null;
  filter: () => Filter;
  selected: () => MediaItem | undefined;
  deselect: (refocus: boolean) => void;
  tile: (m: MediaItem) => HTMLElement;
  show: () => void;
}

/** Width asked of the stored sizes for the details pane: about 400 CSS px at up to 2x density. */
const DETAIL_PX = 960;

const when = (ms: number): string => new Intl.DateTimeFormat(lang(), { dateStyle: "medium", timeStyle: "short" }).format(ms);

const postLinks = (ids: readonly number[]): HTMLElement[] =>
  ids.map((id) => h("a", { class: "chip", href: editHref(id) }, h("span", {}, t("admin.media.post_n", { id }))));

export function card(ctx: Ctx, m: MediaItem): HTMLElement {
  const name = nameOf(m.src);
  const close = h("button", { type: "button", class: "ib", "aria-label": t("admin.media.close"), title: t("admin.media.close"), onclick: () => ctx.deselect(true) }, icon("close"));
  // Drawn at its natural size (never upscaled), so its box is empty until it loads: shown only then,
  // at its final size, it appears instead of growing in place (a layout shift, #258).
  const stage = m.kind === "picture" ? pictureStage(ctx, m, name) : fileStage(m, name);
  // One chip row is kept from the start, so the posts arriving below "Loading" do not push the delete key down.
  const usage = h("dd", { class: "usage" }, t("admin.state.loading"));
  const facts = h(
    "dl",
    { class: "kv" },
    h("dt", {}, t("admin.media.size")),
    h("dd", {}, formatBytes(m.bytes, lang())),
    h("dt", {}, t("admin.media.type")),
    h("dd", {}, kindOf(m.mime, nameOf(m.src))),
    ...(isPicture(m) ? [h("dt", {}, t("admin.media.dimensions")), h("dd", {}, dimensions(m))] : []),
    h("dt", {}, t("admin.media.uploaded")),
    h("dd", {}, when(m.created_at)),
    h("dt", {}, t("admin.media.used_in")),
    usage,
  );
  void loadUsage(ctx, m, usage);
  return h(
    "div",
    { class: "insp-card" },
    h("div", { class: "insp-head" }, h("div", { class: "insp-title" }, h("b", { tabindex: -1 }, name), h("span", {}, metaOf(m))), close),
    stage,
    altForm(ctx, m),
    facts,
    deleteBlock(ctx, m),
  );
}

/** A picture, drawn at its natural size; the button opens the full-screen viewer. */
function pictureStage(ctx: Ctx, m: MediaItem, name: string): HTMLElement {
  const pic = h("img", { src: sizedSrc(m, DETAIL_PX), width: m.width ?? 4, height: m.height ?? 3, alt: "" });
  const shown = (): void => pic.classList.add("ld");
  pic.addEventListener("load", shown);
  pic.addEventListener("error", shown);
  if (pic.complete) shown();
  const stage = h(
    "button",
    { type: "button", class: "stage", "aria-label": t("admin.media.view", { name }), onclick: () => viewer(ctx, m, stage) },
    pic,
    h("span", { class: "stage-ico ib glass" }, icon("eye")),
  );
  return stage;
}

/**
 * A file or video: its type in the tile's own shape, a player for a video (loaded only when played, so
 * opening the card costs nothing), and a Download link. The file itself is always served as a download.
 */
function fileStage(m: MediaItem, name: string): HTMLElement {
  const show =
    m.kind === "video"
      ? h("video", { class: "stage-video", controls: true, preload: "metadata", src: m.src, "aria-label": name })
      : h("span", { class: "tile-file" }, icon(iconOf(m.mime)), h("b", {}, kindOf(m.mime, nameOf(m.src))));
  return h("div", { class: "stage-file" }, h("div", { class: "tile-img" }, show), h("a", { class: "btn", href: m.src, download: name }, t("admin.media.download")));
}

/** Where the picture is used comes with the single item, not the list. */
async function loadUsage(ctx: Ctx, m: MediaItem, into: HTMLElement): Promise<void> {
  const r = await ctx.api.mediaItem(m.id);
  if (ctx.selected()?.id !== m.id) return;
  if (!r.ok) {
    console.error(`admin media: loading usage of ${m.id} failed: ${r.error.code} (${r.error.status})`);
    const retry = h("button", { type: "button", class: "linkbtn", onclick: () => ((into.textContent = t("admin.state.loading")), void loadUsage(ctx, m, into)) }, t("admin.state.retry"));
    into.replaceChildren(limitText(r.error) ?? t("admin.media.err_usage"), " ", retry);
    return;
  }
  const posts = r.value.usage ?? [];
  // The logo, the icon or the sharing image is a use too, though no post holds it.
  const site = (r.value.settings ?? []).map((key) => SITE_USES[key]?.() ?? key).join(", ");
  const chips = posts.length ? [h("span", { class: "chips" }, ...postLinks(posts))] : [];
  into.replaceChildren(...chips, ...(site ? [h("div", {}, site)] : []), ...(chips.length || site ? [] : [t("admin.media.unused_note")]));
}

const SITE_USES: Partial<Record<string, () => string>> = {
  site_logo: () => t("admin.media.use_site_logo"),
  site_logo_dark: () => t("admin.media.use_site_logo_dark"),
  site_icon: () => t("admin.media.use_site_icon"),
  site_image: () => t("admin.media.use_site_image"),
};

function altForm(ctx: Ctx, m: MediaItem): HTMLElement {
  const id = `alt-${m.id}`;
  const input = h("textarea", { class: "textarea", id, rows: 3, "aria-describedby": `${id}-hint` });
  input.value = m.alt;
  const msg = h("p", { class: "err", role: "alert", hidden: true });
  const save = h("button", { type: "button", class: "btn", disabled: true }, t("admin.media.save"));
  let saving = false;
  input.addEventListener("input", () => (save.disabled = saving || input.value === m.alt));
  /** Saves; if the text changed while a save was out, the latest text goes next. */
  const run = async (): Promise<void> => {
    saving = true;
    save.disabled = true;
    save.setAttribute("aria-busy", "true");
    msg.hidden = true;
    for (;;) {
      const r = await ctx.api.setMediaAlt(m.id, input.value);
      if (!r.ok) {
        if (r.error.code === "auth.unauthenticated") break;
        console.error(`admin media: saving the description of ${m.id} failed: ${r.error.code} (${r.error.status})`);
        msg.textContent = r.error.code === "network" ? t("admin.state.network_title") : (limitText(r.error) ?? t("admin.media.err_save"));
        msg.hidden = false;
        break;
      }
      m.alt = r.value.alt;
      const items = ctx.items();
      const i = items.findIndex((x) => x.id === m.id);
      if (i >= 0) items[i] = m;
      const old = ctx.tiles.get(m.id);
      if (old) {
        const fresh = ctx.tile(m);
        old.replaceWith(fresh);
        ctx.tiles.set(m.id, fresh);
      }
      if (input.value === m.alt) {
        toast(t("admin.media.saved"));
        break;
      }
    }
    saving = false;
    save.removeAttribute("aria-busy");
    save.disabled = input.value === m.alt;
  };
  save.onclick = () => {
    if (!saving && !save.disabled) void run();
  };
  return h(
    "div",
    { class: "field" },
    h("label", { for: id }, t("admin.media.alt")),
    input,
    h("span", { class: "hint", id: `${id}-hint` }, m.kind === "picture" ? t("admin.media.alt_hint") : t("admin.media.alt_hint_file")),
    msg,
    h("div", { class: "btn-row" }, save),
  );
}

function deleteBlock(ctx: Ctx, m: MediaItem): HTMLElement {
  if (!canDelete(m, ctx.me)) {
    return h(
      "div",
      { class: "field" },
      h("button", { type: "button", class: "btn danger", disabled: true, "aria-describedby": `del-${m.id}` }, t("admin.media.delete")),
      h("span", { class: "hint", id: `del-${m.id}` }, t("admin.media.err_forbidden")),
    );
  }
  const note = h("div", { role: "alert", class: "del-note", hidden: true });
  const del = h("button", { type: "button", class: "btn danger", "aria-haspopup": "dialog", "aria-expanded": "false", onclick: () => ask() }, t("admin.media.delete"));
  const ask = (): void => {
    const cancel = h("button", { type: "button", class: "btn", onclick: () => closePop() }, t("admin.media.cancel"));
    const yes = h("button", { type: "button", class: "btn danger", onclick: () => ((yes.disabled = true), closePop(false), void remove()) }, t("admin.media.delete_yes"));
    openPop(del, h("div", { class: "confirm" }, h("div", { class: "confirm-q" }, h("strong", {}, t("admin.media.delete_q")), h("p", { class: "hint" }, t("admin.media.delete_hint"))), h("div", { class: "btn-row end" }, cancel, yes)), t("admin.media.delete_q"));
  };
  const remove = async (): Promise<void> => {
    // The button is about to go dead and the popover is closed: keep focus in the card (Esc still works).
    if (ctx.selected()?.id === m.id) ctx.inspector.querySelector<HTMLElement>(".insp-title b")?.focus({ preventScroll: true });
    del.disabled = true;
    del.setAttribute("aria-busy", "true");
    note.hidden = true;
    const r = await ctx.api.deleteMedia(m.id);
    del.disabled = false;
    del.removeAttribute("aria-busy");
    if (r.ok || r.error.code === "store.not_found") return gone(ctx, m);
    if (r.error.code === "auth.unauthenticated") return;
    // A refusal (not yours, in use) is an answer, which the client already logged; the rest is a fault.
    if (r.error.code !== "auth.forbidden" && r.error.code !== "store.conflict") console.error(`admin media: deleting ${m.id} failed: ${r.error.code} (${r.error.status})`);
    const used = r.error.code === "store.conflict" && r.error.posts?.length ? r.error.posts : [];
    // A logo, the icon or the sharing image: changed in Settings, not taken out of a post. Both can hold it.
    const site = r.error.code === "store.conflict" && r.error.settings?.length ? [t("admin.media.err_used_site")] : [];
    const text =
      r.error.code === "auth.forbidden" ? t("admin.media.err_forbidden") : used.length ? t("admin.media.err_used") : site.length ? site.pop()! : r.error.code === "network" ? t("admin.state.network_title") : (limitText(r.error) ?? t("admin.media.err_delete"));
    // The card may have been closed (or another opened) while the request was out: then a toast says it.
    if (ctx.selected()?.id !== m.id || !note.isConnected) {
      toast([text, ...used.map((id) => t("admin.media.post_n", { id })), ...site].join(" "), 8000);
      return;
    }
    del.focus();
    note.replaceChildren(h("p", { class: "err" }, text), ...(used.length ? [h("div", { class: "chips" }, ...postLinks(used))] : []), ...site.map((s) => h("p", { class: "err" }, s)));
    note.hidden = false;
    note.scrollIntoView({ block: "nearest" });
  };
  return h("div", { class: "field" }, h("div", { class: "btn-row" }, del), note);
}

/** A deleted item leaves the grid; focus goes to its neighbour, or to the current filter when none is left. */
function gone(ctx: Ctx, m: MediaItem): void {
  const items = ctx.items();
  const i = items.findIndex((x) => x.id === m.id);
  if (i < 0) return;
  items.splice(i, 1);
  ctx.tiles.get(m.id)?.remove();
  ctx.tiles.delete(m.id);
  // Only this item's own card closes; another picture's open card stays.
  const open = ctx.selected()?.id === m.id;
  if (open) ctx.deselect(false);
  toast(t("admin.media.deleted"));
  if (!items.length && ctx.cursor() === null) {
    ctx.show();
    // The card and its tile are gone: keyboard users land on the filters, not on the page.
    if (open) ctx.buttons.get(ctx.filter())?.focus();
    return;
  }
  if (!open) return;
  const next = items[Math.min(i, items.length - 1)];
  // The last item of a page that has more: "Load more" is still there to ask for them.
  if (next) ctx.tiles.get(next.id)?.querySelector<HTMLElement>(".tile")?.focus();
  else ctx.tail.querySelector("button")?.focus();
}

/** The full-screen dark viewer; Esc closes it, the arrows step through the loaded pictures. */
export function viewer(ctx: Ctx, start: MediaItem, from: HTMLElement): void {
  // Pictures only: a file or video has no picture to show full screen.
  const items = (): MediaItem[] => ctx.items().filter(isPicture);
  let at = Math.max(0, items().findIndex((x) => x.id === start.id));
  const cur = (): MediaItem => items()[at] ?? start;
  const name = h("b");
  const meta = h("span");
  const fig = h("figure", { class: "lb-fig" });
  const prev = h("button", { type: "button", class: "ib glass lb-prev", "aria-label": t("admin.media.prev"), onclick: () => step(-1) }, icon("back"));
  const next = h("button", { type: "button", class: "ib glass lb-next", "aria-label": t("admin.media.next"), onclick: () => step(1) }, icon("back"));
  const close = h("button", { type: "button", class: "ib glass", "aria-label": t("admin.media.close"), onclick: () => end() }, icon("close"));
  const el = h(
    "div",
    { class: "lb", role: "dialog", "aria-modal": "true", "aria-label": nameOf(start.src) },
    h("div", { class: "lb-top" }, h("div", { class: "lb-name" }, name, meta), close),
    fig,
    h("div", { class: "lb-nav" }, prev, next),
  );
  const draw = (): void => {
    const m = cur();
    name.textContent = nameOf(m.src);
    meta.textContent = metaOf(m);
    fig.replaceChildren(h("img", { src: m.src, width: m.width ?? 4, height: m.height ?? 3, alt: m.alt }), m.alt === "" ? lamp("lb-na") : h("figcaption", {}, m.alt));
    prev.disabled = at === 0;
    next.disabled = at === items().length - 1;
  };
  const step = (d: number): void => {
    const to = at + d;
    if (to < 0 || to >= items().length) return;
    at = to;
    draw();
  };
  // The screen going away (another page, a redraw) takes the viewer with it.
  const watch = new MutationObserver(() => ctx.box.isConnected || end(false));
  watch.observe(document.body, { childList: true, subtree: true });
  const end = (refocus = true): void => {
    watch.disconnect();
    el.remove();
    if (!refocus) return;
    // Back to what opened it; if that is gone, the picture on screen.
    const back = ctx.tiles.get(cur().id)?.querySelector<HTMLElement>(".peek");
    (from.isConnected ? from : back?.isConnected ? back : null)?.focus();
  };
  el.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      end();
    } else if (e.key === "ArrowLeft") step(-1);
    else if (e.key === "ArrowRight") step(1);
    else if (e.key === "Tab") {
      // Focus stays inside the dialog.
      const keys = [...el.querySelectorAll<HTMLButtonElement>("button:not(:disabled)")];
      const first = keys[0];
      const last = keys[keys.length - 1];
      if (e.shiftKey && document.activeElement === first) (e.preventDefault(), last?.focus());
      else if (!e.shiftKey && document.activeElement === last) (e.preventDefault(), first?.focus());
    }
  });
  draw();
  document.body.append(el);
  close.focus();
}
