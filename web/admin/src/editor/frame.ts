/**
 * The editor drawn read-only while CodeMirror loads (docs/ARCHITECTURE.md, Admin and editor):
 * the same top bar, toolbar, title and the first screen of the body, in CodeMirror's boxes, so
 * the text paints right after the post arrives and the editor then replaces it in place.
 * Its own small chunk: it imports nothing from the editor, which would put its code in a chunk
 * shared with the editor and cost the frame a second round trip. So the toolbar and the word
 * count below repeat index.ts and commands.ts; the box test (tools/worker-test/editor-frame)
 * compares the two.
 *
 * It draws what the editor will open: the unsynced local draft (IndexedDB) when there is one,
 * else the server copy. When the draft cannot be read in time it does not know which, so it
 * draws the title only: old text shown for a second and then swapped looks like lost work.
 * For the same reason the editor takes the frame's scroll and click only when the text it
 * opens equals the text the frame showed (index.ts `mountEditor`).
 */

import type { Post } from "../api/model.gen";
import { type Child, h } from "../dom";
import { postOnce } from "../early";
import { type IconName, icon } from "../icons";
import { loadArea, num, t } from "../i18n";
import { HREF } from "../router";
import { chunkFailed, failed } from "../ui";
import type { EditorOptions } from "./index";


/** What main.ts hands the editor's load: the editor's options but the post, and the screen's hooks. */
export interface Ctx extends Omit<EditorOptions, "post" | "start"> {
  /** The post to open; undefined for a new one. */
  id: number | undefined;
  /** Still the screen on show (false once the writer went elsewhere). */
  live(): boolean;
  /** Draws `el` in the admin shell (a post that cannot be read, an editor that cannot load). */
  fail(el: HTMLElement): void;
  retry(): void;
}

/**
 * Opens the editor (docs/ARCHITECTURE.md, Admin and editor): reads the post (the answer main.ts
 * asked for), paints the frame, then loads CodeMirror, which replaces it. The editor chunk starts
 * only after the frame's first paint: started with it, its 116 KB compete with the text (or a new
 * post's placeholder) for the network and the paint (Lighthouse kept them on the LCP path, on a
 * post and on a new one alike).
 */
export async function openEditor(c: Ctx): Promise<void> {
  // Asked first and in parallel with the post and the font: it adds no time.
  const local = readLocal(c.user, c.id);
  let post: Post | undefined;
  if (c.id !== undefined) {
    const r = await postOnce(c.api, c.id);
    if (!c.live()) return;
    if (!r.ok) return c.fail(failed(r.error, c.retry));
    post = r.value;
  }
  // The column is 64ch of the writing face (--read), so a frame drawn while that face is still
  // loading takes the fallback's width and jumps when it lands (font-display: optional swaps it in
  // within 100 ms of first use). A new post paints before the face on a slow line: wait for it,
  // a second at most. Already in (a post, usually): no wait.
  // The first family only: load() of the whole list rejects at once when any face in it fails,
  // and Inter-fallback (local Arial or Liberation Sans) fails where neither is installed (some Linux).
  const face = getComputedStyle(document.documentElement).getPropertyValue("--read").split(",")[0];
  await Promise.race([document.fonts?.load(`1em ${face}`).catch(() => undefined), new Promise((r) => setTimeout(r, 1000))]);
  if (!c.live()) return;
  // A new post is written in the site's main language, which may not be the admin's.
  const lang = post ? c.lang : ((await c.site)?.lang ?? c.lang);
  const frame = drawFrame(c.root, post, lang, await local);
  // On the first screen of a load nobody has touched yet: once the browser reports the frame's
  // largest paint (two animation frames ran a few ms before Chrome's paint time, which put the chunk
  // on the LCP path in Lighthouse's estimate; a hidden tab paints nothing, so a timer starts it there).
  // Anywhere else two animation frames: Chrome stops reporting largest paints at the first click or
  // key, so after an in-app open the observer would only ever meet the timer, a read-only second.
  await new Promise<void>((go) => {
    const frames = (): unknown => requestAnimationFrame(() => requestAnimationFrame(() => go()));
    if (navigator.userActivation?.hasBeenActive || typeof PerformanceObserver === "undefined" || !PerformanceObserver.supportedEntryTypes?.includes("largest-contentful-paint")) return void frames();
    setTimeout(go, 1000);
    const seen = new PerformanceObserver((list) => {
      if (!list.getEntries().some((e) => c.root.contains((e as LargestContentfulPaint).element))) return;
      seen.disconnect();
      setTimeout(go);
    });
    seen.observe({ type: "largest-contentful-paint", buffered: true });
  });
  try {
    const [{ mountEditor }] = await Promise.all([import("./index"), loadArea("editor"), loadArea("tags")]);
    if (!c.live()) return;
    await mountEditor({ ...c, post, lang, start: frame.start });
  } catch (e) {
    if (!c.live()) return;
    const el = chunkFailed("editor", e, c.retry, c.offline);
    // The frame stays, read-only, with Try again above its title.
    if (c.root.querySelector("[data-frame]")) frame.failed(el);
    else c.fail(el);
  }
}

/** The draft the editor opens instead of the server copy; "unknown": the read failed or was too slow. */
export type Local = { title: string; body: string } | "unknown" | undefined;

// drafts.ts DB, VERSION, STORE, draftKey and isDraft, repeated: that module is the editor's (see
// above). tools/admin-test/editor-frame.test.mjs runs both isDrafts on the same cases.
const DRAFT_WAIT = 300;

/** drafts.ts `isDraft`: a record the editor would not read as a draft is not drawn as one. */
export function isDraft(v: unknown): v is { title: string; body: string } {
  const d = v as { title?: unknown; body?: unknown; base?: unknown; version?: unknown; rev?: unknown; savedAt?: unknown; meta?: unknown } | null;
  return (
    typeof d?.title === "string" &&
    typeof d.body === "string" &&
    (d.base === null || typeof d.base === "number") &&
    (d.version === undefined || typeof d.version === "number") &&
    typeof d.rev === "number" &&
    typeof d.savedAt === "number" &&
    (d.meta === undefined || (typeof d.meta === "object" && d.meta !== null))
  );
}

/**
 * The local draft of the post being opened (`id`) or of the new post named by `?draft=`. Never
 * creates or upgrades the database: one that would be upgraded holds no draft. No IndexedDB at
 * all holds none either, nor one the browser refuses to open (private mode): the editor's
 * `loadDraft` reads none then too. A failure after the open, or no answer in time, is unknown.
 */
function readLocal(user: number, id: number | undefined): Promise<Local> {
  const newId = new URLSearchParams(location.search).get("draft") ?? "";
  if (id === undefined && !/^[a-z0-9]{12,32}$/.test(newId)) return Promise.resolve(undefined);
  if (typeof indexedDB === "undefined") return Promise.resolve(undefined);
  const key = id === undefined ? `${user}:new-${newId}` : `${user}:post-${id}`;
  return new Promise((resolve) => {
    let done = false;
    let db: IDBDatabase | undefined;
    const end = (v: Local) => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      resolve(v);
    };
    const bad = (e: unknown) => {
      console.error(`admin editor frame: reading the local draft ${key} failed; drawing without body text`, e);
      end("unknown");
    };
    const refused = (e: unknown) => {
      console.error(`admin editor frame: opening the local drafts failed; drawing the server copy as the editor will`, e);
      end(undefined);
    };
    const timer = setTimeout(() => bad(new Error(`no answer within ${DRAFT_WAIT} ms`)), DRAFT_WAIT);
    try {
      let created = false;
      const req = indexedDB.open("plumblog-admin", 2);
      req.onupgradeneeded = () => {
        created = true;
        req.transaction?.abort();
      };
      req.onerror = () => (created ? end(undefined) : refused(req.error));
      req.onsuccess = () => {
        db = req.result;
        if (done) return db.close();
        try {
          const get = db.transaction("drafts").objectStore("drafts").get(key);
          get.onerror = () => bad(get.error);
          get.onsuccess = () => {
            const v: unknown = get.result;
            db?.close();
            if (v === undefined) return end(undefined);
            // Not a draft to the editor, so none (drafts.ts loadDraft).
            end(isDraft(v) ? { title: v.title, body: v.body } : undefined);
          };
        } catch (e) {
          db.close();
          bad(e);
        }
      };
    } catch (e) {
      refused(e);
    }
  });
}

/** Where the writer left the frame: index.ts `mountEditor` carries it over. */
export interface FrameStart {
  /** The title and body the frame showed; absent when it showed no body. The rest counts only for the same text. */
  shown?: { title: string; body: string };
  scroll: number;
  /** The body offset the writer clicked, if they did. */
  caret?: number;
  /** The writer clicked the title. */
  title?: boolean;
}

export interface Frame {
  start(): FrameStart;
  /** The editor did not load: the frame stays read-only and `el` (Try again) shows above the title. */
  failed(el: HTMLElement): void;
}

/** About one tall screen of text: the rest arrives with CodeMirror. */
const MAX_CHARS = 4000;
const MAX_LINES = 120;

// index.ts TOOLS: [icon, where it shows] per group; "" every width, "w" wide only, "m" from 760 px, "-" in "More" only.
const TOOLS: [IconName, string][][] = [
  [["heading", "h"]],
  [["bold", ""], ["italic", ""], ["highlight", "m"], ["underline", "-"], ["strike", "-"], ["code", "m"]],
  [["link", ""], ["quote", "m"], ["image", ""]],
  [["ul", "w"], ["ol", "m"], ["task", "m"]],
  [["table", "w"], ["math", "-"], ["footnote", "-"], ["hr", "-"]],
  [["undo", "w"], ["redo", "w"]],
];
const SHOW: Record<string, string> = { "": "", w: " wide-only", m: " wide-only mid", "-": " menu-only" };

/**
 * words.ts `countText`, repeated: the frame imports nothing from the editor (a shared module would be a
 * chunk outside the shell). tools/admin-test/word-count.test.mjs runs both on the same cases.
 */
export const countText = (text: string): { words: number; minutes: number } => {
  const plain = text.replace(/!\[[^\]]*\]\([^)]*\)|\]\([^)]*\)|==\{[a-zA-Z]{1,16}\}|[#>*_`~|[\]^:$=+-]+/g, " ").replace(/[\u3001-\u3004\u3008-\u303F\u30FB\u2026\uFF01-\uFF0F\uFF1A-\uFF20\uFF3B-\uFF40\uFF5B-\uFF65\uFFE0-\uFFEF]/g, "");
  const cjk = /[\u3005-\u3007\u3040-\u3098\u309B-\u30FA\u30FC-\u30FF\u3400-\u4DBF\u4E00-\u9FFF\uF900-\uFAFF\uFF66-\uFF9F]|[\u{20000}-\u{2FFFF}]/gu;
  const han = plain.match(cjk)?.length ?? 0;
  const spaced = plain.replace(cjk, " ").split(/\s+/).filter(Boolean).length;
  return { words: spaced + han, minutes: spaced + han ? Math.max(1, Math.ceil((spaced * 500 + han * 230) / 115000)) : 0 };
};

/** cm.ts `decorate`, line by line: the classes that change a line's box (headings, quotes, code, math). */
function lineClasses(lines: string[]): string[] {
  const out: string[] = [];
  let fence = false;
  let math = false;
  let quote = "";
  lines.forEach((l, i) => {
    const c: string[] = [];
    const trimmed = l.trim();
    if (fence || /^ {0,3}(```|~~~)/.test(l)) {
      const closing = fence && /^ {0,3}(```|~~~)\s*$/.test(l);
      c.push(fence ? (closing ? "cm-code cm-code-last" : "cm-code") : "cm-code cm-code-first");
      fence = fence ? !closing : true;
    } else {
      const hd = /^ {0,3}(#{1,6})\s/.exec(l);
      if (hd) c.push(`cm-h${Math.min(3, hd[1]?.length ?? 1)}`);
      else if (/^ {0,3}>/.test(l)) {
        if (!quote) quote = /^>\s*\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\]/i.test(l) ? "cm-callout" : "cm-quote";
        c.push(quote);
      } else if (/^ {0,3}([-*_])( *\1){2,}\s*$/.test(l) && !lines[i - 1]?.trim()) c.push("cm-hr");
      if (!/^ {0,3}>/.test(l)) quote = "";
      if (trimmed === "$$" || math) c.push("cm-math");
      if (trimmed === "$$") math = !math;
      if (/^\[\^[^\]]+\]:/.test(l)) c.push("cm-fn");
    }
    out.push(c.join(" "));
  });
  return out;
}

/** cm.ts `Picture`: a picture alone on its line shows as the picture and its caption. */
function picture(line: string, missingAlt: string): HTMLElement | undefined {
  const m = /^!\[([^\]]*)\]\(([^)\s]*)(?:\s+"[^"]*")?\)$/.exec(line.trim());
  if (!m) return undefined;
  const [, alt = "", src = ""] = m;
  const box = h("div", { class: "cm-img" });
  if (src.startsWith("/")) box.append(h("img", { src, alt, loading: "lazy" }));
  box.append(h("div", { class: alt ? "cm-cap" : "cm-cap miss" }, alt || missingAlt));
  return box;
}

/** A button drawn as index.ts draws it, for its box only: it sits in an `inert` box (no focus, no click, not in the accessibility tree). */
const still = (cls: string, ...kids: Child[]): HTMLElement => h("button", { type: "button", class: cls }, ...kids);

/** Draws the frame into `root` (replacing what is there) for `post` (undefined: a new post) or its local draft. */
export function drawFrame(root: HTMLElement, post: Post | undefined, uiLang: string, local?: Local): Frame {
  const lang = post?.lang ?? uiLang;
  const unknown = local === "unknown";
  const title = typeof local === "object" ? local.title : unknown ? "" : (post?.title ?? "");
  // CodeMirror's line breaks (\r\n and \r become \n): offsets here are offsets in its document.
  const body = (typeof local === "object" ? local.body : unknown ? "" : (post?.markdown ?? "")).replace(/\r\n?/g, "\n");
  const width = document.documentElement.clientWidth;
  const phone = width < 600;
  const status = post?.status ?? "draft";
  // i18n: admin.status.draft admin.status.scheduled admin.status.published admin.status.trashed
  const statusName = t(`admin.status.${status}`);
  const { words, minutes } = countText(`${title} ${body}`);
  const wcText = words ? t("admin.editor.words", { count: words, minutes: num(minutes) }) : t("admin.editor.words_none");
  const pubText = status === "scheduled" ? t("admin.editor.pub.schedule") : status === "published" ? t("admin.editor.pub.update") : t("admin.editor.pub.publish");

  const modes: [IconName, string][] = [["pen", t("admin.editor.mode.write")], ...(width >= 900 ? [["split", t("admin.editor.mode.split")] as [IconName, string]] : []), ["eye", t("admin.editor.mode.preview")]];
  const pubBtn = h("button", { type: "button", class: "btn primary" }, pubText);
  pubBtn.disabled = !title.trim() && !body;

  const tools: Child[] = [];
  TOOLS.forEach((g, i) => {
    if (i) tools.push(h("span", { class: "sep", "aria-hidden": "true" }));
    for (const [ic, show] of g) tools.push(show === "h" ? still("ib tx", icon("heading"), icon("chev")) : still(`ib${SHOW[show] ?? ""}`, icon(ic)));
  });
  tools.push(h("span", { class: "sep", "aria-hidden": "true" }), still("ib", icon("more")));
  const toolbar = h("div", { class: "tools", "aria-busy": "true" }, ...tools, h("span", { class: "tools-load" }, t("admin.editor.loading")));
  // What a screen reader hears: a live region outside the inert, busy toolbar, in the page before
  // its text is set (a region inserted with its text is often not announced).
  const say = h("span", { class: "sr", role: "status" });

  // Text, not a read-only textarea: that one still takes focus, a caret and a selection.
  // Named like the editor's title field, and read-only.
  const titleIn = h("div", { class: "title-in fr-title", lang, role: "textbox", "aria-readonly": "true", "aria-label": t("admin.editor.title_label"), "data-placeholder": unknown ? "" : t("admin.editor.title_placeholder") }, title);

  // The body: CodeMirror's line boxes (.cm-line, styled by editor.css) in a box like .cm-content.
  const content = h("div", { class: "fr-content", lang });
  const lineEls: HTMLElement[] = [];
  const starts: number[] = [];
  if (!body) {
    content.append(h("div", { class: "cm-line" }, unknown ? null : h("span", { class: "cm-placeholder", "aria-hidden": "true" }, t("admin.editor.body_placeholder")), h("br", {})));
  } else {
    const all = body.split("\n");
    const classes = lineClasses(all);
    let at = 0;
    let chars = 0;
    for (const [i, text] of all.entries()) {
      if (chars >= MAX_CHARS || i >= MAX_LINES) break;
      // A picture line other than the first (where CodeMirror puts the caret, so its source shows).
      const pic = i > 0 && !classes[i] ? picture(text, t("admin.editor.picture_no_alt")) : undefined;
      const el = pic ?? h("div", { class: classes[i] ? `cm-line ${classes[i]}` : "cm-line" }, text || h("br", {}));
      lineEls.push(el);
      starts.push(at);
      content.append(el);
      at += text.length + 1;
      chars += text.length + 1;
    }
  }

  const slot = h("div", {});
  const trashed = status === "trashed";
  const write = h(
    "div",
    { class: "pane ed-write" },
    h("div", { class: "tools-wrap", inert: "" }, toolbar),
    trashed
      ? h("div", { class: "banner choice", role: "status", inert: "" }, icon("alert"), h("div", { class: "grow" }, t("admin.editor.pub.trashed_banner")), still("btn", t("admin.editor.pub.restore")))
      : h("div", {}),
    slot,
    h(
      "div",
      { class: "col" },
      titleIn,
      h("div", {}),
      h("div", { lang }, h("div", { class: "fr" }, content)),
      h("div", { class: "phone-status" }, h("span", {}, statusName, " \u00b7 ", h("span", {})), h("span", { class: "goal" }, h("span", { class: "num" }, wcText))),
    ),
  );
  // Inert while the editor loads, as the rest of the bar; live again when it failed to load.
  const back = h("a", { class: "ib flush-start", href: HREF.posts, "aria-label": t("admin.editor.back"), title: t("admin.editor.back"), inert: "" }, icon("back"));
  const ed = h(
    "div",
    { class: width >= 1200 ? "ed wide" : "ed", "data-mode": "write", "data-frame": "" },
    h(
      "header",
      { class: "head ed-top" },
      back,
      h("div", { class: "crumb" }, h("span", {}, t("admin.nav.posts")), h("span", { class: `st ${status}` }, statusName), h("span", { class: "goal" }, h("span", { class: "wc" }, wcText))),
      h(
        "div",
        { class: "ed-mid", inert: "" },
        h("div", { class: "seg", role: "group", "aria-label": t("admin.editor.modes") }, ...modes.map(([ic, name], i) => h("button", { type: "button", "aria-pressed": String(i === 0) }, phone ? icon(ic) : null, h("span", { class: "lbl" }, name)))),
      ),
      h("div", { class: "ed-actions", inert: "" }, h("span", { class: "saved" }), h("button", { type: "button", class: "ib", "aria-pressed": "false", "aria-label": t("admin.editor.pub.settings") }, icon("panel")), pubBtn),
    ),
    h("div", { class: "ed-body" }, write, h("div", { class: "pane ed-preview" })),
    say,
  );
  root.replaceChildren(ed);
  setTimeout(() => (say.textContent = t("admin.editor.loading")));

  // Keys do nothing here (nothing in the frame is editable or focusable), so nothing typed
  // before the editor is ready can be lost or saved. A click is remembered: the editor puts its
  // caret there. A click, not a pointerdown: a finger scrolling the text is not a tap.
  let caret: number | undefined;
  let onTitle = false;
  titleIn.addEventListener("click", () => {
    onTitle = true;
    caret = undefined;
  });
  content.addEventListener("click", (e) => {
    onTitle = false;
    caret = offsetAt(e.clientX, e.clientY, lineEls, starts) ?? caret;
  });
  return {
    start: () => ({ ...(unknown ? {} : { shown: { title, body } }), scroll: write.scrollTop, ...(caret !== undefined ? { caret } : {}), ...(onTitle ? { title: true } : {}) }),
    failed: (el) => {
      toolbar.removeAttribute("aria-busy");
      toolbar.querySelector(".tools-load")?.remove();
      say.remove();
      back.inert = false;
      slot.replaceChildren(el);
    },
  };
}

/** The body offset under a point: the clicked line's start plus the offset within its text. */
function offsetAt(x: number, y: number, lines: HTMLElement[], starts: number[]): number | undefined {
  let node: Node | undefined;
  let off = 0;
  const pos = document.caretPositionFromPoint?.(x, y);
  if (pos) [node, off] = [pos.offsetNode, pos.offset];
  else {
    const r = document.caretRangeFromPoint?.(x, y);
    if (r) [node, off] = [r.startContainer, r.startOffset];
  }
  if (!node) return undefined;
  const el = node instanceof Element ? node : node.parentElement;
  const i = lines.findIndex((l) => l === el || l.contains(el));
  if (i < 0) return undefined;
  const line = lines[i];
  // A text node is the line's own text; anything else (an empty line, a picture) is its start.
  return (starts[i] ?? 0) + (node.nodeType === Node.TEXT_NODE && node.parentElement === line ? off : 0);
}
