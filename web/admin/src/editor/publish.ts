/**
 * Publishing from the editor (docs/ARCHITECTURE.md, Admin and editor): the confirm popover,
 * the post settings panel (link, tags, series, cover, excerpt, when, unpublish, trash) and the
 * one update they send. Its own lazy chunk, loaded on the first click of Publish or of the
 * settings button.
 *
 * Publishing is ONE update with the editor's current text, the post fields the writer changed
 * (meta.ts), the status, the time (for later) and the slug (only if it changed), conditional on
 * the version sync.ts holds. A new post is
 * created first by sync's own path (`flush`), never by a second create here. A stale version
 * goes to the same choice banner sync uses; nothing is picked silently.
 */

import type { Api, ApiError } from "../api/client";
import type { Post, PostUpdateInput } from "../api/model.gen";
import { h } from "../dom";
import { icon } from "../icons";
import { lang, loadArea, num, t } from "../i18n";
import { HREF, editHref, go } from "../router";
import { closePop, limitText, openPop, toast } from "../ui";
import { countText } from "./words";
import type { EdState } from "./drafts";
import { type FieldsUi, fieldSections, newFieldsUi } from "./fields";
import { fieldSaveError, slugTakenLink } from "./fields-logic";
import { type Fields, NO_FIELDS, type Text, fieldsInput, sameText, textOf } from "./meta";
import type { SiteInfo } from "../langs";
import { type Pub, created, fromPost, label, localValue } from "./pub";
import { absolute, shareAction } from "./share";
import { type Sync, accept, slugify } from "./sync";
import { activeZone, atMs, hasSiteZone, lostZone, zoneCity, zoneLabel } from "../zone-clock";

/** What the panel keeps between redraws. */
export interface PubUi {
  panel?: HTMLElement | undefined;
  scrim?: HTMLElement | undefined;
  /** What had focus when the panel opened; it gets it back when the panel closes. */
  opener?: HTMLElement | undefined;
  /** Redraws the panel body, if it is open. */
  draw?: (() => void) | undefined;
  /** The post that already has the language chosen in the panel (0: the server did not say which). */
  langTaken?: number | undefined;
  /** A problem the panel shows (a taken slug). */
  slugError?: string | undefined;
  /** The post that has the taken address, when the server says (a link beside the message). */
  slugPost?: number | undefined;
  /** A publish step is out: the panel's Unpublish and Trash wait for it. */
  busy?: boolean | undefined;
  /** The post fields' loaded lists and names (fields.ts), kept while the editor is open. */
  fields?: FieldsUi | undefined;
  /** In the free margin beside the text (non-modal) rather than over it (modal); set while open. */
  beside?: boolean | undefined;
  /** Stops following the editor's size and mode; set while open. */
  unwatch?: (() => void) | undefined;
  /** Text typed into the tag field but not yet made a tag when the panel closed; back on reopen. */
  tagDraft?: string | undefined;
}

export interface PubHost {
  api: Api;
  /** The `.ed` element; the panel opens by a class on it. */
  root: HTMLElement;
  /** The `.ed-body` element the panel lives in. */
  body: HTMLElement;
  pub: Pub;
  st: EdState;
  lang: string;
  /** The post's language changed: the chip, the preview, the addresses and the text's `lang` follow. */
  follow(lang: string): void;
  /** Whether each language has its own pages (`multilang` is `by_lang`); off, a post lives at `/<slug>`. */
  multi(): boolean;
  /** The blog's languages, read once at boot, and the post as the editor loaded it (its `translations`). */
  site: Promise<SiteInfo | undefined> | undefined;
  post: Post | undefined;
  ui: PubUi;
  /** The editor's text and post fields. */
  text(): Text;
  fields(): Fields;
  /** A post field changed in the panel: kept like a keystroke (local draft, then autosave or Update). */
  setFields(f: Partial<Fields>): void;
  /** The server's automatic excerpt, "" when none is known. */
  autoExcerpt(): string;
  /** The `media.upload` permission. */
  canUpload: boolean;
  /** The server answered with `p` (its automatic excerpt and tag names follow). */
  saved(p: Post): void;
  /** Tag names from the server copies seen, shared with the tag chips (fields.ts `FieldsUi.names`). */
  tagNames: Map<number, string>;
  sync(): Sync | undefined;
  offline(): boolean;
  /** A publish step is out: the button is disabled. */
  busy(on: boolean): void;
  /** `pub` changed: redraw the chip, the button and start or stop draft saving. */
  applied(): void;
  /** Only `pub.later` changed: the button's label follows; nothing else does. */
  relabel(): void;
  /** The server copy's status moved on elsewhere: the editor adopts it (and stops autosave if live). */
  live(p: Post): void;
  /** The post is in the trash: only Restore is offered. */
  trashed(): boolean;
  /** The server copy moved on: the choice banner (index.ts serverChoice). */
  choose(p: Post): void;
}

const BASE = /-\d+$/;

export interface SlugPlan {
  slug: string;
  send: boolean;
}

/**
 * The slug the post will have: what the writer typed, else the title's while it is still a
 * draft named after the title its slug was made with (`pub.slugTitle`, which autosave leaves).
 */
export function slugPlan(pub: Pub, title: string): SlugPlan {
  const typed = pub.typed?.trim() ? slugify(pub.typed) : undefined;
  if (typed !== undefined) return { slug: typed, send: typed !== pub.slug };
  const auto = pub.status === "draft" && (pub.slug === "" || pub.slug.replace(BASE, "") === slugify(pub.slugTitle));
  if (!auto) return { slug: pub.slug, send: false };
  const want = slugify(title);
  // No slug yet: the create names it from the title.
  const same = pub.slug === "" || pub.slug === want || (pub.slug !== "" && pub.slug.replace(BASE, "") === want);
  return same ? { slug: pub.slug || want, send: false } : { slug: want, send: true };
}

export { localValue };
/** A time as the writer reads it, in the zone in use. */
const when = (ms: number): string => new Intl.DateTimeFormat(lang(), { dateStyle: "medium", timeStyle: "short", timeZone: activeZone() }).format(ms);
/** The same with the zone named, so a writer abroad is never unsure which clock a time is on. */
const whenIn = (ms: number): string => `${when(ms)}, ${zoneLabel(ms)}`;

/** Why the chosen time cannot be sent, or undefined. */
export const timeError = (p: Pub): string | undefined =>
  !p.later ? undefined : !p.at || Number.isNaN(atMs(p.at)) ? t("admin.editor.pub.time_missing") : atMs(p.at) <= Date.now() ? t("admin.editor.pub.time_past") : undefined;

const oops = (e: ApiError, what: string): void => {
  // The client sends the writer to sign in; nothing else to say.
  if (e.code === "auth.unauthenticated") return;
  console.error(`admin editor: ${what} failed: ${e.code} (${e.status})${e.field ? ` ${e.field}` : ""}`);
  toast(fieldSaveError(e) ?? limitText(e) ?? t("admin.editor.pub.failed"), 6000);
};

/** One step at a time: the button and the panel's Unpublish and Trash are off while one is out. */
function lock(host: PubHost, on: boolean): void {
  host.ui.busy = on;
  host.busy(on);
  for (const b of host.ui.panel?.querySelectorAll<HTMLButtonElement>("[data-act]") ?? []) b.disabled = on;
}

/**
 * The server copy moved on. Same text: take its version and go on (true); else the writer picks,
 * and is told the step (`action`, its button's name) did not happen: they press it again after.
 */
async function stale(host: PubHost, id: number, action: string): Promise<boolean> {
  const { st } = host;
  st.hold = true;
  const r = await host.api.post(id);
  if (!r.ok) {
    st.hold = false;
    oops(r.error, "reading the post after a stale version");
    return false;
  }
  const p = r.value;
  // Published, unpublished or trashed elsewhere: adopt that first (a live post stops autosave),
  // so no pick below sends over it; the writer then decides again with the new status shown.
  const moved = p.status !== host.pub.status;
  if (moved) {
    console.warn(`admin editor: post ${p.id} is ${p.status} on the server, the editor had ${host.pub.status}`);
    host.live(p);
  }
  if (sameText(host.text(), textOf(p))) {
    Object.assign(st, { hold: false, base: p.updated_at, version: p.version, server: textOf(p) });
    if (!moved) return true;
    toast(t("admin.editor.pub.status_moved"), 6000);
    return false;
  }
  host.choose(p);
  toast(t("admin.editor.pub.pick_then_again", { button: action }), 8000);
  return false;
}

/** Sends one update built by `build`, after sync has sent what waits. The saved post, or undefined (said). */
async function commit(host: PubHost, action: string, build: () => PostUpdateInput): Promise<Post | undefined> {
  // Autosave is held from the flush to the answer, so it never sends with the same version.
  const sync = host.sync();
  try {
    return await send(host, sync, action, build);
  } finally {
    // A stopped sync (the post went live) stays stopped; a draft's goes on.
    sync?.resume();
  }
}

/** A post's address: `/<lang>/<slug>`, or `/<slug>` while multiple languages is off (a translation has none of its own there; the plain form is what the reader serves for its group). */
const address = (host: PubHost, lang: string, slug: string): string => (host.multi() ? `/${lang}/${slug}` : `/${slug}`);

async function send(host: PubHost, sync: Sync | undefined, action: string, build: () => PostUpdateInput): Promise<Post | undefined> {
  const { pub, st } = host;
  lock(host, true);
  try {
    for (let n = 0; n < 2; n++) {
      const sent = await sync?.flush();
      if (sent && pub.id === undefined) created(pub, sent);
      if (st.hold) return undefined; // a choice is pending
      if (pub.id === undefined) {
        console.error(`admin editor: nothing to publish yet: the post was not created (${host.offline() ? "offline" : "the create failed or is held"})`);
        toast(t("admin.editor.pub.failed"), 6000);
        return undefined;
      }
      const r = await host.api.updatePost(pub.id, build());
      if (r.ok) {
        await accept(st, r.value, host.text);
        return r.value;
      }
      if (r.error.field === "expected_version") {
        if (await stale(host, pub.id, action)) continue;
        return undefined;
      }
      if (r.error.field === "slug") {
        host.ui.slugError = t("admin.editor.pub.slug_conflict");
        host.ui.slugPost = r.error.post_id;
        toast(host.ui.slugError, 6000, slugTakenLink(r.error));
        host.ui.draw?.(); // already open: show the message
        openPanel(host);
        return undefined;
      }
      if (r.error.field === "lang" && r.error.code === "store.conflict") {
        host.ui.langTaken = typeof r.error.post_id === "number" ? r.error.post_id : 0;
        return undefined;
      }
      if (r.error.field === "published_at") {
        // The time passed (or went missing) between the check here and the server's.
        console.warn(`admin editor: the server refused published_at: ${r.error.code}`);
        toast(t("admin.editor.pub.time_past"), 6000);
        openPanel(host, true);
        return undefined;
      }
      oops(r.error, "the update");
      return undefined;
    }
    return undefined;
  } finally {
    lock(host, false);
  }
}

/**
 * Changes the post's language like a publish step: after the sync has sent what waits, on the
 * version it holds, so a save of the text never meets a stale version. `taken`: another version of
 * the group already has that language (the post that does, 0 when unknown).
 */
export async function setLang(host: PubHost, lang: string): Promise<{ post?: Post; taken?: number }> {
  host.ui.langTaken = undefined;
  const p = await commit(host, "language", () => ({ expected_version: host.st.version ?? 0, lang }));
  if (!p) return host.ui.langTaken === undefined ? {} : { taken: host.ui.langTaken };
  adopt(host, p);
  host.follow(p.lang);
  return { post: p };
}

/** The server's answer is now what the editor shows. */
function adopt(host: PubHost, p: Post): void {
  if (p.status === "trashed") return;
  host.saved(p);
  fromPost(host.pub, p).typed = undefined;
  host.ui.slugError = undefined;
  host.ui.slugPost = undefined;
  host.applied();
  host.ui.draw?.();
}

const row = (k: string, v: string): Node[] => [h("dt", {}, k), h("dd", {}, v)];
const cancelBtn = () => h("button", { class: "btn quiet", type: "button", onclick: () => closePop() }, t("admin.common.cancel"));

/** The Publish button was pressed. */
export function publishClick(host: PubHost, anchor: HTMLElement): void {
  const { pub, st } = host;
  const button = label(pub);
  if (host.offline()) {
    openPop(
      anchor,
      h("div", { class: "pubpop" }, h("h3", {}, t("admin.editor.pub.offline_title")), h("span", { class: "hint" }, t("admin.editor.pub.offline_hint", { button }))),
      t("admin.editor.pub.offline_title"),
      { below: true },
    );
    return;
  }
  const bad = timeError(pub);
  if (bad) {
    toast(bad, 6000);
    openPanel(host, true);
    return;
  }
  const [title, markdown] = host.text();
  // Decided once: the address shown here is the slug sent.
  const plan = slugPlan(pub, title);
  const { words, minutes } = countText(`${title} ${markdown}`);
  const question = pub.later ? t("admin.editor.pub.q_schedule") : pub.status === "published" ? t("admin.editor.pub.q_update") : t("admin.editor.pub.q_publish");
  const yes = h(
    "button",
    {
      class: "btn primary",
      type: "button",
      onclick: () => {
        closePop();
        void publish(host, plan);
      },
    },
    pub.later || pub.status === "published" ? button : t("admin.editor.pub.publish_now"),
  );
  openPop(
    anchor,
    h(
      "div",
      { class: "pubpop" },
      h("h3", {}, question),
      h(
        "dl",
        { class: "kv" },
        row(t("admin.editor.pub.address"), address(host, host.lang, plan.slug)),
        row(t("admin.editor.pub.when"), pub.later ? whenIn(atMs(pub.at)) : t("admin.editor.pub.now")),
        row(t("admin.editor.pub.length"), t("admin.editor.words", { count: words, minutes: num(minutes) })),
      ),
      h("div", { class: "btn-row end" }, cancelBtn(), yes),
    ),
    question,
    { below: true },
  );
}

async function publish(host: PubHost, plan: SlugPlan): Promise<void> {
  const { pub, st } = host;
  // The time may have passed while the popover was open.
  const bad = timeError(pub);
  if (bad) {
    toast(bad, 6000);
    return;
  }
  const later = pub.later;
  const wasScheduled = pub.status === "scheduled";
  const p = await commit(host, label(pub), () => {
    const [title, markdown, fields] = host.text();
    // The fields kept on this device until now go live with the text.
    const input: PostUpdateInput = { expected_version: st.version ?? 0, title, markdown, ...fieldsInput(fields, st.server?.[2] ?? NO_FIELDS), status: later ? "scheduled" : "published" };
    // Now: the server keeps a live post's time; a scheduled one would keep its future time, so say now.
    if (later) input.published_at = atMs(pub.at);
    else if (wasScheduled) input.published_at = Date.now();
    if (plan.send) input.slug = plan.slug;
    return input;
  });
  if (!p) return;
  adopt(host, p);
  if (p.status === "scheduled") toast(t("admin.editor.pub.scheduled_toast", { when: whenIn(p.published_at ?? 0) }), 5000);
  else {
    const path = address(host, p.lang, p.slug);
    const action = shareAction(absolute(path), p.title);
    toast(t("admin.editor.pub.published_toast"), { link: { text: t("admin.editor.pub.view_post"), href: path }, ...(action && { action }) });
  }
}

async function unpublish(host: PubHost): Promise<void> {
  const { st } = host;
  const p = await commit(host, t("admin.editor.pub.unpublish"), () => ({ expected_version: st.version ?? 0, status: "draft", published_at: null }));
  if (!p) return;
  adopt(host, p);
  toast(t("admin.editor.pub.unpublished"), 5000);
}

async function trash(host: PubHost, viaKey: boolean): Promise<void> {
  const { pub } = host;
  if (pub.id === undefined) return;
  lock(host, true);
  // Autosave is held like a publish: no PATCH races the trash.
  const sync = host.sync();
  await sync?.flush();
  const r = await host.api.call("POST", `/api/v1/posts/${pub.id}/trash`);
  lock(host, false);
  if (!r.ok) {
    sync?.resume();
    return oops(r.error, "moving to the trash");
  }
  // Nothing may save this post again; the local draft stays for a restore.
  sync?.stop();
  const id = pub.id;
  // A published post left the blog with this request: say so, since readers lose it at once.
  const text = pub.status === "published" ? t("admin.editor.pub.trashed_offline") : t("admin.editor.pub.trashed");
  go(HREF.posts);
  // Confirmed with a key: the posts page takes focus for its title, so the Undo is put in reach explicitly.
  toast(text, { ms: 10_000, action: { label: t("admin.editor.pub.undo"), run: () => void untrash(host.api, id) }, focus: viaKey });
}

/** Undo of a trash from the editor: the post comes back with the status it had, and so does the editor (its local draft too). */
async function untrash(api: Api, id: number): Promise<void> {
  toast(t("admin.editor.pub.restoring"), 30_000);
  const r = await api.call<Post>("POST", `/api/v1/posts/${id}/restore`);
  if (!r.ok) {
    console.error(`admin editor: undoing the move to the trash of post ${id} failed: ${r.error.code} (${r.error.status})`);
    // 404: deleted for good meanwhile; 409: restored already elsewhere, or its address is taken now.
    const net = navigator.onLine === false || r.error.code === "network";
    const kind = r.error.status === 404 ? "gone" : r.error.status === 409 ? "conflict" : "failed";
    // i18n: admin.editor.pub.undo_gone admin.editor.pub.undo_conflict admin.editor.pub.undo_failed
    toast(net ? t("admin.state.network_title") : t(`admin.editor.pub.undo_${kind}`), 6000);
    refocus();
    return;
  }
  go(editHref(id));
  toast(t("admin.editor.pub.restored"), 5000);
  refocus();
}

/** The Undo button is gone after it is pressed: focus the page's title rather than let it fall to the body. */
function refocus(): void {
  const at = document.activeElement;
  if (!at || at === document.body) document.querySelector<HTMLElement>(".title-in, h1")?.focus({ preventScroll: true });
}

/** Restore from the trash: the post comes back with the status it had; autosave follows it. */
export async function restore(host: PubHost): Promise<void> {
  const { pub, st } = host;
  if (pub.id === undefined) return;
  lock(host, true);
  const r = await host.api.call<Post>("POST", `/api/v1/posts/${pub.id}/restore`);
  lock(host, false);
  if (!r.ok) {
    // A refused address (off mode) says so plainly: the editor is read-only while trashed, so "choose another" is no help.
    if (r.error.field === "slug") {
      console.error(`admin editor: restoring from the trash refused over the address: ${r.error.code} (${r.error.status})`);
      // If the chunk or its text cannot load (offline, a redeploy), the generic line shows instead.
      const why = await Promise.all([import("../langs"), loadArea("langs")]).then(([m]) => m.restoreRefusal(r.error), () => undefined);
      return toast(why?.text ?? t("admin.editor.pub.failed"), 8000, why?.link);
    }
    return oops(r.error, "restoring from the trash");
  }
  const p = r.value;
  // Restore changes only the status (version + 1): a text based on the trashed copy is based on
  // this one. One based on an older copy keeps its version, so its first save asks (409).
  if (st.version === p.version - 1) Object.assign(st, { base: p.updated_at, version: p.version, server: textOf(p) });
  host.live(p);
  toast(t("admin.editor.pub.restored"), 5000);
}

const ask = (anchor: HTMLElement, q: string, hint: string, text: string, then: (viaKey: boolean) => void): void => {
  // A click from the keyboard (Enter, Space) has detail 0; a pointer click has at least 1.
  const yes = h("button", { class: "btn danger", type: "button", onclick: (e) => (closePop(), then((e as MouseEvent).detail === 0)) }, text);
  openPop(anchor, h("div", { class: "confirm" }, h("div", { class: "confirm-q" }, h("strong", {}, q), h("p", { class: "hint" }, hint)), h("div", { class: "btn-row end" }, cancelBtn(), yes)), q);
};

/* ---------- the settings panel ---------- */

/** Closes the panel and gives focus back to what opened it (the settings key if that is gone). */
export function closePanel(host: PubHost): void {
  const { ui } = host;
  const opener = ui.opener;
  host.root.classList.remove("panel-open");
  host.root.querySelector("[data-panel-btn]")?.setAttribute("aria-pressed", "false");
  ui.unwatch?.();
  ui.unwatch = undefined;
  ui.beside = undefined;
  ui.tagDraft = ui.panel?.querySelector<HTMLInputElement>("#pf-tags")?.value || undefined;
  ui.scrim?.remove();
  ui.scrim = undefined;
  ui.draw = undefined;
  ui.opener = undefined;
  ui.panel?.remove();
  ui.panel = undefined;
  ui.fields?.unobserve?.();
  (opener?.isConnected ? opener : host.root.querySelector<HTMLElement>("[data-panel-btn]"))?.focus();
}

/** Focusable controls in the panel, in order, skipping hidden and disabled ones. */
function focusables(panel: HTMLElement): HTMLElement[] {
  return [...panel.querySelectorAll<HTMLElement>("button, input, select, textarea, a[href], [tabindex]:not([tabindex='-1'])")].filter(
    (e) => !(e as HTMLButtonElement).disabled && e.getClientRects().length > 0,
  );
}

/**
 * The rightmost column shown (the text, or the preview in split view): its pane's scrollbar width,
 * which the panel keeps clear of, and the panel's width if it fits in the empty margin right of
 * the column (the column's own gutter is the gap to the text), else undefined. Measured, not a
 * breakpoint: the column's width follows the theme's reading size.
 */
function room(host: PubHost): { bar: number; width: number | undefined } {
  const col = [...host.body.querySelectorAll<HTMLElement>(".pane .col")].filter((c) => c.getClientRects().length > 0).at(-1);
  const pane = col?.closest<HTMLElement>(".pane");
  if (!col || !pane) return { bar: 0, width: undefined };
  const css = getComputedStyle(host.root);
  const px = (name: string) => parseFloat(css.getPropertyValue(name));
  const bar = pane.offsetWidth - pane.clientWidth;
  // The panel's right edge lines up with the header's keys (the gutter), clear of the scrollbar.
  const inset = Math.max(px("--gutter"), bar + px("--sp-8"));
  const free = pane.getBoundingClientRect().right - inset - col.getBoundingClientRect().right;
  return { bar, width: free >= px("--drawer-min") ? Math.min(px("--drawer-w"), Math.floor(free)) : undefined };
}

/**
 * Puts the open panel beside the text when the margin has room, else over it (a drawer, a sheet
 * on phones). Either way the text never moves. Over it, it is a modal dialog with a scrim that
 * closes it; beside it, part of the page.
 */
function place(host: PubHost): void {
  const { ui } = host;
  const panel = ui.panel;
  if (!panel) return;
  const { bar, width } = room(host);
  const beside = width !== undefined;
  panel.style.setProperty("--bar", `${bar}px`);
  panel.style.setProperty("--beside-w", `${width ?? 0}px`);
  if (ui.beside === beside) return;
  const was = ui.beside;
  ui.beside = beside;
  panel.classList.toggle("beside", beside);
  panel.setAttribute("role", beside ? "complementary" : "dialog");
  if (beside) panel.removeAttribute("aria-modal");
  else panel.setAttribute("aria-modal", "true");
  if (beside) {
    ui.scrim?.remove();
    ui.scrim = undefined;
  } else if (!ui.scrim) {
    ui.scrim = h("div", { class: "scrim", onclick: () => closePanel(host) });
    host.root.append(ui.scrim);
  }
  // Beside turned modal (a narrower window, write to split): focus left in the text behind the
  // scrim would type into hidden text and miss Esc and the trap.
  if (was && !beside && !panel.contains(document.activeElement)) panel.querySelector<HTMLElement>("button")?.focus();
}

/** Opens the panel (it stays open if it is); `time` puts the cursor in the time field. */
export function openPanel(host: PubHost, time = false): void {
  const { pub, ui } = host;
  if (!ui.panel) {
    ui.opener = document.activeElement instanceof HTMLElement && document.activeElement !== document.body ? document.activeElement : undefined;
    ui.panel = h("div", { class: "panel", "aria-labelledby": "pub-panel-title" });
    host.body.append(ui.panel);
    host.root.classList.add("panel-open");
    host.root.querySelector("[data-panel-btn]")?.setAttribute("aria-pressed", "true");
    place(host);
    // The window resized or the view changed (write, split, preview): beside or over follows.
    // The panes and columns too: a pane scrollbar appearing or a font loading moves the column
    // without resizing the body.
    const sized = new ResizeObserver(() => place(host));
    sized.observe(host.body);
    for (const e of host.body.querySelectorAll(".pane, .pane .col")) sized.observe(e);
    const moded = new MutationObserver(() => place(host));
    moded.observe(host.root, { attributes: true, attributeFilter: ["data-mode"] });
    const panel = ui.panel;
    // Over the text, the text gets no focus back: CodeMirror retakes it when its measure after a
    // resize re-applies a cursor (End on a wrapped row), after place() moved focus into the panel.
    const held = (e: FocusEvent) => {
      if (!ui.beside && e.target instanceof Node && host.body.contains(e.target) && !panel.contains(e.target)) panel.querySelector<HTMLElement>("button")?.focus();
    };
    document.addEventListener("focusin", held);
    ui.unwatch = () => (sized.disconnect(), moded.disconnect(), document.removeEventListener("focusin", held));
    panel.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        closePanel(host);
      } else if (e.key === "Tab" && !ui.beside) {
        const keys = focusables(panel);
        const first = keys[0];
        const last = keys[keys.length - 1];
        if (e.shiftKey && document.activeElement === first) (e.preventDefault(), last?.focus());
        else if (!e.shiftKey && document.activeElement === last) (e.preventDefault(), first?.focus());
      }
    });
    ui.draw = () => draw(host);
    draw(host);
    ui.panel.querySelector<HTMLElement>("button, input")?.focus();
  }
  if (time) host.ui.panel?.querySelector<HTMLElement>(pub.later ? "[data-at]" : "[data-slug]")?.focus();
  else if (ui.slugError) ui.panel.querySelector<HTMLElement>("[data-slug]")?.focus();
}

export function togglePanel(host: PubHost): void {
  if (host.ui.panel) {
    closePanel(host);
  } else openPanel(host);
}

/** The language and translation sections, loaded the first time the panel opens (the editor's first paint does not need them). */
let langMod: typeof import("./lang") | undefined;

function draw(host: PubHost): void {
  const { pub, ui, st } = host;
  const panel = ui.panel;
  if (!panel) return;
  // A redraw (the post was created, its status moved) while the writer is in a field keeps them
  // there: the same field gets focus and caret back, and text typed into the tag field stays.
  const was = document.activeElement;
  const text = (e: Element | null): e is HTMLInputElement => e?.tagName === "INPUT" || e?.tagName === "TEXTAREA";
  const keep =
    was instanceof HTMLElement && panel.contains(was) && was.id
      ? { id: was.id, from: text(was) ? was.selectionStart : null, to: text(was) ? was.selectionEnd : null, tag: was.id === "pf-tags" && text(was) ? was.value : undefined }
      : undefined;
  queueMicrotask(() => {
    if (!keep) return;
    const el = panel.querySelector<HTMLElement>(`#${keep.id}`);
    if (!el || el === was) return;
    if (keep.tag !== undefined && text(el)) el.value = keep.tag;
    el.focus();
    if (text(el) && keep.from !== null && keep.to !== null) el.setSelectionRange(keep.from, keep.to);
  });
  // A scheduled post shows its time; "later" with no time yet starts a day from now.
  if (!pub.at && pub.status === "scheduled" && pub.publishedAt) pub.at = localValue(pub.publishedAt);
  const plan = slugPlan(pub, host.text()[0]);
  const slug = h("input", {
    class: "input",
    id: "pub-slug",
    "data-slug": "",
    value: pub.typed ?? plan.slug,
    spellcheck: "false",
    autocapitalize: "none",
    autocomplete: "off",
    "aria-describedby": "pub-slug-hint",
    oninput: () => {
      pub.typed = slug.value;
      ui.slugError = undefined;
      ui.slugPost = undefined;
      err.textContent = "";
      err.hidden = true;
    },
    onchange: () => {
      // Normalised once the writer leaves the field; emptied, it goes back to following the title.
      pub.typed = slug.value.trim() ? slugify(slug.value) : undefined;
      slug.value = pub.typed ?? slugPlan(pub, host.text()[0]).slug;
    },
  });
  const prefix = address(host, host.lang, "");
  // Hidden while empty, so it adds no gap under the field.
  const err = h("p", { class: "err", role: "alert" }, ui.slugError ?? "", ui.slugError && ui.slugPost !== undefined ? [" ", h("a", { href: editHref(ui.slugPost), target: "_blank", rel: "noopener" }, t("admin.editor.pub.slug_conflict_open"))] : null);
  err.hidden = !ui.slugError;
  const at = h("input", {
    class: "input",
    type: "datetime-local",
    "data-at": "",
    value: pub.at,
    min: localValue(Date.now()),
    "aria-label": t("admin.editor.pub.when_at"),
    oninput: () => {
      pub.at = at.value;
      timeNote.textContent = "";
      paintZone();
    },
  });
  at.hidden = !pub.later;
  // The clock the time is on, with its offset at the chosen time (daylight time moves it).
  const zoneNote = h("p", { class: "hint", "data-zone": "" });
  const paintZone = (): void => {
    const ms = atMs(pub.at);
    const zone = zoneLabel(Number.isNaN(ms) ? Date.now() : ms);
    const lost = lostZone();
    zoneNote.textContent = lost ? t("admin.editor.pub.zone_lost", { zone: zoneCity(lost), here: zone }) : hasSiteZone() ? t("admin.editor.pub.zone_site", { zone }) : t("admin.editor.pub.zone_browser", { zone });
  };
  paintZone();
  zoneNote.hidden = !pub.later;
  const timeNote = h("p", { class: "err", role: "alert" });
  const pick = (later: boolean) => () => {
    pub.later = later;
    if (later && !pub.at) {
      pub.at = localValue(Date.now() + 86_400_000);
      at.value = pub.at;
    }
    at.hidden = !later;
    zoneNote.hidden = !later;
    paintZone();
    host.relabel();
  };
  const button = (later: boolean) => label({ ...pub, later });
  const radio = (later: boolean, text: string) =>
    h("label", { class: "opt" }, h("input", { type: "radio", class: "rd", name: "pub-when", checked: pub.later === later, onchange: pick(later) }), text);
  const live = pub.status !== "draft";
  const danger = (key: "unpublish" | "trash", btn: string, q: string, hint: string, text: string, f: (h: PubHost, viaKey: boolean) => Promise<void>) => {
    const b = h("button", { class: "btn quiet danger flush", type: "button", "data-act": key, disabled: !!ui.busy, onclick: () => ask(b, q, hint, text, (key) => void f(host, key)) }, btn);
    return h("div", {}, b);
  };
  const langSlot = h("div", { class: "lang-slot" });
  const fillLang = (m: typeof import("./lang")): void =>
    langSlot.replaceChildren(...m.langSections({ api: host.api, id: pub.id, lang: host.lang, multi: host.multi, offline: host.offline, status: pub.status, site: host.site, post: host.post, text: host.text, setLang: (l) => setLang(host, l), follow: host.follow }, ui, () => draw(host)));
  if (langMod) fillLang(langMod);
  else
    void Promise.all([import("./lang"), loadArea("langs")]).then(([m]) => {
      langMod = m;
      fillLang(m);
    });
  panel.replaceChildren(
    h("div", { class: "panel-head" }, h("h2", { id: "pub-panel-title" }, t("admin.editor.pub.settings")), h("button", { class: "ib", id: "pf-close", type: "button", "aria-label": t("admin.editor.pub.close"), onclick: () => togglePanel(host) }, icon("close"))),
    h(
      "div",
      { class: "panel-body" },
      h(
        "div",
        { class: "psec" },
        h(
          "div",
          { class: "prow" },
          h("label", { class: "k", for: "pub-slug" }, t("admin.editor.pub.slug")),
          h("div", { class: "prefix" }, h("span", {}, prefix), slug),
          err,
          h("span", { class: "hint", id: "pub-slug-hint" }, pub.status === "published" ? t("admin.editor.pub.slug_hint_pub") : t("admin.editor.pub.slug_hint")),
        ),
      ),
      ...fieldSections({
        api: host.api,
        fieldsUi: (ui.fields ??= newFieldsUi(host.tagNames)),
        fields: host.fields,
        setFields: host.setFields,
        autoExcerpt: host.autoExcerpt,
        canUpload: host.canUpload,
        offline: host.offline,
      }),
      // After the fields: the chunk arrives later, so what it adds must not push the sections the writer already sees.
      langSlot,
      h(
        "div",
        { class: "psec" },
        h("div", { class: "cap" }, t("admin.editor.pub.publishing")),
        h("div", { class: "opt-wrap" }, radio(false, t("admin.editor.pub.when_now", { button: button(false) })), radio(true, t("admin.editor.pub.when_later"))),
        at,
        zoneNote,
        timeNote,
      ),
      pub.id === undefined || host.trashed()
        ? null
        : h(
            "div",
            { class: "psec" },
            live ? danger("unpublish", t("admin.editor.pub.unpublish"), t("admin.editor.pub.unpublish_q"), t("admin.editor.pub.unpublish_hint"), t("admin.editor.pub.unpublish_go"), unpublish) : null,
            danger("trash", t("admin.editor.pub.trash"), t("admin.editor.pub.trash_q"), t("admin.editor.pub.trash_hint"), t("admin.editor.pub.trash"), trash),
          ),
    ),
  );
  const tags = panel.querySelector<HTMLInputElement>("#pf-tags");
  if (tags && ui.tagDraft) tags.value = ui.tagDraft;
  ui.tagDraft = undefined;
}
