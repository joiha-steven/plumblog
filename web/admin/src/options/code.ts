/**
 * The control for a plugin option with a `format` (CSS or HTML code): a real textarea whose text is
 * transparent, over an aria-hidden <pre> that shows the same text coloured. The textarea stays the
 * control, so undo, paste, selection and screen readers are the browser's own. form.ts imports this
 * only when a declaration has a format, so no other screen loads it.
 *
 * The token rules are the spring theme's (themes/spring/assets/highlight.js: css, html, js), copied
 * because no theme code runs in the admin and the theme ships that file as is, with no build step to
 * share a module (docs/ARCHITECTURE.md, Plugins and options). tools/admin-test/code-highlight.test.mjs
 * fails when the two color any sample differently, so they move together. Keep their speed rule:
 * every pattern is linear, an opener also ends at the end of the line or text.
 */

import { h } from "../dom";
import { t } from "../i18n";
import type { Make } from "./form";

type Rule = [string, RegExp];

const kw = (words: string): RegExp => new RegExp("\\b(?:" + words.replace(/ /g, "|") + ")\\b");
const q = (c: string): string => c + "(?:\\\\[\\s\\S]|[^" + c + "\\\\\\n])*(?:" + c + "|(?=\\n)|$)";
const str = new RegExp(q('"') + "|" + q("'"));
const num = /\b(?:0x[\da-f_]+|0b[01_]+|0o[0-7_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:e[+-]?\d+)?)[a-z\d]*\b/i;
const block = /\/\*[\s\S]*?(?:\*\/|$)/;

const CSS: Rule[] = [
  ["comment", block],
  ["string", str],
  ["keyword", /@[\w-]+|!important/],
  ["property", /--[\w-]+|(?=[\w-])(?<![\w-])(?<=[{;]\s*)[\w-]+(?=\s*:)/],
  ["number", /#[\da-f]{3,8}\b|-?\b\d*\.?\d+(?:%|[a-z]+)?/i],
  ["function", /(?<![\w-])[\w-]+(?=\()/],
  ["type", /[.#][\w-]+|::?[\w-]+/],
  ["tag", /\b[a-z][\w-]*\b/],
  ["operator", /[>+~*=]/],
  ["punct", /[{}()[\];,:]/],
];
const HTML: Rule[] = [
  ["comment", /<!--[\s\S]*?(?:-->|$)/],
  ["keyword", /<![a-z][^>\n]*>?/i],
  ["tag", /<\/?[\w:-]+|\/?>/],
  ["attr", /(?<![\w:@.-])[\w:@.-]+(?=\s*=)/],
  ["string", str],
  ["constant", /&#?\w+;/],
  ["operator", /=/],
];
const JS: Rule[] = [
  ["comment", new RegExp("//.*|" + block.source)],
  // `${...}` may hold backticks; it is consumed whole (no nested braces).
  ["string", /`(?:\\[\s\S]|\$\{[^}]*(?:\}|$)|\$(?!\{)|[^`\\$])*(?:`|$)/],
  // Regex literal: a class `[...]` is consumed whole and the other branch never takes `[`.
  ["string", /\/(?![*/])(?:\\.|\[(?:\\.|[^\]\\\n])*\]|[^/\\\n[])+\/[dgimsuyv]*(?=\s*[.,;)\]}]|\s*$)/m],
  ["string", str],
  ["constant", kw("true false null undefined nil None True False NaN Infinity")],
  ["keyword", kw("async await break case catch class const continue debugger default delete do else export extends finally for from function get if import in instanceof let new of return set static super switch this throw try typeof var void while with yield as type interface enum implements namespace declare readonly private protected public keyof satisfies")],
  ["number", num],
  ["function", /\b[a-z_$][\w$]*(?=\s*\()/i],
  ["type", /\b[A-Z][\w$]*\b/],
  ["operator", /[-+*/%=<>!&|^~?]+/],
  ["punct", /[{}()[\];,.:@]/],
];

type Matcher = [string, (text: string, i: number) => number];
const sticky = (rules: Rule[]): Matcher[] =>
  rules.map(([cls, p]) => {
    const re = new RegExp(p.source, p.flags.replace(/[gy]/g, "") + "y");
    return [cls, (text, i) => ((re.lastIndex = i), re.exec(text)?.[0].length ?? 0)];
  });
const LANGS = { css: sticky(CSS), html: sticky(HTML), js: sticky(JS) };
// Plain text: a word, a run of spaces, or one other character; newlines stand alone.
const skip = /[\p{L}\p{N}_$]+|[^\S\n]+|[\s\S]/uy;
const esc = (s: string): string => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

/** `text[from, to)` as [class, text] pieces ("" for plain text), by the rules of `lang`. */
type Piece = [string, string];
function paint(text: string, from: number, to: number, lang: keyof typeof LANGS, out: Piece[]): void {
  const rules = LANGS[lang];
  const part = text.slice(0, to);
  let i = from;
  let plain = from;
  while (i < to) {
    let cls = "";
    let len = 0;
    for (const [c, match] of rules) {
      len = match(part, i);
      if (len) {
        cls = c;
        break;
      }
    }
    if (!len) {
      skip.lastIndex = i;
      i += skip.exec(part)?.[0].length ?? 1;
      continue;
    }
    if (plain < i) out.push(["", part.slice(plain, i)]);
    out.push([cls, part.slice(i, i + len)]);
    i += len;
    plain = i;
  }
  if (plain < to) out.push(["", part.slice(plain, to)]);
}

/** The pieces of `text`: CSS as CSS; HTML with each <style> and <script> body as CSS and JS. */
function pieces(text: string, format: "css" | "html"): Piece[] {
  const out: Piece[] = [];
  if (format === "css") {
    paint(text, 0, text.length, "css", out);
    return out;
  }
  const open = /<(style|script)\b[^>]*>/gi;
  const lower = text.toLowerCase();
  let at = 0;
  for (let m = open.exec(text); m; m = open.exec(text)) {
    const name = (m[1] ?? "").toLowerCase();
    const body = m.index + m[0].length;
    const close = lower.indexOf(`</${name}`, body);
    const end = close < 0 ? text.length : close;
    paint(text, at, body, "html", out);
    paint(text, body, end, name === "style" ? "css" : "js", out);
    at = end;
    open.lastIndex = end;
  }
  paint(text, at, text.length, "html", out);
  return out;
}

/**
 * `text` coloured, as HTML for blocks of whole lines. Repainting only the blocks that changed keeps
 * a keystroke in 64K of code cheap: laying out every span again took ~40 ms. A block ends after a
 * line whose content picks it (or at 96 lines), not every N lines, so a new line moves no boundary
 * but its own. Each block ends with its newline, so stacking them wraps exactly like the text.
 */
export function highlight(text: string, format: "css" | "html"): string[] {
  const out: string[] = [];
  let html = "";
  let lines = 0;
  let line = 0; // a cheap hash of the current line
  for (const [cls, piece] of pieces(text, format)) {
    let from = 0;
    for (let nl = piece.indexOf("\n"); nl >= 0; nl = piece.indexOf("\n", nl + 1)) {
      for (let k = from; k < nl; k++) line = (line * 31 + piece.charCodeAt(k)) | 0;
      html += wrap(cls, piece.slice(from, nl + 1));
      from = nl + 1;
      lines++;
      if ((lines >= 12 && (line & 15) === 0) || lines >= 96) {
        out.push(html);
        html = "";
        lines = 0;
      }
      line = 0;
    }
    for (let k = from; k < piece.length; k++) line = (line * 31 + piece.charCodeAt(k)) | 0;
    if (from < piece.length) html += wrap(cls, piece.slice(from));
  }
  // A last empty line needs a character, or it has no height and the textarea's is taller.
  if (html === "" || text.endsWith("\n")) html += " ";
  out.push(html);
  return out;
}

// Only escaped text and fixed class names ever reach innerHTML: the value is never markup here.
const wrap = (cls: string, part: string): string => (cls ? `<span class="tok-${cls}">${esc(part)}</span>` : esc(part));

export const codeArea: Make = (d, id, def, changed) => {
  const format = d.format === "css" ? "css" : "html";
  const hintId = `${id}-keys`;
  const el = h("textarea", {
    class: "textarea code-in",
    id,
    rows: 12,
    maxlength: d.max_len,
    placeholder: def === "" ? null : String(def),
    spellcheck: "false",
    autocapitalize: "off",
    autocomplete: "off",
    wrap: "soft",
  });
  const shown = h("code", {});
  const pre = h("pre", { class: "code-out", "aria-hidden": "true" }, shown);
  const node = h("div", { class: "code-f" }, pre, el);

  // One paint per frame, however fast the keys come; only blocks whose HTML changed are replaced.
  let queued = 0;
  let painted: string[] = [];
  const repaint = (): void => {
    queued = 0;
    const next = highlight(el.value, format);
    // Keep the unchanged blocks at both ends; replace only the middle (a new line shifts indexes).
    let head = 0;
    while (head < next.length && head < painted.length && next[head] === painted[head]) head++;
    let tail = 0;
    while (tail < next.length - head && tail < painted.length - head && next[next.length - 1 - tail] === painted[painted.length - 1 - tail]) tail++;
    const kids = [...shown.children];
    for (const old of kids.slice(head, kids.length - tail)) old.remove();
    const before = kids[kids.length - tail] ?? null;
    for (const html of next.slice(head, next.length - tail)) {
      const blk = h("span", { class: "blk" });
      blk.innerHTML = html;
      shown.insertBefore(blk, before);
    }
    painted = next;
    follow();
  };
  const schedule = (): void => {
    if (!queued) queued = requestAnimationFrame(repaint);
  };
  // The pre wraps at the textarea's text width, so a scrollbar inside the textarea moves both alike.
  const follow = (): void => {
    pre.style.paddingRight = `calc(var(--sp-12) + ${el.offsetWidth - el.clientWidth - 2}px)`;
    pre.style.height = `${el.offsetHeight}px`;
    pre.scrollTop = el.scrollTop;
    pre.scrollLeft = el.scrollLeft;
  };
  el.addEventListener("input", () => {
    changed();
    schedule();
  });
  el.addEventListener("scroll", follow);
  new ResizeObserver(follow).observe(el);

  // Tab indents (two spaces, through insertText so undo keeps it); Esc first lets Tab leave.
  let leave = false;
  el.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      leave = true;
      return;
    }
    if (e.key === "Tab" && !e.shiftKey && !e.altKey && !e.ctrlKey && !e.metaKey && !leave) {
      e.preventDefault();
      document.execCommand("insertText", false, "  ");
      return;
    }
    leave = false;
  });
  el.addEventListener("blur", () => (leave = false));

  return {
    node,
    targets: [el],
    group: false,
    extras: {
      desc: [hintId],
      notes: [h("span", { class: "hint", id: hintId }, t("admin.options.code_keys"))],
      show: (v) => String(v ?? ""),
      check: () => undefined,
    },
    get: () => el.value,
    set: (v) => {
      el.value = String(v ?? "");
      repaint();
    },
  };
};
