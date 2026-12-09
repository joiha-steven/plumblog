/**
 * The writing screen (docs/ARCHITECTURE.md, Admin and editor): title and Markdown body with
 * live styling, Write / Split / Preview, a toolbar that steps back while you type, a
 * selection bubble, the "/" block menu, focus mode, typewriter scrolling, a word count and
 * drafts saved in this browser, then on the server (sync.ts). Loaded as its own chunk, only
 * on the editor route.
 */

import { redo, undo } from "@codemirror/commands";
import { Annotation, type EditorSelection, Transaction } from "@codemirror/state";
import { EditorView, type ViewUpdate } from "@codemirror/view";
import { type Api, type MediaItem, type Result, session } from "../api/client";
import type { Post } from "../api/model.gen";
import { type Child, h } from "../dom";
import { type IconName, icon } from "../icons";
import { num, t } from "../i18n";
import type { SiteInfo } from "../langs";
import { pending as newLang } from "./new-lang";
import type { Ctx, FrameStart } from "./frame";
import { HREF, editHref, go } from "../router";
import { closePop, limitText, openPop, openPopEl, toast } from "../ui";
import { BLOCKS, type Block, blockName, fold, picker } from "./blocks";
import { createEditor, inCode, removeCard, showCard } from "./cm";
import { HIGHLIGHTS, heading, highlight, highlightAt, link, linePrefixes, wrap } from "./commands";
import { appKey, editorKeys, shortcutOf, withKey } from "./keys";
import { openSheet } from "./sheet";
import { openHeadings } from "./jump";
import { type Outline, mountOutline } from "./outline";
import { labelOf, libraryContent } from "./library";
import { formatBytes, nameOf } from "../media/logic";
import { mdAlt, mdUrl } from "./md-text";
import { type Draft, type SaveResult, draftKey, dropDraft, followMoved, holdOpen, sweepMoved, loadDraft, loadSides, putDraft, putNow, saveDraft, sideKey } from "./drafts";
import { draftFields, draftText, startState } from "./start";
import { tidyChanges } from "./tidy";
import { type Fields, MAX_GOAL, type Meta, NO_FIELDS, type Text, applyMeta, diffFields, fieldsOf, sameText, textOf } from "./meta";
import { activeZone, atMs, loadSiteZone, localValue } from "../zone-clock";
import { created, fromPost, label as pubLabel, newPub } from "./pub";
import type { PubHost, PubUi } from "./publish";
import type { Sync } from "./sync";
import { wordCount } from "./goal";
import { previewProblem } from "./preview";
import { roving } from "./roving";
import { loadEditorType, postOnce } from "../early";
import { chunkFailed, failed } from "../ui";

export interface EditorOptions {
  root: HTMLElement;
  api: Api;
  /** The post being edited; undefined for a new one. */
  post: Post | undefined;
  /** The signed-in user: drafts are kept per user. */
  user: number;
  /** The admin's language: the fallback when the site's own is not known. */
  lang: string;
  /** The site's main language (a new post's language) and whether it has a page per language, read once; undefined when it could not be. */
  site?: Promise<SiteInfo | undefined> | undefined;
  /** The page's CSP nonce (boot data), for CodeMirror's `<style>` element. */
  nonce: string;
  /** The `media.upload` permission: without it the picture popover offers the library only. */
  upload: boolean;
  /** Whether the network is gone (or the mock says so). */
  offline: () => boolean;
  /** Where the writer left the read-only frame (frame.ts) this editor replaces, read at the swap. */
  start?: () => FrameStart;
}

type Mode = "write" | "split" | "preview";

/** Where a tool sits: every width, not on phones, only from 760 px, or only in "More". */
type Show = "all" | "wide" | "mid" | "menu";
interface Tool {
  id: string;
  icon: IconName;
  show: Show;
}
const TOOLS: Tool[][] = [
  [{ id: "heading", icon: "heading", show: "all" }],
  [
    { id: "bold", icon: "bold", show: "all" },
    { id: "italic", icon: "italic", show: "all" },
    { id: "highlight", icon: "highlight", show: "mid" },
    // Highlight takes strikethrough's place so the bar keeps its width; strikethrough stays in
    // the selection bubble and, with underline, in "More".
    { id: "underline", icon: "underline", show: "menu" },
    { id: "strike", icon: "strike", show: "menu" },
    { id: "code", icon: "code", show: "mid" },
  ],
  [
    { id: "link", icon: "link", show: "all" },
    { id: "quote", icon: "quote", show: "mid" },
    { id: "picture", icon: "image", show: "all" },
  ],
  [
    { id: "list", icon: "ul", show: "wide" },
    { id: "numbered", icon: "ol", show: "mid" },
    { id: "task", icon: "task", show: "mid" },
  ],
  [
    { id: "table", icon: "table", show: "wide" },
    { id: "math", icon: "math", show: "menu" },
    { id: "footnote", icon: "footnote", show: "menu" },
    { id: "divider", icon: "hr", show: "menu" },
  ],
  [
    { id: "undo", icon: "undo", show: "wide" },
    { id: "redo", icon: "redo", show: "wide" },
  ],
];
/** The largest picture taken as is: bigger ones are almost always a mistake (a raw camera
 * file, a scan) and would take minutes on a phone connection. */
const MAX_PICTURE = 20 * 1024 * 1024;
/** Marks the tidy a save makes (tidy.ts), so it does not count as an edit. */
const tidied = Annotation.define<boolean>();
const SHOW_CLASS: Record<Show, string> = { all: "", wide: " wide-only", mid: " wide-only mid", menu: " menu-only" };

const toolName = (id: string): string =>
  // i18n: admin.editor.tool.heading admin.editor.tool.bold admin.editor.tool.italic admin.editor.tool.strike admin.editor.tool.code admin.editor.tool.link admin.editor.tool.quote admin.editor.tool.picture admin.editor.tool.list admin.editor.tool.numbered admin.editor.tool.task admin.editor.tool.table admin.editor.tool.math admin.editor.tool.footnote admin.editor.tool.divider admin.editor.tool.undo admin.editor.tool.redo admin.editor.tool.highlight admin.editor.tool.underline
  t(`admin.editor.tool.${id}`);

/** A menu row's shortcut, right-aligned and quiet, or nothing when it has none. */
const kbd = (id: string): HTMLElement | null => {
  const k = shortcutOf(id);
  return k ? h("span", { class: "k" }, k) : null;
};

const modeName = (m: Mode): string =>
  // i18n: admin.editor.mode.write admin.editor.mode.split admin.editor.mode.preview
  t(`admin.editor.mode.${m}`);

const statusName = (s: Post["status"]): string =>
  // i18n: admin.status.draft admin.status.scheduled admin.status.published admin.status.trashed
  t(`admin.status.${s}`);

/** The last editor's final local save, flushed when it left the page; the next mount reads after it. */
let flushed: Promise<unknown> = Promise.resolve();

/** A name for this tab's side copy of a draft (drafts.ts sideKey). */
const newTab = (): string => crypto.randomUUID().replaceAll("-", "").slice(0, 16);

/** The editor without its frame (main.ts: the frame chunk failed or did not come): frame.ts `openEditor` less the frame. */
export async function openDirect(c: Ctx): Promise<void> {
  const typed = loadEditorType(c.nonce);
  let post: Post | undefined;
  if (c.id !== undefined) {
    const r = await postOnce(c.api, c.id);
    if (!c.live()) return;
    if (!r.ok) return c.fail(failed(r.error, c.retry));
    post = r.value;
  }
  await typed;
  try {
    await mountEditor({ ...c, post, lang: post ? c.lang : ((await c.site)?.lang ?? c.lang) });
  } catch (e) {
    if (c.live()) c.fail(chunkFailed("editor", e, c.retry, c.offline));
  }
}

export async function mountEditor(o: EditorOptions): Promise<void> {
  newLang.lang = undefined;
  const post = o.post;
  // A new post's draft key lives in its URL (?draft=), so a reload finds it again and two new
  // posts, in two tabs, never share one.
  const url = new URL(location.href);
  let newId = url.searchParams.get("draft") ?? "";
  if (post === undefined && !/^[a-z0-9]{12,32}$/.test(newId)) {
    newId = crypto.randomUUID().replaceAll("-", "").slice(0, 16);
    url.searchParams.set("draft", newId);
    history.replaceState(history.state, "", url);
  }
  const key = draftKey(o.user, post?.id, newId);
  await flushed;
  // Redrawn (online/offline) while an earlier mount was creating this post: open the post it
  // became rather than creating a second one (sync.ts `settled`, at most 8 s).
  if (post === undefined) {
    const made = await import("./sync").then(
      (m) => m.settled(key, o.user),
      () => undefined,
    );
    if (made) {
      history.replaceState(history.state, "", editHref(made.id));
      return go(editHref(made.id));
    }
    // Created by a page that is gone (its copy of the last keys may still be under this key):
    // open the post, copies moved with it, rather than create it twice.
    const moved = await followMoved(key);
    if (moved !== undefined) {
      history.replaceState(history.state, "", editHref(moved));
      return go(editHref(moved));
    }
  }
  holdOpen();
  void sweepMoved(o.user);
  const local = await loadDraft(key);
  const { st, fromLocal, serverMoved } = startState(key, local, post);
  /** This page load's side copy (drafts.ts sideKey): the only one it ever writes. */
  const tab = newTab();
  let own: { key: string; rev: number } | undefined;
  // Copies other pages left (a tab paused or closed): one with the text this editor opens with
  // holds nothing new and goes; every other is offered, newest first, one choice after another
  // (none comes back on the next open), never taken in silently. Typing meanwhile goes to this
  // page's own copy, never to theirs.
  /** Tags, series, cover and excerpt as the editor shows them: the server copy's with the draft's changes (meta.ts). */
  let fields: Fields = draftFields(fromLocal ? local : undefined, post);
  const opening: Text = [local?.title ?? post?.title ?? "", local?.body ?? post?.markdown ?? "", fields];
  const offers: { key: string; rev: number }[] = [];
  for (const c of await loadSides(key)) {
    if (sameText(draftText(c.draft, post), opening)) await dropDraft(c.key, c.draft.rev);
    else offers.push({ key: c.key, rev: c.draft.rev });
  }
  if (offers.length) st.paused = true;
  let sync: Sync | undefined;
  /** The settings panel's state (publish.ts). */
  const ui: PubUi = {};
  /** The server's automatic excerpt, the excerpt field's placeholder while none is written. */
  let autoExcerpt = post?.excerpt_auto ? post.excerpt : "";
  /**
   * Tag names by id from every server copy seen (`tag_names`, in `tags` order): the panel's chips
   * draw named on their first paint, so nothing moves when they would have arrived (fields.ts).
   */
  const tagNames = new Map<number, string>();
  const learnNames = (p: Post) => {
    // A list that does not match `tags` is not trusted: a name on the wrong chip is worse than a late one.
    if (p.tag_names.length === p.tags.length) p.tags.forEach((id, i) => tagNames.set(id, p.tag_names[i] ?? ""));
  };
  /** A save's answer: its automatic excerpt and its tag names. */
  const learn = (p: Post) => {
    autoExcerpt = p.excerpt_auto ? p.excerpt : "";
    learnNames(p);
    if (p.lang !== lang) follow(p.lang);
  };
  if (post) learnNames(post);
  // The post's language: it follows a change made in the settings panel (follow below).
  let lang = post?.lang ?? o.lang;
  const pub = newPub(post);
  // By-language addresses until the site's setting is known (the old behaviour); a new post waited for it already.
  let multi = true;
  void o.site?.then((s) => {
    if (s) multi = s.multilang;
  });
  // The site's zone (zone.ts reads it once, the post list may have): times shown before it arrives keep their instant.
  const zoneBefore = activeZone();
  void loadSiteZone(o.api).then(() => {
    const was = pub.at ? atMs(pub.at, zoneBefore) : Number.NaN;
    if (!Number.isNaN(was)) pub.at = localValue(was);
    ui.draw?.();
  });
  const start = fromLocal ? local : undefined;
  let title = start?.title ?? post?.title ?? "";
  const body = start?.body ?? post?.markdown ?? "";

  let mode: Mode = "write";
  let focusMode = false;
  let typewriter = false;
  const wide = () => document.documentElement.clientWidth >= 1200;
  const canSplit = () => document.documentElement.clientWidth >= 900;
  const phone = () => document.documentElement.clientWidth < 600;

  /* ---------- frame ---------- */
  const saved = h("span", { class: "saved", "aria-live": "polite" });
  const saved2 = h("span", {});
  const stLabel = h("span", {}, statusName(pub.status));
  const chip = h("span", { class: `st ${pub.status}` }, statusName(pub.status));
  // The post's language beside its status, only where it says something (several languages, or not the site's).
  const langChip = h("span", { class: "lt", lang, title: lang }, lang);
  let siteInfo: SiteInfo | undefined;
  const showChip = () => {
    langChip.hidden = !siteInfo || !(siteInfo.multilang || siteInfo.lang !== lang);
  };
  showChip();
  void o.site?.then((s) => {
    siteInfo = s;
    showChip();
  });
  /** The post's language changed (the panel, or a save's answer): everything that names it follows. */
  function follow(l: string): void {
    lang = l;
    langChip.textContent = l;
    langChip.lang = l;
    langChip.title = l;
    showChip();
    titleIn.lang = l;
    cmHost.lang = l;
    view?.contentDOM.setAttribute("lang", l);
  }
  const gear = h("button", { type: "button", class: "ib", "data-panel-btn": "", "aria-pressed": "false", "aria-label": t("admin.editor.pub.settings"), title: t("admin.editor.pub.settings_tip") }, icon("panel"));
  const pubBtn = h("button", { type: "button", class: "btn primary" }, pubLabel(pub));
  const wc = wordCount("wc");
  const wc2 = wordCount("num");
  const modes = h("div", { class: "seg", role: "group", "aria-label": t("admin.editor.modes") });
  const titleIn = h("textarea", {
    class: "title-in",
    rows: 1,
    placeholder: t("admin.editor.title_placeholder"),
    "aria-label": t("admin.editor.title_label"),
    lang,
  });
  titleIn.value = title;
  const cmHost = h("div", { lang });
  const toolbar = h("div", { class: "tools", role: "toolbar", "aria-label": t("admin.editor.toolbar") });
  const toolsWrap = h("div", { class: "tools-wrap" }, toolbar);
  const choiceSlot = h("div", {});
  /** The trashed state's banner, with Restore. */
  const trashSlot = h("div", {});
  const note = h("div", {});
  const write = h(
    "div",
    { class: "pane ed-write" },
    toolsWrap,
    trashSlot,
    choiceSlot,
    h(
      "div",
      { class: "col" },
      titleIn,
      note,
      cmHost,
      h("div", { class: "phone-status" }, h("span", {}, stLabel, " \u00b7 ", saved2), wc2.el),
    ),
  );
  const previewPane = h("div", { class: "pane ed-preview" });
  const edBody = h("main", { class: "ed-body" }, write, previewPane); // the landmark the writing sits in
  const root = h(
    "div",
    { class: "ed", "data-mode": mode },
    h(
      "header",
      { class: "head ed-top" },
      h("a", { class: "ib flush-start", href: HREF.posts, "aria-label": t("admin.editor.back"), title: t("admin.editor.back") }, icon("back")),
      h("div", { class: "crumb" }, h("span", {}, t("admin.nav.posts")), chip, langChip, wc.el),
      h("div", { class: "ed-mid" }, modes),
      h("div", { class: "ed-actions" }, saved, gear, pubBtn),
    ),
    edBody,
  );
  // The frame's last scroll and click, taken at the swap (the awaits above can take a while).
  // Used only if the frame showed the text this editor opens with: otherwise its offsets point at other words.
  const left = o.start?.();
  o.root.replaceChildren(root);

  /** The outline in the margin (outline.ts), made once the editor exists. */
  let outline: Outline | undefined;
  /* ---------- modes and preview ---------- */
  const drawModes = () => {
    if (mode === "split" && !canSplit()) mode = "write";
    root.dataset["mode"] = mode;
    root.classList.toggle("wide", wide());
    outline?.place();
    const opts: [Mode, IconName][] = [["write", "pen"], ...(canSplit() ? ([["split", "split"]] as [Mode, IconName][]) : []), ["preview", "eye"]];
    const had = modes.contains(document.activeElement); // rebuilt keys: focus goes to the pressed one, never the page
    // Named on the key itself: narrow phones hide the label and show only the icon.
    const key = ([m, ic]: [Mode, IconName]) => h("button", { type: "button", "aria-pressed": String(m === mode), "aria-label": modeName(m), onclick: () => setMode(m) }, phone() ? icon(ic) : null, h("span", { class: "lbl" }, modeName(m)));
    modes.replaceChildren(...opts.map(key));
    if (had) modes.querySelector<HTMLElement>('[aria-pressed="true"]')?.focus();
  };
  const setMode = (m: Mode) => {
    mode = m;
    drawModes();
    if (m !== "write") preview();
  };

  // The Worker renders the draft with the site's theme into a sandboxed frame: the preview is
  // the published page, and no theme code ever runs in the admin itself. No scripts in the
  // frame: the page is complete as rendered (math, code), so same-origin is safe to grant and
  // lets the theme's fonts load (an opaque origin fails their CORS check).
  // Each preview loads into a fresh frame, swapped in once loaded: a frame's first load
  // replaces its blank page instead of adding to the history, so Back still leaves the editor.
  // The unsaved text is posted, so the preview never waits for a save.
  let frame: HTMLIFrameElement | undefined;
  /** The frame still loading; a newer preview removes it, which cancels its request. */
  let pending: HTMLIFrameElement | undefined;
  let frames = 0;
  const field = (name: string) => h("input", { type: "hidden", name });
  const fTitle = field("title");
  const fBody = field("body");
  const fLang = field("lang");
  // The post's settings, so the preview shows its excerpt, tags, series, cover, author and date.
  const fId = field("id");
  const fExcerpt = field("excerpt");
  const fTags = field("tags");
  const fSeries = field("series_id");
  const fCover = field("cover_media_id");
  const form = h("form", { method: "post", class: "sr", "aria-hidden": "true" }, fTitle, fBody, fLang, fId, fExcerpt, fTags, fSeries, fCover);
  /** Focus in the note about to go (its Try again): moved to `to`, never dropped to the page. */
  const keepFocus = (to: HTMLElement) => {
    if (previewPane.querySelector(":scope > .empty")?.contains(document.activeElement)) to.focus();
  };
  const pvNote = (k: "offline" | "error") =>
    h(
      "div",
      { class: "empty full", role: k === "error" ? "alert" : "status" },
      icon(k === "offline" ? "offline" : "eye"),
      h("strong", {}, k === "offline" ? t("admin.editor.preview_offline_title") : t("admin.editor.preview_error_title")),
      h("span", {}, k === "offline" ? t("admin.editor.preview_offline_hint") : t("admin.editor.preview_error_hint")),
      k === "error" ? h("button", { type: "button", class: "btn", onclick: () => preview() }, t("admin.state.retry")) : null,
    );
  const showNote = (k: "offline" | "error") => {
    pending?.remove();
    pending = undefined;
    frame?.remove();
    frame = undefined;
    const focused = previewPane.querySelector(":scope > .empty")?.contains(document.activeElement) ?? false;
    const n = pvNote(k);
    // The form stays in the pane, so the next preview posts without rebuilding it.
    previewPane.replaceChildren(form, n);
    // Try again pressed and failed again: focus goes to the new note's button (the offline note
    // has none: the pressed mode button), never to the page.
    if (focused) (n.querySelector("button") ?? modes.querySelector<HTMLElement>('[aria-pressed="true"]'))?.focus();
  };
  const loadPreview = () => {
    pending?.remove();
    const next = h("iframe", { class: "pv-frame", name: `pb-preview-${++frames}`, title: t("admin.editor.preview_label"), sandbox: "allow-same-origin" });
    pending = next;
    next.hidden = true;
    const loaded = () => {
      // Chrome fires a load for the frame's first blank page as it is appended: not the answer.
      if (pending !== next || next.contentDocument?.URL === "about:blank") return;
      next.removeEventListener("load", loaded);
      pending = undefined;
      const problem = previewProblem(next);
      if (problem !== undefined) {
        console.warn(`preview failed: ${problem}`);
        showNote(o.offline() ? "offline" : "error");
        return;
      }
      // Same origin (no scripts in it), so the reading position carries over.
      const y = frame?.contentWindow?.scrollY ?? 0;
      frame?.remove();
      frame = next;
      next.hidden = false;
      keepFocus(next);
      for (const n of previewPane.querySelectorAll(":scope > .empty")) n.remove();
      next.contentWindow?.scrollTo(0, y);
    };
    next.addEventListener("load", loaded);
    if (!form.isConnected || (frame && !frame.isConnected)) previewPane.replaceChildren(...(frame ? [frame] : []), form);
    previewPane.append(next);
    form.target = next.name;
    form.submit();
  };
  let previewTimer: ReturnType<typeof setTimeout> | undefined;
  const preview = () => {
    clearTimeout(previewTimer);
    previewTimer = setTimeout(() => {
      if (o.offline()) return showNote("offline");
      form.action = o.api.previewUrl;
      fTitle.value = titleIn.value;
      fBody.value = view.state.doc.toString();
      fLang.value = lang;
      fId.value = pub.id === undefined ? "" : String(pub.id);
      fExcerpt.value = fields.excerpt;
      fTags.value = fields.tags.join(",");
      fSeries.value = fields.series_id === null ? "" : String(fields.series_id);
      fCover.value = fields.cover_media_id === null ? "" : String(fields.cover_media_id);
      loadPreview();
    }, 350);
  };

  /* ---------- saving ---------- */
  let saveTimer: ReturnType<typeof setTimeout> | undefined;
  let quietTimer: ReturnType<typeof setTimeout> | undefined;
  /** The post is in the trash (opened so, or trashed elsewhere): nothing is sent until Restore. */
  let trashed = post?.status === "trashed";
  // A live post's edits stay here until Update: say they are not on the site.
  // A trashed post shows only its Trashed state: "saved here" would suggest it is still in use.
  const here = () => trashed ? "" : pub.status === "draft" ? t("admin.editor.saved_here") : t("admin.editor.pub.unpublished_changes");
  const setSaved = (text: string, quiet = false) => {
    for (const el of [saved, saved2]) {
      el.textContent = text;
      el.classList.toggle("settled", quiet);
    }
  };
  /** Typed text is not in this device's storage yet: true until the save of the last keys lands. */
  let unsaved = false;
  /** Bumped on every edit: a save landing clears `unsaved` only if nothing was typed since it began. */
  let edits = 0;
  /** The key and rev of this page's next write to its own copy (it follows a moved draft key). */
  const ownNext = (): { key: string; rev: number } => {
    const k = sideKey(st.key, tab);
    return { key: k, rev: own?.key === k ? own.rev + 1 : 1 };
  };
  /** Paused: the text goes to this page's own copy, never over the other tab's draft. */
  const saveSide = async (d: Omit<Draft, "rev">): Promise<SaveResult> => {
    const old = own;
    const to = ownNext();
    const res = await putDraft(to.key, { ...d, rev: to.rev });
    if (res !== "saved") return res;
    own = to;
    // The draft key moved (a new post was created) while paused: the copy follows it.
    if (old && old.key !== to.key) await dropDraft(old.key, old.rev);
    return res;
  };
  /** Once its text is in the draft (or the writer chose the other): this page's copy goes. */
  const dropOwn = () => {
    const s = own;
    own = undefined;
    if (s) st.q = st.q.then(() => dropDraft(s.key, s.rev));
    return st.q;
  };
  /** The fields changed against the server copy, as a draft keeps them; undefined when none. */
  const metaNow = (): Meta | undefined => {
    const m = diffFields(fields, st.server?.[2] ?? NO_FIELDS);
    return Object.keys(m).length ? m : undefined;
  };
  /**
   * Where the writer is typing (tidy.ts leaves those lines), focused or not: a switch of tab or
   * app takes the focus between a space and the next word, and saves on the way out.
   */
  const typingAt = (): number[] => view.state.selection.ranges.map((r) => r.head);
  const snapshot = (): Omit<Draft, "rev"> => ({ title: titleIn.value, body: view.state.doc.toString(), base: st.base, version: st.version, savedAt: Date.now(), meta: metaNow() });
  const saveNow = async (): Promise<SaveResult> => {
    // Trailing spaces go first (tidy.ts), so this save carries it: never on the line being typed,
    // never during IME composition, and not an undo step of its own.
    const tidy = view.composing ? [] : tidyChanges(view.state, typingAt(), false);
    if (tidy.length) view.dispatch({ changes: tidy, annotations: [tidied.of(true), Transaction.addToHistory.of(false)] });
    const mark = edits;
    // `unsaved` stays true while this write waits behind a draft move (st.q): a page hidden
    // meanwhile still puts the keys in its own copy (leaving, putNow).
    const landed = () => {
      if (edits === mark) unsaved = false;
    };
    const d = snapshot();
    const paused = st.paused;
    // After any draft move or drop sync.ts has queued, so it reads the current key and rev.
    const job = st.q.then(() => (paused ? saveSide(d) : saveDraft(st.key, d, st.rev)));
    st.q = job;
    const res = await job;
    if (res === "saved") landed();
    if (paused) {
      if (res === "failed") {
        setSaved(t("admin.editor.not_saved"));
        toast(t("admin.editor.not_saved_hint"), 6000);
      } else setSaved(here());
      return res;
    }
    if (res === "conflict") {
      st.paused = true;
      // This text is not in the draft yet: it goes to the side copy now, not at the next key.
      await saveNow();
      // Another page created the post from this new-post key: open it, this copy moved along.
      const moved = st.key.includes(":new-") ? await followMoved(st.key) : undefined;
      if (moved !== undefined) {
        console.warn(`admin editor: ${st.key} became post ${moved} in another page; opening it`);
        history.replaceState(history.state, "", editHref(moved));
        go(editHref(moved));
        return res;
      }
      otherTab();
      return res;
    }
    if (res === "failed") {
      setSaved(t("admin.editor.not_saved"));
      toast(t("admin.editor.not_saved_hint"), 6000);
      return res;
    }
    st.rev++;
    setSaved(here());
    quietTimer = setTimeout(() => setSaved(here(), true), 1800);
    if (mode !== "write" && root.isConnected) preview();
    sync?.changed();
    return res;
  };
  const dirty = () => {
    clearTimeout(saveTimer);
    clearTimeout(quietTimer);
    setSaved(t("admin.editor.saving"));
    unsaved = true;
    edits++;
    saveTimer = setTimeout(saveNow, 700);
  };
  setSaved(fromLocal || (post && pub.status === "draft") ? here() : "", true);

  /* ---------- two texts: the writer chooses, never a silent pick ---------- */
  const setText = (tt: string, bb: string, ff: Fields) => {
    fields = ff;
    ui.draw?.();
    titleIn.value = tt;
    title = tt;
    fit();
    view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: bb } });
    count();
  };
  const choice = (head: string, hint: string, keep: [string, () => void], other: [string, () => void]) => {
    const pick = (f: () => void) => () => {
      choiceSlot.replaceChildren();
      f();
      pubState();
    };
    choiceSlot.replaceChildren(
      h(
        "div",
        { class: "banner choice", role: "alert" },
        icon("alert"),
        h("div", { class: "grow" }, h("b", {}, head), " ", hint),
        h("button", { type: "button", class: "btn", onclick: pick(keep[1]) }, keep[0]),
        h("button", { type: "button", class: "btn quiet", onclick: pick(other[1]) }, other[0]),
      ),
    );
    pubState();
  };
  /** A server choice not picked yet: a tab choice shown over it hands back to it. */
  let pendingServer: Post | undefined;
  /** The server copy moved on since this device's draft began. Either pick bases the text on it. */
  const serverChoice = (p: Post) => {
    pendingServer = p;
    learnNames(p);
    // A tab choice is open (paused): it hands back to this one once picked (otherTab settle).
    if (st.paused && choiceSlot.childElementCount > 0) return;
    const adopt = () => {
      pendingServer = undefined;
      Object.assign(st, { hold: false, base: p.updated_at, version: p.version, server: textOf(p) });
    };
    choice(
      t("admin.editor.conflict.server_title"),
      t("admin.editor.conflict.server_hint"),
      [t("admin.editor.conflict.keep_mine"), () => (adopt(), dirty())],
      [t("admin.editor.conflict.use_saved"), () => (adopt(), setText(p.title, p.markdown, fieldsOf(p)))],
    );
  };
  /**
   * Another tab saved this draft after this tab last read it, or (`other`) another page left a
   * side copy of it. Copies go only once the writer's pick is in the draft: this page's own,
   * and the other one if nothing was written to it since it was offered.
   */
  const otherTab = (other?: { key: string; rev: number }) => {
    const settle = async (dropOther: number | undefined) => {
      if ((await saveNow()) !== "saved") return;
      await dropOwn();
      if (other && dropOther !== undefined) await dropDraft(other.key, dropOther);
      const next = offers.shift();
      if (next) {
        st.paused = true;
        return otherTab(next);
      }
      if (pendingServer && choiceSlot.childElementCount === 0) serverChoice(pendingServer);
    };
    choice(
      t("admin.editor.conflict.tab_title"),
      t("admin.editor.conflict.tab_hint"),
      [
        t("admin.editor.conflict.keep_this"),
        async () => {
          st.rev = (await loadDraft(st.key))?.rev ?? 0;
          st.paused = false;
          clearTimeout(saveTimer);
          await settle(other?.rev);
        },
      ],
      [
        t("admin.editor.conflict.load_other"),
        async () => {
          // Read now: the other page may have written more since the choice was shown.
          const theirs = other && (await loadDraft(other.key));
          const main = await loadDraft(st.key);
          const d = theirs ?? main;
          st.paused = false;
          clearTimeout(saveTimer);
          st.rev = main?.rev ?? 0;
          if (d) {
            st.base = d.base;
            st.version = d.version;
            // A copy's fields were saved as changes against the server copy, as this page's are.
            setText(d.title, d.body, applyMeta(st.server?.[2] ?? NO_FIELDS, d.meta));
          }
          await settle(theirs?.rev);
        },
      ],
    );
  };

  const text = (): Text => [titleIn.value, view.state.doc.toString(), fields];
  const count = () => {
    const all = `${titleIn.value} ${view.state.doc.toString()}`;
    wc.show(all, fields.word_goal);
    wc2.show(all, fields.word_goal);
    pubState();
  };
  /** The word goal popover, from the word count: saved with the post like a field (meta.ts). */
  const openGoal = (anchor: HTMLElement) => {
    const input = h("input", { class: "input", id: "goal-in", type: "text", inputmode: "numeric", autocomplete: "off", "aria-describedby": "goal-err" }) as HTMLInputElement;
    input.value = fields.word_goal === null ? "" : String(fields.word_goal);
    const err = h("p", { class: "err", id: "goal-err", role: "alert", hidden: "" });
    const set = (goal: number | null) => {
      if (goal !== fields.word_goal) {
        fields = { ...fields, word_goal: goal };
        dirty();
      }
      count();
      closePop();
    };
    const form = h(
      "form",
      { class: "goal-pop", novalidate: "" },
      h("label", { class: "label", for: "goal-in" }, t("admin.editor.goal.title")),
      input,
      err,
      h("p", { class: "hint" }, t("admin.editor.goal.hint")),
      h("div", { class: "goal-acts" }, fields.word_goal === null ? null : h("button", { type: "button", class: "btn", onclick: () => set(null) }, t("admin.editor.goal.clear")), h("button", { type: "submit", class: "btn primary" }, t("admin.editor.goal.set"))),
    );
    form.addEventListener("submit", (e) => {
      e.preventDefault();
      // Digits, or digits grouped by threes ("1,000", "1.000", "1 000"); never a decimal, so
      // "1.5" is not 15. Empty clears the goal.
      const v = input.value.trim();
      if (!v) return set(null);
      const goal = /^\d+$|^\d{1,3}(?:[.,\s\u00a0\u202f]\d{3})+$/.test(v) ? Number(v.replace(/\D/g, "")) : 0;
      if (goal >= 1 && goal <= MAX_GOAL) return set(goal);
      err.textContent = t("admin.editor.goal.invalid", { max: num(MAX_GOAL) });
      err.hidden = false;
      input.setAttribute("aria-invalid", "true");
      input.focus();
    });
    if (openPop(anchor, form, t("admin.editor.goal.title"), { below: true })) input.focus();
  };
  wc.el.addEventListener("click", () => openGoal(wc.el));
  wc2.el.addEventListener("click", () => openGoal(wc2.el));
  /* ---------- publishing (publish.ts, loaded on first use) ---------- */
  let working = false;
  /** Nothing to publish yet, or a choice between two texts is waiting. */
  const pubState = () => {
    pubBtn.disabled = working || trashed || st.hold || st.paused || (!titleIn.value.trim() && view.state.doc.length === 0);
  };

  /* ---------- typing: toolbar steps back, typewriter keeps the line mid-screen ---------- */
  let typeTimer: ReturnType<typeof setTimeout> | undefined;
  const typing = () => {
    root.classList.add("typing");
    clearTimeout(typeTimer);
    typeTimer = setTimeout(() => root.classList.remove("typing"), 2200);
  };
  root.addEventListener("pointermove", (e) => {
    if (e.movementX || e.movementY) root.classList.remove("typing");
  });
  const typewriterScroll = (v: EditorView) => {
    const head = v.state.selection.main.head;
    requestAnimationFrame(() => {
      const c = v.coordsAtPos(head);
      if (!c) return;
      const box = write.getBoundingClientRect();
      // Read at each scroll, so a change of the system setting applies without a reload.
      const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
      write.scrollTo({ top: write.scrollTop + (c.top - box.top) - box.height * 0.42, behavior: still ? "auto" : "smooth" });
    });
  };

  /* ---------- selection bubble ---------- */
  let bubble: HTMLElement | undefined;
  /** The selection the last table Tab made, until the writer moves it. */
  let tabbed: EditorSelection | undefined;
  const hideBubble = () => {
    bubble?.remove();
    bubble = undefined;
  };
  // A toolbar popover opened from the bar (not from the bubble) replaces the bubble: two floating bars
  // over one selection compete, and the popover may sit right where the bubble is.
  // When it closes with the selection still there and the text had focus, the text gets focus back and
  // the bubble returns, without reselecting. Deferred: closing because another popover opens is not that.
  const dropBubble = (anchor: Element): { onClose?: () => void } => {
    if (bubble?.contains(anchor)) return {};
    hideBubble();
    if (!view.hasFocus) return {};
    return {
      onClose: () =>
        requestAnimationFrame(() => {
          if (openPopEl() || view.state.selection.main.empty) return;
          view.focus();
          showBubble();
        }),
    };
  };
  const showBubble = () => {
    const r = view.state.selection.main;
    // A cell Tab selected (table.ts) is for typing over: no bubble covering the row above.
    if (tabbed?.eq(view.state.selection)) return hideBubble();
    // On touch screens the system's own menu sits on a selection and the bottom bar already
    // acts on it: a floating bubble would only fight them.
    if (r.empty || !view.hasFocus || matchMedia("(pointer: coarse)").matches) return hideBubble();
    // Not while a popover from the bar is open over this selection.
    const pop = openPopEl();
    if (pop && !bubble && !pop.classList.contains("slash")) return;
    const a = view.coordsAtPos(r.from);
    const b = view.coordsAtPos(r.to);
    if (!a || !b) return hideBubble();
    if (!bubble) {
      const items: [string, IconName][] = [
        ["bold", "bold"],
        ["italic", "italic"],
        ["highlight", "highlight"],
        ["strike", "strike"],
        ["code", "code"],
        ["link", "link"],
      ];
      bubble = h(
        "div",
        { class: "bubble", role: "toolbar", "aria-label": t("admin.editor.selection_bar") },
        ...items.map(([id, ic]) => h("button", { class: "ib", type: "button", "aria-label": toolName(id), title: withKey(toolName(id), id), "data-tool": id }, icon(ic))),
      );
      roving(bubble);
      bubble.addEventListener("mousedown", (e) => e.preventDefault());
      bubble.addEventListener("click", (e) => {
        const id = (e.target as Element).closest<HTMLElement>("[data-tool]")?.dataset["tool"];
        if (id) runTool(id, bubble);
      });
      edBody.append(bubble); // inside the main landmark (axe region)
    }
    const vw = document.documentElement.clientWidth;
    const w = bubble.offsetWidth;
    // Post settings open beside the text sits above the bubble (z-drawer > z-bubble): stop short of it.
    const edge = view.dom.closest(".ed")?.querySelector(".panel.beside")?.getBoundingClientRect().left ?? vw;
    const x = Math.max(16, Math.min((a.left + b.right) / 2 - w / 2, edge - w - 16));
    const y = a.top - bubble.offsetHeight - 10;
    bubble.style.left = `${x}px`;
    bubble.style.top = `${Math.max(8, y)}px`;
  };

  /* ---------- link ---------- */
  const linkPrompt = (v: EditorView, anchor?: HTMLElement) => {
    const r = v.state.selection.main;
    const at = v.coordsAtPos(r.from);
    hideBubble();
    const input = h("input", { class: "input", type: "url", id: "pb-link", placeholder: t("admin.editor.link_placeholder"), inputmode: "url", autocomplete: "off" });
    const formEl = h(
      "form",
      { class: "altpop" },
      h("label", { class: "label", for: "pb-link" }, t("admin.editor.link_to")),
      input,
      h(
        "div",
        { class: "btn-row end" },
        h("button", { type: "button", class: "btn quiet", onclick: () => (closePop(false), v.focus()) }, t("admin.common.cancel")),
        h("button", { type: "submit", class: "btn primary" }, t("admin.editor.link_apply")),
      ),
    );
    formEl.addEventListener("submit", (e) => {
      e.preventDefault();
      const url = input.value.trim();
      if (!url) return;
      closePop(false);
      link(v, r.from, r.to, url, t("admin.editor.link_text"));
    });
    const box = at ? new DOMRect(at.left, at.top, 0, at.bottom - at.top) : undefined;
    openPop(anchor ?? cmHost, formEl, t("admin.editor.link_to"), box ? { at: box } : {});
  };

  /* ---------- pasting and pictures ---------- */
  /** Asks for a picture's description after it is added; it stays empty if the writer skips. */
  const altPrompt = (url: string) => {
    const src = `![](${url})`;
    if (!view.state.doc.toString().includes(src)) return;
    const input = h("input", { class: "input", id: "pb-alt", autocomplete: "off", "aria-describedby": "pb-alt-hint" });
    const formEl = h(
      "form",
      { class: "altpop" },
      h("label", { class: "label", for: "pb-alt" }, t("admin.editor.upload.alt_label")),
      input,
      h("p", { class: "hint", id: "pb-alt-hint" }, t("admin.editor.upload.alt_hint")),
      h(
        "div",
        { class: "btn-row end" },
        h("button", { type: "button", class: "btn quiet", onclick: () => (closePop(false), view.focus()) }, t("admin.editor.upload.alt_skip")),
        h("button", { type: "submit", class: "btn primary" }, t("admin.editor.upload.alt_save")),
      ),
    );
    formEl.addEventListener("submit", (e) => {
      e.preventDefault();
      closePop(false);
      // Found again by its address: the text may have moved while the writer typed.
      const now = view.state.doc.toString().indexOf(src);
      const alt = mdAlt(input.value);
      if (now >= 0 && alt) view.dispatch({ changes: { from: now + 2, insert: alt } });
      view.focus();
    });
    // Under the picture itself, so the writer sees what they describe.
    const pic = Array.from(view.dom.querySelectorAll(".cm-img img")).find((i) => i.getAttribute("src") === url)?.parentElement;
    openPop(pic ?? cmHost, formEl, t("admin.editor.upload.alt_label"));
  };

  /** Puts `md` on lines of its own at the end of the line holding `at`. */
  const insertOwnLine = (at: number, md: string) => {
    const line = view.state.doc.lineAt(at);
    const before = line.text.trim() ? "\n\n" : "";
    const next = line.number < view.state.doc.lines ? view.state.doc.line(line.number + 1).text.trim() : "";
    const after = next ? "\n\n" : line.number < view.state.doc.lines ? "" : "\n";
    view.dispatch({
      changes: { from: line.to, insert: before + md + after },
      effects: EditorView.scrollIntoView(line.to + before.length, { y: "center" }),
      userEvent: "input.paste",
    });
  };

  /** One picture: a card with progress where it goes, then its Markdown, then its description. */
  const uploadOne = async (file: File, pos: number): Promise<void> => {
    const bar = h("i", {});
    const label = h("span", {}, t("admin.editor.upload.sending", { name: file.name }));
    const card = h("div", { class: "up", role: "status" }, label, h("div", { class: "bar" }, bar));
    bar.style.transform = "scaleX(0)";
    // The outer box holds the card's space above and below (a widget may not have margins).
    const id = showCard(view, pos, h("div", { class: "cm-upload" }, card));
    const ctl = new AbortController();
    const acts = h("div", { class: "btn-row" }, h("button", { type: "button", class: "btn quiet", onclick: () => ctl.abort() }, t("admin.editor.upload.cancel")));
    card.append(acts);
    const r = await o.api.upload(file, (sent) => (bar.style.transform = `scaleX(${sent})`), ctl.signal);
    if (r.ok) {
      const at = removeCard(view, id) ?? view.state.doc.length;
      insertOwnLine(at, `![](${r.value.url})`);
      // After CodeMirror has scrolled to it and drawn the picture.
      const url = r.value.url;
      requestAnimationFrame(() => requestAnimationFrame(() => altPrompt(url)));
      return;
    }
    // Cancelled by the writer: no message, the text is untouched.
    if (r.error.code === "cancelled") {
      removeCard(view, id);
      view.focus();
      return;
    }
    // Failed: the card says so and offers another try; the text is untouched.
    card.className = "up fail";
    card.setAttribute("role", "alert");
    const outdated = r.error.code === "outdated";
    label.textContent = r.error.code === "network" ? t("admin.editor.upload.offline") : outdated ? t("admin.editor.upload.outdated", { name: file.name }) : (limitText(r.error) ?? t("admin.editor.upload.failed", { name: file.name }));
    const retry = h("button", { type: "button", class: "btn quiet" }, t("admin.editor.upload.retry"));
    const remove = h("button", { type: "button", class: "btn quiet" }, t("admin.editor.upload.remove"));
    card.querySelector(".bar")?.remove();
    acts.replaceChildren(retry, remove);
    remove.onclick = () => (removeCard(view, id), view.focus());
    // After a deploy only a reload loads the picture code again; unsaved text still asks first (sync.ts).
    if (outdated) retry.textContent = t("admin.editor.upload.reload");
    retry.onclick = outdated ? () => location.reload() : () => {
      const at = removeCard(view, id);
      void uploadOne(file, at ?? pos);
    };
  };

  /** Pictures from a paste, a drop or the picker, one after another; anything else is refused. */
  const addPictures = async (files: File[], pos: number): Promise<void> => {
    if (o.offline()) {
      toast(t("admin.editor.upload.offline"), 6000);
      return;
    }
    for (const f of files) {
      if (!f.type.startsWith("image/")) toast(t("admin.editor.upload.not_picture", { name: f.name }), 6000);
      else if (f.size > MAX_PICTURE) toast(t("admin.editor.upload.too_big", { name: f.name }), 6000);
      else await uploadOne(f, pos);
    }
  };

  const fileInput = h("input", { type: "file", accept: "image/*", multiple: true, hidden: true, tabindex: "-1" });
  let pickAt = 0;
  fileInput.addEventListener("change", () => {
    const files = Array.from(fileInput.files ?? []);
    fileInput.value = "";
    if (files.length) void addPictures(files, pickAt);
  });
  /** A library picture, on its own line; with no description the writer is asked, as after an upload. */
  const insertLibrary = (m: MediaItem, at: number) => {
    // A file is a link whose text says what it is and how big: `[Guide (PDF, 2.1 MB)](/media/...)`.
    if (m.kind === "file") {
      const name = mdAlt(m.alt || nameOf(m.src).replace(/\.[^.]*$/, ""));
      insertOwnLine(Math.min(at, view.state.doc.length), `[${name} (${labelOf(m.src)}, ${formatBytes(m.bytes, o.lang)})](${m.src})`);
      return;
    }
    // A picture and a video are written the same way: the reader draws a video for a video item.
    const alt = mdAlt(m.alt);
    insertOwnLine(Math.min(at, view.state.doc.length), `![${alt}](${m.src})`);
    if (!alt) requestAnimationFrame(() => requestAnimationFrame(() => altPrompt(m.src)));
  };
  picker.open = (at) => {
    pickAt = at;
    const c = view.coordsAtPos(at);
    const back = (e: KeyboardEvent) => {
      if (e.key === "Escape") view.focus();
      if (e.key === "Escape" || !openPopEl()) document.removeEventListener("keydown", back, true);
    };
    const content = libraryContent({
      api: o.api,
      canUpload: o.upload,
      onUpload: () => (closePop(false), fileInput.click()),
      onPick: (m) => (closePop(false), view.focus(), insertLibrary(m, at)),
      kinds: "all",
    });
    openPop(cmHost, content, t("admin.editor.pic.title"), c ? { at: new DOMRect(c.left, c.top, 0, c.bottom - c.top) } : {});
    // After the popover's own Escape handler (same phase, registered first): it closes, this returns focus.
    document.addEventListener("keydown", back, true);
  };

  const onPaste = (e: ClipboardEvent, v: EditorView): boolean => {
    const d = e.clipboardData;
    if (!d) return false;
    const sel = v.state.selection.main;
    const files = Array.from(d.files);
    const html = d.getData("text/html");
    const doc = html ? new DOMParser().parseFromString(html, "text/html") : undefined;
    // Word, Excel and other Office apps put a PNG of the selection next to the HTML: when the HTML
    // has text, that is what was copied, so files count only for pictures copied without text.
    if (files.length && !doc?.body.textContent?.trim()) {
      e.preventDefault();
      void addPictures(files, sel.head);
      return true;
    }
    const text = d.getData("text/plain");
    // An address pasted over selected words links them.
    if (!sel.empty && /^(https?:\/\/|mailto:)\S+$/.test(text.trim())) {
      e.preventDefault();
      link(v, sel.from, sel.to, mdUrl(text.trim()), "");
      return true;
    }
    if (!doc || inCode(v.state, sel.head)) return false;
    // Rich text is converted by a small module loaded on the first such paste.
    e.preventDefault();
    const put = (md: string) => {
      const out = md || text;
      // Blocks (several paragraphs, a table, a list, a heading) get lines of their own: glued
      // to the text around the caret they would stop being blocks. One plain run stays inline.
      const r = v.state.selection.main;
      const block = md !== "" && (md.includes("\n") || /^(#{1,6} |[-+] |\d+\. |> |\||```)/.test(md));
      const before = v.state.doc.lineAt(r.from);
      const after = v.state.doc.lineAt(r.to);
      const lead = block && v.state.sliceDoc(before.from, r.from).trim() ? "\n\n" : "";
      const tail = block && v.state.sliceDoc(r.to, after.to).trim() ? "\n\n" : "";
      v.dispatch(v.state.replaceSelection(lead + out + tail), { userEvent: "input.paste", scrollIntoView: true });
    };
    import("./paste-md").then(
      (m) => {
        let md = "";
        try {
          // The parsed copy is only read, never inserted into the page.
          md = m.isRich(html) ? m.htmlToMarkdown(doc.body) : "";
        } catch (err) {
          console.error("admin editor: converting the pasted HTML failed", err);
        }
        put(md);
      },
      (err: unknown) => {
        // Offline before the module was ever loaded: paste the plain text, never nothing.
        console.error("admin editor: loading the paste converter failed", err);
        put("");
      },
    );
    return true;
  };

  const onDrop = (e: DragEvent, v: EditorView): boolean => {
    const files = Array.from(e.dataTransfer?.files ?? []);
    if (!files.length) return false;
    e.preventDefault();
    const at = v.posAtCoords({ x: e.clientX, y: e.clientY }) ?? v.state.selection.main.head;
    void addPictures(files, at);
    return true;
  };

  /* ---------- find and jump ---------- */
  // Find is its own chunk (find.ts), loaded on the first find key.
  const withFind = (v: EditorView, run: (m: typeof import("./find"), v: EditorView) => void) => {
    if (mode === "preview") setMode("write");
    void import("./find").then(
      (m) => run(m, v),
      (e: unknown) => {
        console.error("admin editor: loading find and replace failed", e);
        toast(t("admin.editor.find.failed"), 6000);
      },
    );
  };
  const findIn = (v: EditorView) => withFind(v, (m) => m.openFind(v));
  const jumpTo = (v: EditorView) => {
    if (mode === "preview") setMode("write");
    const c = v.coordsAtPos(v.state.selection.main.head);
    openHeadings(v, cmHost, c ? new DOMRect(c.left, c.top, 0, c.bottom - c.top) : undefined);
  };

  /* ---------- "/" block menu ---------- */
  let slash: { from: number; sel: number; items: Block[] } | undefined;
  const closeSlash = () => {
    if (!slash) return;
    slash = undefined;
    closePop(false);
  };
  const drawSlash = () => {
    if (!slash) return;
    const q = fold(view.state.sliceDoc(slash.from + 1, view.state.selection.main.head));
    slash.items = BLOCKS.filter((b) => !q || fold(`${blockName(b)} ${b.id}`).includes(q));
    if (!slash.items.length) return closeSlash();
    slash.sel = Math.min(slash.sel, slash.items.length - 1);
    const s = slash;
    const list = h(
      "div",
      { role: "listbox", "aria-label": t("admin.editor.blocks") },
      ...s.items.map((b, i) =>
        h(
          "button",
          { class: "menu-item", type: "button", role: "option", "aria-selected": String(i === s.sel), "data-i": i },
          h("span", { class: "ico" }, icon(b.icon)),
          h("span", {}, blockName(b)),
        ),
      ),
    );
    const open = openPopEl();
    if (open?.classList.contains("slash")) open.replaceChildren(list);
    else {
      const c = view.coordsAtPos(s.from);
      const at = c ? new DOMRect(c.left, c.top, 0, c.bottom - c.top) : undefined;
      const el = openPop(cmHost, list, t("admin.editor.blocks"), { ...(at ? { at } : {}), cls: "slash", keepFocus: true });
      el?.addEventListener("mousedown", (e) => e.preventDefault());
      el?.addEventListener("click", (e) => {
        const i = (e.target as Element).closest<HTMLElement>("[data-i]")?.dataset["i"];
        if (i !== undefined && slash) {
          slash.sel = Number(i);
          runSlash();
        }
      });
    }
    openPopEl()?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  };
  const runSlash = () => {
    if (!slash) return;
    const b = slash.items[slash.sel];
    const from = slash.from;
    const to = view.state.selection.main.head;
    closeSlash();
    b?.run(view, from, to);
  };

  /* ---------- the editor ---------- */
  const view: EditorView = createEditor(cmHost, body, {
    // The toolbar floats at the top of the column, or at the bottom on phones.
    margins: () => (phone() ? { bottom: toolsWrap.offsetHeight } : { top: toolsWrap.offsetHeight }),
    lang,
    nonce: o.nonce,
    label: t("admin.editor.body_label"),
    placeholder: t("admin.editor.body_placeholder"),
    missingAlt: t("admin.editor.picture_no_alt"),
    keys: [
      { key: "ArrowDown", run: () => (slash ? ((slash.sel = (slash.sel + 1) % slash.items.length), drawSlash(), true) : false) },
      { key: "ArrowUp", run: () => (slash ? ((slash.sel = (slash.sel - 1 + slash.items.length) % slash.items.length), drawSlash(), true) : false) },
      { key: "Enter", run: () => (slash ? (runSlash(), true) : false) },
      { key: "Tab", run: () => (slash ? (runSlash(), true) : false) },
      {
        key: "Escape",
        run: () => {
          if (slash) return closeSlash(), true;
          if (focusMode) return toggleFocus(), true;
          return false;
        },
      },
    ],
    // Called only after the screen is drawn, so the functions below are all defined by then.
    shortcuts: editorKeys({
      link: (v) => linkPrompt(v),
      save: () => {
        // Mod-s also evens a list's bullets: an edit of its own, so one undo takes it back.
        const tidy = view.composing ? [] : tidyChanges(view.state, typingAt(), true);
        if (tidy.length) view.dispatch({ changes: tidy, userEvent: "input.tidy" });
        void flush();
      },
      publish: () => {
        if (!pubBtn.disabled) pubBtn.click();
      },
      preview: () => setMode(mode === "preview" ? "write" : "preview"),
      find: (v) => findIn(v),
      replace: (v) => withFind(v, (m) => m.openReplace(v)),
      findNext: (v, back) => withFind(v, (m) => m.step(v, back)),
      // The panel exists only once find.ts has loaded, so no chunk is fetched for Escape.
      closeFind: (v) => {
        if (!v.dom.querySelector(".findbar")) return false;
        withFind(v, (m) => m.close(v));
        return true;
      },
      headings: (v) => jumpTo(v),
      focus: () => toggleFocus(),
      sheet: () => openSheet(),
    }),
    update(u: ViewUpdate) {
      // A tidy is part of the save that made it, not an edit that needs another.
      if (u.docChanged && !u.transactions.every((tr) => tr.annotation(tidied))) {
        dirty();
        count();
        const typed = u.transactions.some((tr) => tr.isUserEvent("input"));
        if (typed) typing();
        // "/" typed at the start of a line or after a space opens the block menu.
        const head = u.state.selection.main.head;
        const line = u.state.doc.lineAt(head);
        const m = /(^|\s)\/([^\s/]{0,16})$/.exec(line.text.slice(0, head - line.from));
        if (!slash && m && typed) slash = { from: head - (m[2]?.length ?? 0) - 1, sel: 0, items: [] };
        if (slash) {
          const s = slash;
          if (head <= s.from || u.state.sliceDoc(s.from, s.from + 1) !== "/" || /\s/.test(u.state.sliceDoc(s.from + 1, head))) closeSlash();
          else drawSlash();
        }
      }
      outline?.update(u);
      if (u.selectionSet || u.focusChanged) {
        if (u.transactions.some((tr) => tr.isUserEvent("input.table"))) tabbed = u.state.selection;
        requestAnimationFrame(showBubble);
        if (typewriter && u.selectionSet) typewriterScroll(u.view);
      }
    },
    events: {
      paste: onPaste,
      drop: onDrop,
      blur: () => {
        setTimeout(() => {
          if (!view.hasFocus) hideBubble();
        }, 120);
        return false;
      },
    },
  });
  // Save, publish, preview, jump, focus and the sheet work with focus in the title or the
  // preview too; the text's own keymap handles them inside the text.
  root.addEventListener("keydown", (e) => {
    if (view.contentDOM.contains(e.target as Node) || (e.target as Element).closest?.(".cm-panels")) return;
    if (appKey(view, e)) e.preventDefault();
  });
  // Escape then Tab leaves the text (CodeMirror's tab-focus mode, 2 s). The text is the last stop in the
  // page, so the browser would drop focus on <body>: go to the next control after it, else the page's first.
  let escAt = 0;
  // A plain listener: CodeMirror skips its own handlers for a Tab it lets through.
  view.contentDOM.addEventListener("keydown", tabOut);
  function tabOut(e: KeyboardEvent): void {
    if (e.key === "Escape") escAt = Date.now();
    else if (e.key === "Tab" && !e.shiftKey && Date.now() - escAt <= 2000) {
      const keys = [...document.querySelectorAll<HTMLElement>("a[href], button, input, select, textarea, [tabindex]")].filter(
        (k) => k.tabIndex >= 0 && !(k as HTMLButtonElement).disabled && k.getClientRects().length > 0 && !view.dom.contains(k),
      );
      const next = keys.find((k) => view.contentDOM.compareDocumentPosition(k) & Node.DOCUMENT_POSITION_FOLLOWING) ?? keys[0];
      if (next) {
        e.preventDefault();
        escAt = 0;
        next.focus();
      }
    } else if (!["Shift", "Control", "Alt", "Meta"].includes(e.key)) escAt = 0;
  }
  outline = mountOutline(view, write);
  count();

  /* ---------- title ---------- */
  const fit = () => {
    titleIn.style.height = "auto";
    titleIn.style.height = `${titleIn.scrollHeight}px`;
  };
  titleIn.addEventListener("input", () => {
    fit();
    title = titleIn.value;
    dirty();
    count();
  });
  // Enter moves into the body: a title is one paragraph.
  titleIn.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.isComposing && e.keyCode !== 229) {
      e.preventDefault();
      view.focus();
      view.dispatch({ selection: { anchor: 0 } });
    }
  });
  requestAnimationFrame(fit);

  /* ---------- toolbar ---------- */
  /** Routine notices (a mode turned on or off) are for screen readers only; a toast is for errors. */
  const status = h("span", { class: "sr", role: "status" });
  root.append(status);
  const say = (text: string) => {
    status.textContent = "";
    requestAnimationFrame(() => (status.textContent = text));
  };
  const toggleFocus = () => {
    focusMode = !focusMode;
    root.classList.toggle("focus", focusMode);
    say(focusMode ? t("admin.editor.focus_on") : t("admin.editor.focus_off"));
    view.focus();
  };
  const block = (id: string) => {
    const head = view.state.selection.main.head;
    BLOCKS.find((b) => b.id === id)?.run(view, head, head);
  };
  const headingMenu = (btn: HTMLElement) => {
    const levels: [number, string, string, string][] = [
      [0, "\u00b6", t("admin.editor.heading.paragraph"), "paragraph"],
      [1, "H1", t("admin.editor.heading.h1"), "h1"],
      [2, "H2", t("admin.editor.heading.h2"), "h2"],
      [3, "H3", t("admin.editor.heading.h3"), "h3"],
      [4, "H4", t("admin.editor.heading.h4"), "h4"],
    ];
    const menu = h(
      "div",
      { role: "menu" },
      ...levels.map(([n, mark, label, id]) =>
        h(
          "button",
          { class: "menu-item", type: "button", role: "menuitem", onclick: () => (closePop(false), heading(view, n)) },
          h("span", { class: "ico" }, mark),
          h("span", {}, label),
          kbd(id),
        ),
      ),
    );
    menu.addEventListener("mousedown", (e) => e.preventDefault());
    openPop(btn, menu, toolName("heading"), { below: true, ...dropBubble(btn) });
  };
  const highlightMenu = (btn: HTMLElement) => {
    // The color already on the selection shows as selected; picking it again removes it.
    const current = highlightAt(view);
    const pots = h(
      "div",
      { class: "pots", role: "menu", "aria-label": toolName("highlight") },
      ...HIGHLIGHTS.map((c) => {
        // i18n: admin.editor.color.yellow admin.editor.color.green admin.editor.color.pink
        const name = t(`admin.editor.color.${c}`);
        const pot = h("button", {
          class: "pot",
          type: "button",
          role: "menuitemradio",
          "aria-checked": String(c === current),
          "aria-label": name,
          title: name,
          onclick: () => (closePop(false), highlight(view, c)),
        });
        pot.style.setProperty("--pot-color", `var(--hl-${c})`);
        return pot;
      }),
    );
    pots.addEventListener("mousedown", (e) => e.preventDefault());
    // A pointer leaves focus in the text (keys and menus never take it): it stays there, so no
    // focus ring shows on a pot nobody tabbed to. From the keyboard, focus moves to the pots.
    openPop(btn, pots, toolName("highlight"), { below: true, cls: "pop-pots", keepFocus: view.hasFocus, ...dropBubble(btn) });
  };
  const moreMenu = (btn: HTMLElement) => {
    const hidden = TOOLS.flat().filter((x) => x.id !== "heading" && !toolbar.querySelector<HTMLElement>(`[data-tool="${x.id}"]`)?.offsetParent);
    const toggle = (id: "focus" | "typewriter", on: boolean, ic: IconName, label: string) =>
      h(
        "button",
        { class: "menu-item", type: "button", role: "menuitemcheckbox", "aria-checked": String(on), "data-tool": id },
        icon(ic),
        h("span", {}, label),
        on ? h("span", { class: "k" }, icon("check")) : kbd(id),
      );
    const menu = h(
      "div",
      { role: "menu", "aria-label": t("admin.editor.more_tools") },
      ...hidden.map((x) =>
        h(
          "button",
          { class: "menu-item", type: "button", role: "menuitem", "data-tool": x.id },
          icon(x.icon),
          h("span", {}, toolName(x.id)),
          kbd(x.id),
        ),
      ),
      hidden.length ? h("div", { class: "menu-sep" }) : null,
      toggle("focus", focusMode, "focus", t("admin.editor.focus")),
      toggle("typewriter", typewriter, "type", t("admin.editor.typewriter")),
      h("div", { class: "menu-sep" }),
      h("button", { class: "menu-item", type: "button", role: "menuitem", "data-tool": "sheet" }, icon("keyboard"), h("span", {}, t("admin.editor.keys.title")), kbd("sheet")),
    );
    menu.addEventListener("mousedown", (e) => e.preventDefault());
    menu.addEventListener("click", (e) => {
      const id = (e.target as Element).closest<HTMLElement>("[data-tool]")?.dataset["tool"];
      if (!id) return;
      closePop(false);
      runTool(id, btn);
    });
    openPop(btn, menu, t("admin.editor.more_tools"), { below: !phone(), ...dropBubble(btn) });
  };
  const runTool = (id: string, btn?: HTMLElement) => {
    const actions: Record<string, () => void> = {
      heading: () => btn && headingMenu(btn),
      bold: () => wrap(view, "**"),
      italic: () => wrap(view, "*"),
      strike: () => wrap(view, "~~"),
      highlight: () => (btn ? highlightMenu(btn) : highlight(view, HIGHLIGHTS[0])),
      underline: () => wrap(view, "++"),
      code: () => wrap(view, "`"),
      link: () => linkPrompt(view, btn),
      picture: () => picker.open(view.state.selection.main.head),
      quote: () => linePrefixes(view, "> "),
      list: () => linePrefixes(view, "- "),
      numbered: () => linePrefixes(view, "1. "),
      task: () => linePrefixes(view, "- [ ] "),
      table: () => block("table"),
      math: () => block("math"),
      footnote: () => block("footnote"),
      divider: () => block("divider"),
      undo: () => (undo(view), view.focus()),
      redo: () => (redo(view), view.focus()),
      more: () => btn && moreMenu(btn),
      focus: toggleFocus,
      sheet: openSheet,
      typewriter: () => {
        typewriter = !typewriter;
        say(typewriter ? t("admin.editor.typewriter_on") : t("admin.editor.typewriter_off"));
        view.focus();
      },
    };
    actions[id]?.();
  };
  const toolButton = (x: Tool): HTMLElement => {
    const name = withKey(toolName(x.id), x.id);
    if (x.id === "highlight") {
      return h(
        "button",
        { class: `ib${SHOW_CLASS[x.show]}`, type: "button", "data-tool": x.id, "aria-haspopup": "menu", "aria-expanded": "false", "aria-label": toolName(x.id), title: name },
        icon(x.icon),
      );
    }
    if (x.id === "heading") {
      return h(
        "button",
        { class: "ib tx", type: "button", "data-tool": x.id, "aria-haspopup": "menu", "aria-expanded": "false", "aria-label": toolName(x.id), title: name },
        icon("heading"),
        icon("chev"),
      );
    }
    return h(
      "button",
      { class: `ib${SHOW_CLASS[x.show]}`, type: "button", "data-tool": x.id, "aria-label": toolName(x.id), title: name },
      icon(x.icon),
    );
  };
  const groups: Child[] = [];
  TOOLS.forEach((g, i) => {
    if (i) groups.push(h("span", { class: "sep", "aria-hidden": "true" }));
    groups.push(...g.map(toolButton));
  });
  groups.push(
    h("span", { class: "sep", "aria-hidden": "true" }),
    h(
      "button",
      { class: "ib", type: "button", "data-tool": "more", "aria-haspopup": "menu", "aria-expanded": "false", "aria-label": t("admin.editor.more_tools"), title: t("admin.editor.more_tools") },
      icon("more"),
    ),
  );
  for (const g of groups) if (g instanceof Node) toolbar.append(g);
  roving(toolbar);
  // Keep the text selection when a tool is pressed.
  toolbar.addEventListener("mousedown", (e) => {
    if ((e.target as Element).closest(".ib")) e.preventDefault();
  });
  toolbar.addEventListener("click", (e) => {
    const b = (e.target as Element).closest<HTMLElement>("[data-tool]");
    if (b?.dataset["tool"]) runTool(b.dataset["tool"], b);
  });

  // Phones: the toolbar rides just above the on-screen keyboard.
  const vv = window.visualViewport;
  const keyboard = () => {
    if (vv) root.style.setProperty("--kb", `${Math.max(0, innerHeight - vv.height - vv.offsetTop)}px`);
  };
  vv?.addEventListener("resize", keyboard);
  vv?.addEventListener("scroll", keyboard);
  const relayout = () => drawModes();
  addEventListener("resize", relayout);
  // The keys typed within the debounce are saved now when the page may go: the tab hidden or
  // closed, or the session expired (main.ts waits for this before it leaves for sign-in).
  const flush = (): Promise<unknown> => {
    clearTimeout(saveTimer);
    if (unsaved) flushed = saveNow();
    return flushed.then(() => st.q);
  };
  /**
   * The page is hidden or going away: it may not live to finish an IndexedDB request, so the
   * unsaved keys go to this page's own copy at once (putNow), then the usual save runs. Once the
   * text is in the draft the copy goes; otherwise (paused, or storage refused) it stays as the
   * text's only home and is offered when the post is next opened.
   */
  const leaving = () => {
    if (!unsaved) return void flush();
    const d = snapshot();
    const to = ownNext();
    if (putNow(to.key, { ...d, rev: to.rev })) own = to;
    const paused = st.paused;
    clearTimeout(saveTimer);
    const job = saveNow();
    flushed = job;
    void job.then((r) => !paused && r === "saved" && dropOwn());
  };
  const onHide = () => {
    if (document.visibilityState === "hidden") leaving();
  };
  const onPageHide = () => leaving();
  session.flush = flush;
  addEventListener("pagehide", onPageHide);
  document.addEventListener("visibilitychange", onHide);
  // Leaving the screen (a route change replaces the root) drops the listeners with it.
  new MutationObserver((_, obs) => {
    if (!root.isConnected) {
      // Redrawn or left within the debounce: the last keys are saved now, under the current key.
      clearTimeout(saveTimer);
      if (unsaved) flushed = saveNow();
      if (session.flush === flush) session.flush = undefined;
      removeEventListener("pagehide", onPageHide);
      document.removeEventListener("visibilitychange", onHide);
      removeEventListener("resize", relayout);
      vv?.removeEventListener("resize", keyboard);
      vv?.removeEventListener("scroll", keyboard);
      hideBubble();
      closeSlash();
      outline?.destroy();
      obs.disconnect();
    }
  }).observe(o.root, { childList: true });

  drawModes();
  if (serverMoved && post) pendingServer = post;
  const first = offers.shift();
  if (first) otherTab(first);
  else if (pendingServer) serverChoice(pendingServer);
  /** A sync is started or loading. */
  let syncing = false;
  /**
   * Bumped by every `begin` and `end`: a sync chunk that arrives late starts a sync only if its
   * `begin` is still the current one, so begin, end, begin while loading never runs two.
   */
  let syncGen = 0;
  const end = () => {
    syncing = false;
    syncGen++;
    sync?.stop();
    sync = undefined;
  };
  // Drafts also go to the server (sync.ts); published and scheduled posts stay here until Update.
  const begin = () => {
    if (syncing) return;
    syncing = true;
    const gen = ++syncGen;
    void import("./sync").then(
      (m) => {
        if (gen !== syncGen || !root.isConnected) return;
        sync = m.startSync({
          api: o.api,
          user: o.user,
          st,
          id: pub.id,
          draft: pub.status === "draft",
          offline: o.offline,
          alive: () => root.isConnected,
          text,
          say: (s) => setSaved(s),
          choose: serverChoice,
          live,
          made: (p) => {
            created(pub, p);
            learn(p);
            ui.draw?.();
          },
          saved: learn,
          note,
        });
      },
      (e: unknown) => console.error("admin editor: loading the server sync failed; drafts stay on this device", e),
    );
  };
  /** The status line follows the text: "Saved" only while the server holds exactly what is here. */
  const line = () => {
    setSaved(sameText(text(), st.server) ? t("admin.editor.saved") : here(), true);
  };
  /** `pub.status` changed: the chip, the button and draft saving follow it. */
  const restatus = () => {
    const s = trashed ? "trashed" : pub.status;
    chip.className = `st ${s}`;
    chip.textContent = statusName(s);
    stLabel.textContent = statusName(s);
    pubBtn.textContent = pubLabel(pub);
    // Only a draft autosaves; a live post's edits reach the server only by Update (publish.ts).
    if (pub.status !== "draft" || trashed) end();
    else begin();
    trashSlot.replaceChildren(
      ...(trashed
        ? [
            h(
              "div",
              { class: "banner choice", role: "status" },
              icon("alert"),
              h("div", { class: "grow" }, t("admin.editor.pub.trashed_banner")),
              h("button", { type: "button", class: "btn", "data-act": "restore", onclick: () => loadPublish((m) => void m.restore(host)) }, t("admin.editor.pub.restore")),
            ),
          ]
        : []),
    );
    pubState();
  };
  /** The server copy's status moved on elsewhere (sync.ts learn, or a publish step's stale read). */
  function live(p: Post): void {
    learnNames(p);
    trashed = p.status === "trashed";
    if (!trashed) fromPost(pub, p);
    restatus();
    line();
    ui.draw?.();
  }
  // A trashed post never autosaves: the server refuses edits until it is restored.
  if (trashed) restatus();
  else if (pub.status === "draft") begin();
  const applied = () => {
    restatus();
    line();
  };
  const host: PubHost = {
    api: o.api,
    root,
    body: edBody,
    pub,
    st,
    get lang() {
      return lang;
    },
    follow,
    multi: () => multi,
    site: o.site,
    post,
    ui,
    text,
    fields: () => fields,
    setFields: (f) => {
      // Kept like a keystroke: in the local draft first, then autosave (a draft) or Update (live).
      fields = { ...fields, ...f };
      dirty();
    },
    autoExcerpt: () => autoExcerpt,
    canUpload: o.upload,
    sync: () => sync,
    offline: o.offline,
    busy: (on) => {
      working = on;
      pubState();
    },
    applied,
    relabel: () => {
      pubBtn.textContent = pubLabel(pub);
    },
    live,
    trashed: () => trashed,
    choose: serverChoice,
    saved: learn,
    tagNames,
  };
  const loadPublish = (f: (m: typeof import("./publish")) => void) =>
    void import("./publish").then(f, (e: unknown) => {
      console.error("admin editor: loading the publish flow failed", e);
      toast(t("admin.editor.pub.failed"), 6000);
    });
  pubBtn.addEventListener("click", () => loadPublish((m) => m.publishClick(host, pubBtn)));
  gear.addEventListener("click", () => loadPublish((m) => m.togglePanel(host)));
  pubState();
  // Taken over from the frame: its scroll, and the caret where the writer clicked in it; only if
  // the frame showed the text the editor now holds (CodeMirror's own doc: it turns \r\n into \n),
  // otherwise its offsets point at other words.
  const from = left?.shown && left.shown.title === titleIn.value && left.shown.body === view.state.doc.toString() ? left : undefined;
  if (from?.scroll) write.scrollTop = from.scroll;
  if (from?.title) titleIn.focus({ preventScroll: true });
  else if (from?.caret !== undefined) {
    view.focus();
    view.dispatch({ selection: { anchor: Math.min(from.caret, view.state.doc.length) } });
  } else if (!body && !title) titleIn.focus();
  else if (!phone()) {
    view.focus();
    view.dispatch({ selection: { anchor: 0 } });
  }
}
