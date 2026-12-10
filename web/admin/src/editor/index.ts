/**
 * The writing screen (docs/ARCHITECTURE.md, Admin and editor): title and Markdown body with
 * live styling, Write / Split / Preview, a toolbar that steps back while you type, a
 * selection bubble, the "/" block menu, focus mode, typewriter scrolling, a word count and
 * drafts saved in this browser, then on the server (sync.ts). Loaded as its own chunk, only
 * on the editor route.
 */

import type { ViewUpdate } from "@codemirror/view";
import type { EditorView } from "@codemirror/view";
import { type Api, session } from "../api/client";
import type { Post } from "../api/model.gen";
import { h } from "../dom";
import { type IconName, icon } from "../icons";
import { t } from "../i18n";
import type { SiteInfo } from "../langs";
import { pending as newLang } from "./new-lang";
import type { Ctx, FrameStart } from "./frame";
import { HREF, editHref, go } from "../router";
import { toast } from "../ui";
import { createEditor } from "./cm";
import { appKey, editorKeys } from "./keys";
import { openSheet } from "./sheet";
import { openHeadings } from "./jump";
import { type Outline, mountOutline } from "./outline";
import { draftKey, followMoved, holdOpen, sweepMoved, loadDraft, loadSides, dropDraft } from "./drafts";
import { draftFields, draftText, startState } from "./start";
import { tidyChanges } from "./tidy";
import { type Fields, type Text, sameText } from "./meta";
import { activeZone, atMs, loadSiteZone, localValue } from "../zone-clock";
import { created, fromPost, label as pubLabel, newPub } from "./pub";
import type { PubHost, PubUi } from "./publish";
import type { Sync } from "./sync";
import { wordCount } from "./goal";
import { createPreview } from "./preview";
import { postOnce } from "../early";
import { chunkFailed, failed } from "../ui";
import { createAutosave, lastSave, tidied } from "./autosave";
import { createBubble } from "./bubble";
import { type GoalPop, openGoal } from "./goal-pop";
import { createPictures } from "./pictures";
import { createSlash } from "./slash";
import { type Flags, createTools } from "./tools";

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

const modeName = (m: Mode): string =>
  // i18n: admin.editor.mode.write admin.editor.mode.split admin.editor.mode.preview
  t(`admin.editor.mode.${m}`);

const statusName = (s: Post["status"]): string =>
  // i18n: admin.status.draft admin.status.scheduled admin.status.published admin.status.trashed
  t(`admin.status.${s}`);

/** A name for this tab's side copy of a draft (drafts.ts sideKey). */
const newTab = (): string => crypto.randomUUID().replaceAll("-", "").slice(0, 16);

/** The editor without its frame (main.ts: the frame chunk failed or did not come): frame.ts `openEditor` less the frame. */
export async function openDirect(c: Ctx): Promise<void> {
  let post: Post | undefined;
  if (c.id !== undefined) {
    const r = await postOnce(c.api, c.id);
    if (!c.live()) return;
    if (!r.ok) return c.fail(failed(r.error, c.retry));
    post = r.value;
  }
  // A dynamic import, not a static one: type.ts then stays in its own chunk, which main.ts asks for at boot (a static import here made it a chunk shared with the editor, one more round trip before its sheet, #229).
  await import("./type").then((m) => m.editorTypeReady(c.live));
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
  await lastSave.done;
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
  const title = start?.title ?? post?.title ?? "";
  const body = start?.body ?? post?.markdown ?? "";

  let mode: Mode = "write";
  const flags: Flags = { focus: false, typewriter: false };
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
  // The Worker renders the draft with the site's theme into a sandboxed frame (preview.ts).
  // The unsaved text is posted, so the preview never waits for a save.
  const pv = createPreview({
    user: o.user,
    url: () => o.api.previewUrl,
    offline: () => o.offline(),
    fallbackFocus: () => modes.querySelector<HTMLElement>('[aria-pressed="true"]'),
    fields: () => ({
      title: titleIn.value,
      body: view.state.doc.toString(),
      lang,
      id: pub.id === undefined ? "" : String(pub.id),
      excerpt: fields.excerpt,
      tags: fields.tags.join(","),
      series_id: fields.series_id === null ? "" : String(fields.series_id),
      cover_media_id: fields.cover_media_id === null ? "" : String(fields.cover_media_id),
    }),
  });
  const previewPane = pv.pane;
  const preview = pv.request;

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
    const split = canSplit();
    if (mode === "split" && !split) mode = "write";
    root.dataset["mode"] = mode;
    root.classList.toggle("wide", wide());
    outline?.place();
    const opts: [Mode, IconName][] = [["write", "pen"], ...(split ? ([["split", "split"]] as [Mode, IconName][]) : []), ["preview", "eye"]];
    // A key is named by its label, which a phone hides from sight only (never display: none), as the frame's keys are. Keys are drawn again only when the set changes (the split key at 900 px); a resize or rotation just shows the icon or the text in CSS.
    const key = ([m, ic]: [Mode, IconName]) => h("button", { type: "button", onclick: () => setMode(m) }, icon(ic, "mi"), h("span", { class: "lbl" }, modeName(m)));
    const redraw = modes.children.length !== opts.length;
    const had = redraw && modes.contains(document.activeElement); // rebuilt keys: focus goes to the pressed one, never the page
    if (redraw) modes.replaceChildren(...opts.map(key));
    opts.forEach(([m], i) => modes.children[i]?.setAttribute("aria-pressed", String(m === mode)));
    if (had) modes.querySelector<HTMLElement>('[aria-pressed="true"]')?.focus();
  };
  const setMode = (m: Mode) => {
    mode = m;
    drawModes();
    if (m !== "write") preview();
  };

  /* ---------- saving (autosave.ts) ---------- */
  /** The post is in the trash (opened so, or trashed elsewhere): nothing is sent until Restore. */
  let trashed = post?.status === "trashed";
  const auto = createAutosave({
    st,
    tab,
    offers,
    root,
    titleIn,
    choiceSlot,
    saved: [saved, saved2],
    pub,
    view: () => view,
    get fields() {
      return fields;
    },
    set fields(f) {
      fields = f;
    },
    get trashed() {
      return trashed;
    },
    get mode() {
      return mode;
    },
    sync: () => sync,
    preview,
    redrawPanel: () => ui.draw?.(),
    fit: () => fit(),
    count: () => count(),
    pubState: () => pubState(),
    learnNames,
  });
  const { setSaved, here, dirty, typingAt, flush, leaving, serverChoice } = auto;
  setSaved(fromLocal || (post && pub.status === "draft") ? here() : "", true);

  const text = (): Text => [titleIn.value, view.state.doc.toString(), fields];
  const count = () => {
    const all = `${titleIn.value} ${view.state.doc.toString()}`;
    wc.show(all, fields.word_goal);
    wc2.show(all, fields.word_goal);
    pubState();
  };
  /** The word goal popover, from the word count: saved with the post like a field (meta.ts). */
  const goalPop: GoalPop = {
    current: () => fields.word_goal,
    change: (goal) => {
      fields = { ...fields, word_goal: goal };
      dirty();
    },
    count: () => count(),
  };
  wc.el.addEventListener("click", () => openGoal(wc.el, goalPop));
  wc2.el.addEventListener("click", () => openGoal(wc2.el, goalPop));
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

  /* ---------- selection bubble and link (bubble.ts) ---------- */
  const bubble = createBubble({ view: () => view, host: cmHost, body: edBody, run: (id, btn) => tools.runTool(id, btn) });
  const linkPrompt = bubble.linkPrompt;

  /* ---------- pasting and pictures (pictures.ts) ---------- */
  const { onPaste, onDrop } = createPictures({ view: () => view, host: cmHost, api: o.api, upload: o.upload, lang: o.lang, offline: () => o.offline() });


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

  /* ---------- "/" block menu (slash.ts) ---------- */
  const slash = createSlash(() => view, cmHost);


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
      { key: "ArrowDown", run: () => slash.move(1) },
      { key: "ArrowUp", run: () => slash.move(-1) },
      { key: "Enter", run: () => slash.run() },
      { key: "Tab", run: () => slash.run() },
      {
        key: "Escape",
        run: () => {
          if (slash.active()) return slash.close(), true;
          if (flags.focus) return toggleFocus(), true;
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
        slash.update(u, typed);
      }
      outline?.update(u);
      if (u.selectionSet || u.focusChanged) {
        if (u.transactions.some((tr) => tr.isUserEvent("input.table"))) bubble.tabbed = u.state.selection;
        requestAnimationFrame(bubble.show);
        if (flags.typewriter && u.selectionSet) typewriterScroll(u.view);
      }
    },
    events: {
      paste: onPaste,
      drop: onDrop,
      blur: () => {
        setTimeout(() => {
          if (!view.hasFocus) bubble.hide();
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

  /* ---------- toolbar (tools.ts) ---------- */
  const tools = createTools({ view: () => view, root, toolbar, flags, phone, linkPrompt, dropBubble: bubble.drop });
  const toggleFocus = tools.toggleFocus;


  // Phones: the toolbar rides just above the on-screen keyboard.
  const vv = window.visualViewport;
  const keyboard = () => {
    if (vv) root.style.setProperty("--kb", `${Math.max(0, innerHeight - vv.height - vv.offsetTop)}px`);
  };
  vv?.addEventListener("resize", keyboard);
  vv?.addEventListener("scroll", keyboard);
  const relayout = () => drawModes();
  addEventListener("resize", relayout);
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
      auto.close();
      if (session.flush === flush) session.flush = undefined;
      removeEventListener("pagehide", onPageHide);
      document.removeEventListener("visibilitychange", onHide);
      removeEventListener("resize", relayout);
      vv?.removeEventListener("resize", keyboard);
      vv?.removeEventListener("scroll", keyboard);
      bubble.hide();
      slash.close();
      outline?.destroy();
      pv.dispose();
      obs.disconnect();
    }
  }).observe(o.root, { childList: true });

  drawModes();
  auto.firstChoice(serverMoved ? post : undefined);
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
  } else if (!body && !titleIn.value) titleIn.focus();
  else if (!phone()) {
    view.focus();
    view.dispatch({ selection: { anchor: 0 } });
  }
}
