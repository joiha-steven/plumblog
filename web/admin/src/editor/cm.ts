/**
 * CodeMirror set up for writing: Markdown marks stay visible but dimmed (fainter off the caret's
 * lines), and the text takes
 * the style it will have when published (headings, quotes, code, callouts, pictures).
 */

import { history, indentWithTab, standardKeymap } from "@codemirror/commands";
import { HighlightStyle, ensureSyntaxTree, syntaxHighlighting, syntaxTree, LanguageSupport } from "@codemirror/language";
import { insertNewlineContinueMarkup, markdownLanguage } from "@codemirror/lang-markdown";
import { EditorState, type Extension, Prec, RangeSetBuilder, StateEffect, StateField, type Transaction } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, type KeyBinding, ViewPlugin, type ViewUpdate, WidgetType, keymap, placeholder } from "@codemirror/view";
import { tags } from "@lezer/highlight";
import { Album, type AlbumNote, type LinePic, albumNote, albumRuns } from "./album-view";
import { HIGHLIGHTS, RINGS, autoPair, backspace, typeInput } from "./commands";

// Only the Markdown language, not `markdown()`: that one also loads HTML, CSS and JS parsers
// for embedded code, which the bundle budget cannot carry and posts cannot contain.
const language = new LanguageSupport(markdownLanguage);

const style = HighlightStyle.define([
  { tag: tags.processingInstruction, class: "cm-mk" },
  { tag: tags.contentSeparator, class: "cm-mk" },
  { tag: tags.emphasis, class: "cm-em" },
  { tag: tags.strong, class: "cm-strong" },
  { tag: tags.strikethrough, class: "cm-strike" },
  { tag: tags.link, class: "cm-link" },
  { tag: tags.url, class: "cm-url" },
  { tag: tags.monospace, class: "cm-ic" },
]);

/** A picture written alone on its line shows under it, with its description as caption. */
class Picture extends WidgetType {
  constructor(
    readonly src: string,
    readonly alt: string,
    readonly current: boolean,
    readonly missingAlt: string,
  ) {
    super();
  }
  override eq(o: Picture): boolean {
    return o.src === this.src && o.alt === this.alt && o.current === this.current;
  }
  override toDOM(): HTMLElement {
    const box = document.createElement("div");
    box.className = this.current ? "cm-img cm-cur" : "cm-img";
    // The CSP allows pictures from this site (and this browser's own, just uploaded in the
    // mock) only; others keep just their caption here.
    if (this.src.startsWith("/") || this.src.startsWith("blob:")) {
      const img = document.createElement("img");
      img.src = this.src;
      img.alt = this.alt;
      img.loading = "lazy";
      box.append(img);
    }
    const cap = document.createElement("div");
    cap.className = this.alt ? "cm-cap" : "cm-cap miss";
    cap.textContent = this.alt || this.missingAlt;
    box.append(cap);
    return box;
  }
  override ignoreEvent(): boolean {
    return false;
  }
}

/** The paragraph holding the cursor (blank-line delimited), lit in focus mode. */
function paragraph(state: EditorState): [number, number] {
  const doc = state.doc;
  const n = doc.lineAt(state.selection.main.head).number;
  if (!doc.line(n).text.trim()) return [n, n];
  let a = n;
  let z = n;
  while (a > 1 && doc.line(a - 1).text.trim()) a--;
  while (z < doc.lines && doc.line(z + 1).text.trim()) z++;
  return [a, z];
}

/** Words the decorations draw: a picture's missing description, an album's count of them. */
interface Labels {
  missingAlt: string;
  albumNote: AlbumNote;
}

/** Pictures alone on their lines: an album (album-view.ts) for 2+ that make a paragraph, else
 * each under its line. With the caret on one, its source shows and the picture or album under it. */
function pictureWidgets(state: EditorState, pics: Map<number, LinePic>, paragraphs: [number, number][], labels: Labels, add: (n: number, c: string) => void): { widgets: [number, number, Decoration][]; collapsed: Set<number> } {
  const [curFrom, curTo] = paragraph(state);
  const caretLine = state.doc.lineAt(state.selection.main.head).number;
  const widgets: [number, number, Decoration][] = [];
  const collapsed = new Set<number>();
  const show = (a: number, z: number, widget: WidgetType) => {
    if (caretLine >= a && caretLine <= z) {
      for (let n = a; n <= z; n++) add(n, "cm-imgsrc");
      const end = state.doc.line(z).to;
      widgets.push([end, end, Decoration.widget({ widget, block: true, side: 1 })]);
    } else {
      // Elsewhere only the pictures and their caption show, as in the published post.
      widgets.push([state.doc.line(a).from, state.doc.line(z).to, Decoration.replace({ widget, block: true })]);
      for (let n = a; n <= z; n++) collapsed.add(n);
    }
  };
  const lit = (a: number, z: number) => z >= curFrom && a <= curTo;
  for (const [a, z] of albumRuns(paragraphs, pics)) {
    const list: LinePic[] = [];
    for (let n = a; n <= z; n++) {
      const p = pics.get(n);
      if (p) list.push(p);
      pics.delete(n);
    }
    show(a, z, new Album(list, lit(a, z), labels.albumNote));
  }
  for (const [n, p] of pics) show(n, n, new Picture(p.src, p.alt, lit(n, n), labels.missingAlt));
  return { widgets, collapsed };
}

function decorate(state: EditorState, labels: Labels): DecorationSet {
  const [curFrom, curTo] = paragraph(state);
  const tree = ensureSyntaxTree(state, state.doc.length, 50) ?? syntaxTree(state);
  const lines = new Map<number, string[]>();
  const pics = new Map<number, LinePic>();
  const paragraphs: [number, number][] = [];
  const add = (n: number, c: string) => lines.set(n, [...(lines.get(n) ?? []), c]);
  tree.iterate({
    enter(node) {
      const l1 = state.doc.lineAt(node.from).number;
      const l2 = state.doc.lineAt(node.to).number;
      const h = /^ATXHeading([1-6])$/.exec(node.name);
      if (h) add(l1, `cm-h${Math.min(4, Number(h[1]))}`);
      else if (node.name === "Blockquote") {
        const callout = /^>\s*\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\]/i.test(state.doc.line(l1).text);
        for (let i = l1; i <= l2; i++) add(i, callout ? "cm-callout" : "cm-quote");
      } else if (node.name === "FencedCode") {
        for (let i = l1; i <= l2; i++) add(i, i === l1 ? "cm-code cm-code-first" : i === l2 ? "cm-code cm-code-last" : "cm-code");
        return false;
      } else if (node.name === "Table") {
        // The code font, so columns padded by table.ts line up.
        for (let i = l1; i <= l2; i++) add(i, "cm-table");
      } else if (node.name === "HorizontalRule") add(l1, "cm-hr");
      else if (node.name === "Paragraph") paragraphs.push([l1, l2]);
      else if (node.name === "Image") {
        const text = state.doc.sliceString(node.from, node.to);
        const m = /^!\[([^\]]*)\]\(([^)\s]*)(?:\s+"[^"]*")?\)$/.exec(text);
        const line = state.doc.lineAt(node.to);
        if (m && line.text.trim() === text) pics.set(line.number, { src: m[2] ?? "", alt: m[1] ?? "" });
      }
      return undefined;
    },
  });
  // [from, to, decoration]: a point for a widget under a line, a range for collapsed lines.
  const { widgets, collapsed } = pictureWidgets(state, pics, paragraphs, labels, add);
  // Display math blocks: `$$` lines and what is between them.
  let inMath = false;
  for (let i = 1; i <= state.doc.lines; i++) {
    const text = state.doc.line(i).text;
    const fence = text.trim() === "$$";
    if (fence || inMath) add(i, "cm-math");
    if (fence) inMath = !inMath;
    if (/^\[\^[^\]]+\]:/.test(text)) add(i, "cm-fn");
    if (i >= curFrom && i <= curTo) add(i, "cm-cur");
  }
  // The lines the caret or a selection is on show their marks; elsewhere marks fade (color only,
  // editor.css). From the selection, not focus: switching windows keeps the lines as they were.
  for (const r of state.selection.ranges) {
    for (let i = state.doc.lineAt(r.from).number, z = state.doc.lineAt(r.to).number; i <= z; i++) add(i, "cm-lit");
  }
  const all: [number, number, Decoration, number][] = [];
  for (const [n, c] of lines) {
    const l = state.doc.line(n);
    if (!collapsed.has(n)) all.push([l.from, l.from, Decoration.line({ class: c.join(" ") }), 0]);
  }
  for (const [from, to, d] of widgets) all.push([from, to, d, 1]);
  all.sort((a, b) => a[0] - b[0] || a[3] - b[3]);
  const b = new RangeSetBuilder<Decoration>();
  for (const [from, to, d] of all) b.add(from, to, d);
  return b.finish();
}

function decorations(labels: Labels): Extension {
  return StateField.define<DecorationSet>({
    create: (s) => decorate(s, labels),
    update(v, tr: Transaction) {
      return tr.docChanged || tr.selection || syntaxTree(tr.startState) !== syntaxTree(tr.state) ? decorate(tr.state, labels) : v;
    },
    provide: (f) => EditorView.decorations.from(f),
  });
}

/** A picture being uploaded: a card under the line it was pasted or dropped on, moving with the
 * text, until the upload ends. The card's element comes from the editor screen, which updates it. */
class Card extends WidgetType {
  constructor(
    readonly id: number,
    readonly dom: HTMLElement,
  ) {
    super();
  }
  override eq(o: Card): boolean {
    return o.id === this.id;
  }
  override toDOM(): HTMLElement {
    return this.dom;
  }
  // Its buttons are the card's own; CodeMirror leaves their clicks alone.
  override ignoreEvent(): boolean {
    return true;
  }
}

const addCard = StateEffect.define<{ id: number; pos: number; dom: HTMLElement }>({
  map: (v, ch) => ({ ...v, pos: ch.mapPos(v.pos) }),
});
const dropCard = StateEffect.define<number>();
let cards = 0;

const cardField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(set, tr) {
    let next = set.map(tr.changes);
    for (const e of tr.effects) {
      if (e.is(addCard)) {
        const at = tr.state.doc.lineAt(e.value.pos).to;
        const widget = new Card(e.value.id, e.value.dom);
        next = next.update({ add: [Decoration.widget({ widget, block: true, side: 1, card: e.value.id }).range(at)] });
      } else if (e.is(dropCard)) next = next.update({ filter: (_a, _b, d) => d.spec.card !== e.value });
    }
    return next;
  },
  provide: (f) => EditorView.decorations.from(f),
});

/** Shows `dom` as a card under the line holding `pos`; returns its id. */
export function showCard(view: EditorView, pos: number, dom: HTMLElement): number {
  const id = ++cards;
  view.dispatch({ effects: addCard.of({ id, pos, dom }) });
  return id;
}

/** Removes a card; returns where it stood (the end of its line), or undefined if it is gone. */
export function removeCard(view: EditorView, id: number): number | undefined {
  let at: number | undefined;
  view.state.field(cardField).between(0, view.state.doc.length, (from, _to, d) => {
    if (d.spec.card === id) at = from;
  });
  view.dispatch({ effects: dropCard.of(id) });
  return at;
}

/** Puts `md` on lines of its own at the end of the line holding `at`, never glued to text. */
export function insertOwnLine(view: EditorView, at: number, md: string): void {
  const line = view.state.doc.lineAt(at);
  // On the blank line under a paragraph, one more break keeps the picture out of that paragraph.
  const above = line.number > 1 && view.state.doc.line(line.number - 1).text.trim() !== "";
  const before = line.text.trim() ? "\n\n" : above ? "\n" : "";
  const next = line.number < view.state.doc.lines ? view.state.doc.line(line.number + 1).text.trim() : "";
  // The line break that ends `line` follows the insert: one more makes the blank line before text.
  const after = next ? "\n" : line.number < view.state.doc.lines ? "" : "\n";
  view.dispatch({
    changes: { from: line.to, insert: before + md + after },
    effects: EditorView.scrollIntoView(line.to + before.length, { y: "center" }),
    userEvent: "input.paste",
  });
}

/** Whether `pos` is inside code, where pasted text must stay as it is. */
export function inCode(state: EditorState, pos: number): boolean {
  type Node = ReturnType<ReturnType<typeof syntaxTree>["resolveInner"]>;
  for (let n: Node | null = syntaxTree(state).resolveInner(pos, -1); n; n = n.parent) {
    if (n.name === "FencedCode" || n.name === "CodeBlock" || n.name === "InlineCode") return true;
  }
  return false;
}

/** Footnote references `[^1]` look like the superscript they become. */
const footnoteRefs = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;
    constructor(v: EditorView) {
      this.decorations = this.build(v);
    }
    update(u: ViewUpdate) {
      if (u.docChanged || u.viewportChanged) this.decorations = this.build(u.view);
    }
    build(v: EditorView): DecorationSet {
      const b = new RangeSetBuilder<Decoration>();
      for (const { from, to } of v.visibleRanges) {
        const text = v.state.doc.sliceString(from, to);
        for (const m of text.matchAll(/\[\^[^\]]+\](?!:)/g)) {
          b.add(from + (m.index ?? 0), from + (m.index ?? 0) + m[0].length, Decoration.mark({ class: "cm-fnref" }));
        }
      }
      return b.finish();
    }
  },
  { decorations: (p) => p.decorations },
);

// `==text==`, `=={green}text==` and `++text++` on one line, roughly the renderer's pairing
// rules (crates/markdown/src/marks.rs): no letter or digit outside, no space inside the ends.
// The preview shows the exact result.
export const INLINE_MARK =
  /(?<![\p{L}\p{N}\p{M}=\\])(==(?:\{([a-zA-Z]{1,16})\})?)(?=[^\s=])(.*?[^\s\\])==(?![\p{L}\p{N}\p{M}=])|(?<![\p{L}\p{N}\p{M}+\\])\+\+(?=[^\s+])(.*?[^\s\\])\+\+(?![\p{L}\p{N}\p{M}+])|(?<![\p{L}\p{N}\p{M}@\\])(@@(?:\{([a-zA-Z]{1,16})\})?)(?=[^\s@])(.*?[^\s\\])@@(?![\p{L}\p{N}\p{M}@])/gu;
const dim = Decoration.mark({ class: "cm-mk" });
const underline = Decoration.mark({ class: "cm-ul" });
const markers = Object.fromEntries(HIGHLIGHTS.map((c) => [c, Decoration.mark({ class: `cm-hl cm-hl-${c}` })]));

const rings = Object.fromEntries(RINGS.map((c) => [c, Decoration.mark({ class: `cm-ring cm-ring-${c}` })]));

/** Highlights, underlines and rings show as they will read: marks dimmed, the text on its marker. */
const inlineMarks = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;
    constructor(v: EditorView) {
      this.decorations = this.build(v);
    }
    update(u: ViewUpdate) {
      if (u.docChanged || u.viewportChanged) this.decorations = this.build(u.view);
    }
    build(v: EditorView): DecorationSet {
      const b = new RangeSetBuilder<Decoration>();
      const { doc } = v.state;
      let done = 0;
      for (const { from, to } of v.visibleRanges) {
        for (let pos = from; pos <= to; ) {
          const line = doc.lineAt(pos);
          pos = line.to + 1;
          if (line.number <= done) continue;
          done = line.number;
          for (const m of line.text.matchAll(INLINE_MARK)) {
            const at = line.from + (m.index ?? 0);
            if (inCode(v.state, at + 1)) continue;
            const end = at + m[0].length;
            const ringed = m[5] !== undefined;
            const [open, color, body] = m[1] ? [m[1], m[2], m[3] ?? ""] : ringed ? [m[5] ?? "", m[6], m[7] ?? ""] : ["++", undefined, m[4] ?? ""];
            const name = color?.toLowerCase() ?? "";
            const deco = ringed ? (rings[name] ?? rings[RINGS[0]]) : m[1] ? (markers[name] ?? markers[HIGHLIGHTS[0]]) : underline;
            if (!deco) continue;
            b.add(at, at + open.length, dim);
            b.add(at + open.length, at + open.length + body.length, deco);
            b.add(end - 2, end, dim);
          }
        }
      }
      return b.finish();
    }
  },
  { decorations: (p) => p.decorations },
);

const HANG_STEPS = 96; // 1/16 em each (under a pixel off at 23 px), up to 6 em; editor.css has one rule per step
const hangCache = new Map<string, number>();
let ruler: CanvasRenderingContext2D | null | undefined;

/**
 * The prefix's width in sixteenths of an em, in `font` with `spacing` px between letters (canvas
 * leaves letter-spacing out); cached by both and the prefix, so a font change measures again.
 */
function hangSteps(prefix: string, font: string, px: number, spacing: number): number {
  const key = `${font}\n${spacing}\n${prefix}`;
  let n = hangCache.get(key);
  if (n === undefined) {
    if (ruler === undefined) ruler = document.createElement("canvas").getContext("2d");
    if (!ruler) return 0;
    ruler.font = font;
    n = Math.min(HANG_STEPS, Math.round(((ruler.measureText(prefix).width + spacing * [...prefix].length) / px) * 16));
    hangCache.set(key, n);
  }
  return n;
}

/** Nodes whose lines keep their own layout inside a list or quote. */
const OWN_LAYOUT = /^(FencedCode|CodeBlock|Table|HTMLBlock)$/;

/**
 * Wrapped list and quote lines hang under their text, not under the mark (most visible on a
 * phone). A class per width step, not an inline style, which the admin's CSP refuses.
 */
const hanging = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;
    font = "";
    px = 16;
    spacing = 0;
    stale = false;
    /** A web font that arrives after the first measure (Inter over its fallback): measure again. */
    fonts = () => {
      hangCache.clear();
      this.stale = true;
      this.view.dispatch({});
    };
    constructor(readonly view: EditorView) {
      this.measure(view);
      this.decorations = this.build(view);
      document.fonts?.addEventListener("loadingdone", this.fonts);
    }
    destroy() {
      document.fonts?.removeEventListener("loadingdone", this.fonts);
    }
    measure(v: EditorView): boolean {
      const cs = getComputedStyle(v.contentDOM);
      // The weight too: the writing column's --read-weight differs by theme (380 in dark).
      const font = `${cs.fontStyle} ${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`;
      const spacing = parseFloat(cs.letterSpacing) || 0;
      if (font === this.font && spacing === this.spacing) return false;
      [this.font, this.px, this.spacing] = [font, parseFloat(cs.fontSize) || 16, spacing];
      return true;
    }
    update(u: ViewUpdate) {
      const fontChanged = u.geometryChanged && this.measure(u.view);
      if (this.stale || fontChanged || u.docChanged || u.viewportChanged || syntaxTree(u.startState) !== syntaxTree(u.state)) {
        this.stale = false;
        this.decorations = this.build(u.view);
      }
    }
    build(v: EditorView): DecorationSet {
      const { state } = v;
      // Where each line's marks end: a list mark, quote marks, a task box. Only the tree's marks
      // count, so "1999." continuing a paragraph (it cannot start a list there) gets no hang.
      const ends = new Map<number, number>();
      const own = new Set<number>();
      for (const { from, to } of v.visibleRanges) {
        syntaxTree(state).iterate({
          from,
          to,
          enter: (node) => {
            if (OWN_LAYOUT.test(node.name)) {
              for (let i = state.doc.lineAt(node.from).number, z = state.doc.lineAt(node.to).number; i <= z; i++) own.add(i);
              return false;
            }
            if (node.name === "ListMark" || node.name === "QuoteMark" || node.name === "TaskMarker") {
              const n = state.doc.lineAt(node.from).number;
              ends.set(n, Math.max(ends.get(n) ?? 0, node.to));
            }
            return undefined;
          },
        });
      }
      const b = new RangeSetBuilder<Decoration>();
      for (const n of [...ends.keys()].sort((x, y) => x - y)) {
        if (own.has(n)) continue;
        const line = state.doc.line(n);
        const end = (ends.get(n) ?? line.from) - line.from;
        const prefix = line.text.slice(0, end) + (/^[ \x09]*/.exec(line.text.slice(end))?.[0] ?? "");
        // A tab in the prefix: Chrome sets tab stops from the content box, which the hang moves, so the
        // text could only land within half a tab of the wrapped lines. Those lines wrap as before.
        const steps = prefix.length < line.text.length && !prefix.includes("\x09") ? hangSteps(prefix, this.font, this.px, this.spacing) : 0;
        if (steps) b.add(line.from, line.from, Decoration.line({ class: `cm-hang cm-hang-${steps}` }));
      }
      return b.finish();
    }
  },
  { decorations: (p) => p.decorations },
);

export interface Hooks {
  lang: string;
  nonce: string;
  label: string;
  placeholder: string;
  missingAlt: string;
  /** Under an album: how many of its pictures have no description yet (default: album-view.ts). */
  albumNote?: AlbumNote;
  /** Checked first: the "/" menu's arrows, Enter and Escape. */
  keys: KeyBinding[];
  /** The shortcuts (keys.ts editorKeys). */
  shortcuts: KeyBinding[];
  update: (u: ViewUpdate) => void;
  events: Parameters<typeof EditorView.domEventHandlers>[0];
  /** Room the floating toolbar takes at the top or bottom, kept clear when scrolling to the caret. */
  margins: () => { top?: number; bottom?: number };
}

export function createEditor(parent: HTMLElement, doc: string, hooks: Hooks): EditorView {
  const state = EditorState.create({
    doc,
    extensions: [
      // CodeMirror puts its base theme in a <style> element; the admin's CSP admits it only
      // with the nonce the Worker sent for this page.
      EditorView.cspNonce.of(hooks.nonce),
      history(),
      language,
      syntaxHighlighting(style),
      decorations({ missingAlt: hooks.missingAlt, albumNote: hooks.albumNote ?? albumNote }),
      cardField,
      footnoteRefs,
      inlineMarks,
      hanging,
      EditorView.lineWrapping,
      placeholder(hooks.placeholder),
      EditorView.contentAttributes.of({
        "aria-label": hooks.label,
        spellcheck: "true",
        autocorrect: "on",
        autocapitalize: "sentences",
        lang: hooks.lang,
      }),
      // Never during IME composition: Telex and VNI build each letter there, and a mark typed
      // mid-word must reach the input method untouched. Wraps a selection, closes a pair, or steps
      // over a close it added (commands.ts typeInput).
      autoPair,
      EditorView.inputHandler.of((v, from, to, text) => {
        if (v.composing) return false;
        const spec = typeInput(v.state, from, to, text);
        if (spec) v.dispatch(spec);
        return !!spec;
      }),
      Prec.highest(keymap.of(hooks.keys)),
      keymap.of([
        // Every shortcut (keys.ts), before the standard keys so Tab in a list nests the item.
        ...hooks.shortcuts,
        // Enter continues a list or quote; Backspace on an empty pair takes both halves, and at the
        // start of a list item or quote removes its mark.
        { key: "Enter", run: insertNewlineContinueMarkup },
        { key: "Backspace", run: backspace },
        // The standard keys, not defaultKeymap: its code-editor extras (toggle comments, bracket
        // selection) cost bundle size and mean nothing in prose. Moving and copying lines, undo and
        // redo are in keys.ts (historyKeymap would add selection undo on Mod-u and Alt-u, unshown).
        ...standardKeymap,
        indentWithTab,
      ]),
      EditorView.scrollMargins.of(() => hooks.margins()),
      EditorView.updateListener.of(hooks.update),
      EditorView.domEventHandlers(hooks.events),
    ],
  });
  return new EditorView({ state, parent });
}
