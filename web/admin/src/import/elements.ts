/**
 * How each element of a WordPress post is written in Markdown, where that differs from a paste
 * (`Rules` in editor/paste-md.ts, which walks the tree). Syntax: guides/write.md, and what the
 * renderer accepts in crates/markdown/src.
 */
import { BLOCK, type Rules, type Walk } from "../editor/paste-md.ts";
import { VIDEO, hasText, isVerse, peek, stylesIn, stylesOf, takesBack, type Surroundings } from "./clean.ts";
import { BREAK, EDGE, PLAYER, STAND_INS, codeBlock, styled, takenBack, unstyled } from "./inline.ts";
import { BOLD, CODE, STRIKE, STYLES } from "./marks.ts";
import { list, quote } from "./lists.ts";
import { table } from "./table.ts";
import { BOXES, CELLS, figure, flat, href, picture, textOf, type Env } from "./pictures.ts";

const inStyles = (run: string, styles: number): string => STYLES.reduce((s, bit) => (styles & bit ? styled(bit, s) : s), run);
/** Of the styles, the one whose loss turns a meaning around. */
const SAYS = STRIKE;
/** Bold already. */
const HEADING = /^H[1-6]$/;

/** A link or code is in a style as a whole: what a part of it takes back cannot be written. */
function whole(out: Env["out"], el: Element, inner: string): void {
  const back = takenBack(inner);
  if (!back) return;
  const above: Element[] = [];
  for (let e: Element | null = el; e; e = e.parentElement) above.push(e);
  out.lose(back & above.reduceRight(stylesIn, 0), peek(el));
}

export function rulesFor(base: Env): Rules {
  const { out, issues, nesting } = base;
  let inCode = 0;

  const carry = (run: string): string => {
    // An address alone is a player only without signs around it.
    if (!nesting.style || !PLAYER.test(run.replace(STAND_INS, "").trim())) return out.paragraph(inStyles(run, nesting.style));
    out.lose(nesting.style & SAYS, run);
    return out.paragraph(run);
  };
  const env: Env = { ...base, carry };

  const within = <T>(el: Element, write: () => T): T => {
    const around = nesting.style;
    nesting.style = stylesIn(nesting.style, el);
    try {
      return write();
    } finally {
      nesting.style = around;
    }
  };

  const paragraph = (run: string): string => {
    const md = carry(run);
    if (md) nesting.written++;
    return md;
  };

  const deep = (el: Node): string => {
    issues.add("nested_too_deep", peek(el));
    return flat(el);
  };

  const anchor = (el: Element, walk: Walk): string => {
    const pics = Array.from(el.querySelectorAll("img"));
    if (pics.length && !hasText(el)) return pics.map((img) => picture(env, img, el, "")).join("");
    let inner = walk.inline(el);
    let after = "";
    // A block inside the link's text would end the link: it follows it.
    if (pics.length) {
      inner = inner.replace(/\ufdd0\d+\ufdd1/g, (a) => {
        after += a;
        return "";
      });
    }
    const label = out.line(inCode ? styled(CODE, inner) : inner, "label");
    if (!label) {
      // An icon drawn by the theme's CSS; an empty link shows nothing.
      const to = el.querySelector(":not(br)") ? href(env, el) : null;
      if (to) issues.add("link_lost", to);
      return inner + after;
    }
    const to = href(env, el);
    if (!to) return inner + after;
    whole(out, el, inner);
    const bare = inner.replace(STAND_INS, "");
    return `${/^\s/.test(bare) ? " " : ""}${out.atom({ md: `[${label}](${to})` })}${/\s$/.test(bare) ? " " : ""}${after}`;
  };

  /** Raised text: a note's number, `1st`, or a loss. */
  const script = (el: Element, walk: Walk): string => {
    const id = el.getAttribute("data-fn");
    if (id) {
      const ref = env.note(id);
      if (ref) return out.atom({ md: ref });
      issues.add("footnote", peek(el));
      return peek(el);
    }
    const inner = walk.inline(el);
    const plain = peek(el);
    if (plain && !/^(st|nd|rd|th|er|e|o|a|tm|sm|\u2122|\u00ae|\u00a9)$/i.test(plain)) {
      issues.add(el.tagName === "SUP" ? "superscript" : "subscript", `${peek(el.previousSibling ?? el).slice(-20)} ${plain}`);
    }
    return inner;
  };

  /** An inline element without its styles. */
  const plain = (el: Element, walk: Walk): string => {
    const tag = el.tagName;
    switch (tag) {
      case "A":
        return anchor(el, walk);
      case "CODE":
      case "KBD":
      case "SAMP":
      case "TT": {
        inCode++;
        const inner = walk.inline(el);
        inCode--;
        whole(out, el, inner);
        return styled(CODE, inner);
      }
      case "PRE":
        return styled(CODE, flat(el)) + readCode(env, el).pics.map((p) => picture(env, p, undefined, "")).join("");
      case "SUP":
      case "SUB":
        return script(el, walk);
      case "Q":
        return `\u201c${walk.inline(el)}\u201d`;
      case "ABBR":
      case "ACRONYM":
        if (el.getAttribute("title")) issues.add("tooltip", `${peek(el)}: ${el.getAttribute("title")}`);
    }
    const inner = walk.inline(el);
    if (BOXES.has(tag)) return EDGE + inner + EDGE;
    return CELLS.has(tag) ? ` ${inner} ` : inner;
  };

  const inlineElement = (el: Element, walk: Walk): string => {
    if (el.tagName === "BR") return BREAK;
    if (el.tagName === "IMG" || el.tagName === VIDEO) return picture(env, el, undefined, "");
    return unstyled(takesBack(el), inStyles(plain(el, walk), stylesOf(el) & (HEADING.test(el.tagName) ? ~BOLD : ~0)));
  };

  const block = (el: Element, walk: Walk): string | undefined => {
    switch (el.tagName) {
      case "UL":
      case "OL":
        if (/(?:^|\s)(?:wp-block-gallery|blocks-gallery-grid)(?:\s|$)/.test(el.getAttribute("class") ?? "") && el.querySelector("img")) return figure(env, el);
        return list(el, walk, nesting, issues);
      case "BLOCKQUOTE":
        return quote(el, walk, nesting, issues);
      case "TABLE":
        nesting.written++;
        return table(el, walk, out, issues, (run, ...from) => inStyles(run, from.reduce(stylesIn, nesting.style)));
      case "PRE":
        // The Verse block is a poem: its lines matter, a code block would be wrong.
        return isVerse(el) ? paragraph(walk.inline(el)) : code(env, el);
      case "HR":
        nesting.written++;
        // `- ---` is one rule, and the renderer takes `> ---` for the start of a metadata block.
        return nesting.lists || nesting.quotes ? "***" : "---";
      case "FIGURE":
        return figure(env, el);
      case "DT":
        return paragraph(styled(BOLD, walk.inline(el)));
    }
    return undefined;
  };

  const element = (el: Element, walk: Walk, asInline: boolean): string | undefined =>
    asInline || !BLOCK.has(el.tagName) ? inlineElement(el, walk) : within(el, () => block(el, walk));

  const line = (run: string, heading: boolean): string => {
    nesting.written++;
    return out.line(inStyles(run, heading ? nesting.style & ~BOLD : nesting.style), heading ? "heading" : undefined);
  };
  return { shift: env.shift, element, within, text: (node) => textOf(env, node), paragraph, line, deep };
}

/** A `<pre>`'s text and pictures; what a code block cannot show in it is reported. */
function readCode(env: Env, el: Element): { body: string; pics: Element[] } {
  let body = "";
  const pics: Element[] = [];
  for (const todo: Node[] = [el]; todo.length; ) {
    const n = todo.pop() as Node;
    const { tagName: tag } = n as Element;
    if (n.nodeType === 3) body += n.nodeValue ?? "";
    else if (tag === "BR") body += "\n";
    else if (tag === "IMG" || tag === VIDEO) pics.push(n as Element);
    else if (n.nodeType === 1 && n !== el) {
      const to = tag === "A" ? ((n as Element).getAttribute("href")?.trim() ?? "") : "";
      if (to.startsWith("#")) env.issues.add("link_anchor", to);
      else if (to && !flat(n).includes(to)) env.issues.add("link_lost", to);
      // Highlighters color code with spans, in bold too; only struck out says something there.
      const styles = stylesOf(n as Element);
      if (styles) env.out.lose(tag === "SPAN" ? styles & SAYS : styles, peek(n));
    }
    const kids = n.childNodes;
    for (let i = kids.length - 1; i >= 0; i--) todo.push(kids[i] as Node);
  }
  return { body, pics };
}

const code = (env: Env, el: Element): string => {
  const { body, pics } = readCode(env, el);
  env.nesting.written++;
  if (body.trim()) env.out.lose(env.nesting.style, peek(el));
  const main = body.trim() ? codeBlock(body.replace(/\n$/, ""), language(el, env.around)) : "";
  return [main, ...pics.map((p) => env.out.paragraph(picture(env, p, undefined, "")))].filter(Boolean).join("\n\n");
};

/** The language the source names for a code block, or "": never a guess. */
function language(pre: Element, around: Surroundings): string {
  let name = around.language.get(pre) ?? "";
  for (const el of [pre, pre.querySelector("code")]) {
    if (!el || name) continue;
    const cls = el.getAttribute("class") ?? "";
    name =
      el.getAttribute("data-language") ||
      el.getAttribute("data-lang") ||
      el.getAttribute("data-enlighter-language") ||
      (/(?:^|\s)lang(?:uage)?-([\w+#.-]+)/.exec(cls) ?? /brush:\s*([\w+#.-]+)/.exec(cls))?.[1] ||
      // WP-Syntax writes `<pre lang="php">`; `en` and `pt-BR` there are the text's language.
      (el === pre && /^(?!en$)(?![a-z]{2}-[A-Z]{2}$)[\w+#.-]+$/.exec(el.getAttribute("lang") ?? "")?.[0]) ||
      "";
  }
  name = name.trim().split(/\s/)[0]?.replace(/[^\w+#.-]/g, "").toLowerCase() ?? "";
  // The renderer draws a `math` block as a formula (crates/markdown/src/html.rs).
  return name === "none" || name === "math" ? "" : name;
}
