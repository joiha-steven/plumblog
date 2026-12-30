// A WordPress body to Markdown (web/admin/src/import/html.ts). Runs the real module in a stand-in
// DOM (happy-dom), and what it writes through the real renderer.
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { test } from "node:test";
import { Window } from "happy-dom";
import { htmlToMarkdown } from "../../web/admin/src/editor/paste-md.ts";
import { convertBody } from "../../web/admin/src/import/html.ts";
import { expandShortcodes } from "../../web/admin/src/import/shortcodes.ts";
import { cases, context, footnotes, short } from "./import-html-cases.mjs";
import { render } from "./import-render.mjs";

/** Runs `f` with a DOMParser of its own: happy-dom keeps every parsed tree until its window closes. */
async function withDom(f) {
  const window = new Window();
  globalThis.DOMParser = window.DOMParser;
  try {
    return await f((html) => new window.DOMParser().parseFromString(`<!doctype html><body>${html}`, "text/html"));
  } finally {
    delete globalThis.DOMParser;
    await window.happyDOM.close();
  }
}
const convert = (body, more = {}) => convertBody(body, { siteUrls: ["https://old.test"], ...more });
const contextOf = (name) => (name === "footnotes" ? { ...context, footnotes } : context);
const visible = (s) => s.replace(/\s+/g, "");

for (const [name, body, markdown, issues] of cases) {
  test(name, () =>
    withDom(() => {
      const got = convertBody(body, contextOf(name));
      assert.equal(got.markdown, markdown);
      assert.deepEqual(short(got.issues), issues);
      for (const i of got.issues) assert.ok(i.sample.length <= 120 && !/\n/.test(i.sample));
    }),
  );
}

// ---- Through the real renderer ----

/** Cases whose text changes on purpose. */
const CHANGED = {
  "shortcode: gallery of the post, one with a caption": "a caption that is not in the body",
  "shortcode: gallery by ids": "the shortcode becomes pictures",
  "shortcode: gallery with an unknown picture": "the shortcode becomes pictures",
  "shortcode: embed, audio, video": "a player becomes a link",
  "shortcode: caption": "the shortcode goes",
  "shortcode: caption with a linked picture": "the shortcode goes",
  "shortcode: code is byte-exact": "the shortcode goes",
  "shortcode: escaped": "one pair of brackets goes",
  "shortcode: unknown ones keep what they hold": "the shortcode goes",
  "picture: lazy loading and unsafe addresses": "the alt text stands in for the picture",
  "embed: YouTube and Vimeo players": "a player becomes its address",
  "embed: the block": "the reader shows the address in its long form",
  "dropped and reported": "dropped",
  footnotes: "the note is printed below",
  "picture: none to be had is an issue": "the alt text stands in for the picture",
  "gallery: another post's, or one with a picture held back": "the shortcode becomes pictures",
  "shortcode: only WordPress's own names are escaped by a second bracket": "one pair of brackets goes",
  "shortcode: old video ones": "the shortcode becomes an address",
  "shortcode: players with nothing to name": "the shortcode goes",
  "embed: what a player here cannot be told": "a player becomes its address",
  "embed: a player's address between lines": "the reader shows the address in its long form",
  "styles: what cannot carry one says so": "a player becomes its address",
  "links: every one that goes is reported": "the shortcode goes",
  "shortcode: names in another letter case are words": "the one shortcode goes",
  "hidden: every way a style hides": "dropped",
  "styles: one switched off inside itself": "the reader shows the address in its long form",
  "links around players, which cannot carry one": "a player becomes its address",
  "emoji pictures in a heading and a caption": "an emoji picture becomes the emoji",
};

test("a reader sees the source's text, character by character", () =>
  withDom((parse) => {
    const kept = cases.filter(([name]) => !CHANGED[name]);
    assert.ok(kept.length > 30);
    const html = render(kept.map(([name, body]) => convertBody(body, contextOf(name)).markdown));
    kept.forEach(([name, body], i) => {
      const source = parse(body);
      for (const el of source.querySelectorAll("script,style")) el.remove();
      assert.equal(visible(parse(html[i]).body.textContent), visible(source.body.textContent), name);
    });
  }));

test("the renderer reads each construct as what it was", () =>
  withDom((parse) => {
    const md = Object.fromEntries(cases.map(([name, , markdown]) => [name, markdown]));
    const expected = {
      "shortcode: caption": ["figure > img[alt='Alt'] + figcaption", 1],
      "shortcode: gallery by ids": ["ul.gallery img", 2],
      "shortcode: embed, audio, video": ["div.embed[data-provider='vimeo'], img[src$='v.mp4'], a[href$='a.mp3']", 3],
      "code: language from the block's comment": ["div.code[data-lang='rust'] code", 1],
      "embed: YouTube and Vimeo players": ["div.embed", 2],
      "embed: the block": ["div.embed[data-provider='youtube']", 1],
      "headings: h2 is the highest and stays": ["h2, h2 ~ h3", 2],
      "table: GFM": ["thead th, tbody td strong", 3],
      footnotes: ["sup.fnref, section.footnotes li em", 2],
      marks: ["mark, u, del", 3],
      "markdown characters are text": ["em, strong, code, mark, u, del, li, blockquote, hr, h1, h2, table, a, img, sup", 0],
      "links that are not safe": ["a", 0],
      "gallery: the old list of pictures": ["ul.gallery img, figure figcaption", 3],
      "picture: a link to anywhere else stays": ["a[href] img", 3],
      "shortcode: old video ones": ["div.embed", 6],
      "embed: what a player here cannot be told": ["div.embed", 4],
      "links: a bare address before a bracket ends there": ["a[href='https://x.test/a_b'], a[href='https://old.test/y']", 2],
      "styles: a lone ~ beside a strike": ["del", 1],
      "styles: around and on blocks": ["p > del, p > strong, li strong, blockquote em, p > em, h2 u, p > mark", 10],
      "lists: a rule is all an item holds": ["ul + ul > li > hr, ul:first-child > li > hr, ol > li > hr, blockquote > hr", 4],
      "quote and nested list": ["blockquote p, ol[start='3'] > li > ul > li", 3],
    };
    const names = Object.keys(expected);
    render(names.map((n) => md[n])).forEach((html, i) => {
      const [selector, count] = expected[names[i]];
      assert.equal(parse(html).querySelectorAll(selector).length, count, `${names[i]}: ${html}`);
    });
  }));

test("a code block reaches the reader byte for byte", () =>
  withDom((parse) => {
    const code = "  a\n\n\n\n\tb  \n```\n[gallery] <b> &amp; \\ *x*\n\n  end";
    const inHtml = code.replace(/&/g, "&amp;").replace(/</g, "&lt;");
    const [block, shortcode] = render([convert(`<pre><code>${inHtml}</code></pre>`).markdown, convert(`[code]${inHtml}[/code]`).markdown]);
    assert.equal(parse(block).querySelector("pre code").textContent, `${code}\n`);
    assert.equal(parse(shortcode).querySelector("pre code").textContent, `${code}\n`);
  }));

// ---- The shared converter ----

test("without the import's rules the shared converter still pastes as before", () =>
  withDom((parse) => {
    const paste = (html) => htmlToMarkdown(parse(html).body);
    // Both are why the import passes rules: h2 became h3, and code lost blank lines.
    assert.equal(paste("<h2>A</h2>"), "### A");
    assert.equal(convert("<h2>A</h2>").markdown, "## A");
    assert.equal(paste("<pre>a\n\n\n\nb</pre>"), "```\na\n\nb\n```");
    assert.equal(convert("<pre>a\n\n\n\nb</pre>").markdown, "```\na\n\n\n\nb\n```");
  }));

// ---- Untrusted input ----

test("addresses are listed exactly as the Markdown has them", () =>
  withDom(() => {
    const r = convert('<p><a href="/a b(1)">x</a> <a href="https://www.old.test/p">w</a> <a href="https://else.test/">y</a></p><img src="/c d(2).jpg"><img src="/c d(2).jpg">');
    assert.equal(r.pictures.length, 1);
    assert.ok(r.links.length >= 1 && !r.links.includes("https://else.test/"));
    for (const u of [...r.links, ...r.pictures]) assert.ok(r.markdown.includes(`(${u})`), u);
  }));

test("no address that runs or embeds code gets through, however it is spelled", () =>
  withDom(() => {
    for (const url of ["javascript:x", "JaVaScRiPt:x", "\tjavascript:x", "java&#9;script:x", "&#1;javascript:x", "vbscript:x", "data:text/html,x", "file:///etc/x", "blob:x"]) {
      const r = convert(`<p><a href="${url}">word</a></p><img src="${url}" alt="pic"><video src="${url}"></video><iframe src="${url}"></iframe>`);
      assert.doesNotMatch(r.markdown, /\]\(/, url);
      assert.match(r.markdown, /word/);
      assert.ok(r.issues.some((i) => i.code === "link_unsafe"), url);
      assert.deepEqual([r.links, r.pictures], [[], []]);
    }
  }));

test("the modules never touch the page or parse outside DOMParser", () => {
  const dir = new URL("../../web/admin/src/import/", import.meta.url);
  for (const f of readdirSync(dir)) {
    const code = readFileSync(new URL(f, dir), "utf8").replace(/\/\*[\s\S]*?\*\/|\/\/.*/g, "");
    assert.doesNotMatch(code, /\b(?:innerHTML|outerHTML|insertAdjacentHTML|createContextualFragment|document\.write|\beval\(|new Function|fetch\(|new Image|adoptNode|importNode|window\.|globalThis)/, f);
    assert.doesNotMatch(code, /(?<![\w.])document\./, f);
  }
});

test("a text that poses as the converter's own stand-ins is only text", () =>
  withDom(() => {
    assert.equal(convert("<p>a\ufdd00\ufdd1b\ufdd2c <img src='/x.png' alt='\ufdd00\ufdd1'></p>").markdown, "a0bc\n\n![0](https://old.test/x.png)");
  }));

test("deep nesting ends in the text and an issue", async () => {
  for (const tag of ["div", "b", "blockquote", "ul><li", "table><tr><td", "a", "figure"]) {
    for (const n of [300, 2000, 50_000]) {
      await withDom(() => {
        const r = convert(`<p>before</p>${`<${tag}>`.repeat(n)}deep`);
        assert.match(r.markdown, /before/);
        assert.match(r.markdown, /deep/, `${tag} x${n}`);
        assert.ok(tag === "a" || r.issues.some((i) => /^(nested_too_deep|table_nested)$/.test(i.code)), `${tag} x${n}`);
      });
    }
  }
});

test("broken bodies and contexts still give a result", () =>
  withDom(() => {
    for (const body of ["", " \n ", "<", "<p", "<!--", "[", "[[", "[gallery", "[/caption]", "<a href=", "&", "\0", "[code]", "</p></div>", "<frameset><frame src=x>"]) {
      const r = convert(body);
      assert.equal(typeof r.markdown, "string");
      assert.ok(!r.issues.some((i) => i.code === "failed"), JSON.stringify(body));
    }
    for (const notes of ["", "null", "{", "[1,null]", '[{"id":1}]']) assert.equal(convert("a", { footnotes: notes }).markdown, "a");
    assert.equal(convertBody('<a href="/x">a</a>', { siteUrls: [] }).markdown.includes("a"), true);
    const crash = convert("[gallery ids=1]", { attachment: () => { throw new Error("boom"); } });
    assert.deepEqual([crash.markdown, short(crash.issues)], ["", ["failed"]]);
  }));

test("time grows with the size, not with its square", async () => {
  const shapes = {
    paragraphs: "<p>One <b>two</b> <a href='/x'>three</a></p>\n",
    lines: "one\n",
    signs: "*_`[$~= ",
    brackets: "[",
    "open tags": "<a ",
    comments: "<!--",
    shortcodes: "[foo a=1]x[/foo][bar ",
    styles: "<b>x<i>y</b>z</i>",
    rows: "<table><tr><td colspan=1000>x</td></tr></table>",
  };
  for (const [name, unit] of Object.entries(shapes)) {
    // The parser's own time is left out: happy-dom's is not the browser's.
    const time = async (n) => {
      let best = Infinity;
      for (let i = 0; i < 3; i++) {
        await withDom(() => {
          const body = unit.repeat(n);
          const { DOMParser } = globalThis;
          let parsing = 0;
          globalThis.DOMParser = class {
            parseFromString(...a) {
              const t = performance.now();
              const doc = new DOMParser().parseFromString(...a);
              parsing += performance.now() - t;
              return doc;
            }
          };
          const t = performance.now();
          convert(body);
          best = Math.min(best, performance.now() - t - parsing);
        });
      }
      return best;
    };
    const [small, large] = [await time(1500), await time(6000)];
    // 4x the input: linear is 4x, quadratic 16x. Under 25 ms a ratio is noise.
    assert.ok(large < 25 || large / small < 10, `${name}: ${small.toFixed(1)} -> ${large.toFixed(1)} ms`);
  }
});

test("lists and quotes past the limit keep their text and are reported", () =>
  withDom(() => {
    // 24 deep is written as it is; below that each level would indent all under it once more.
    for (const [open, close] of [["<ul><li>x", "</li></ul>"], ["<blockquote>x", "</blockquote>"]]) {
      const at = (n) => convert(open.repeat(n) + close.repeat(n));
      assert.deepEqual(at(24).issues, []);
      assert.deepEqual(short(at(25).issues), ["nested_too_deep"]);
      assert.equal(at(40).markdown.match(/x/g).length, 40);
      assert.ok(at(180).markdown.length < 180 * 110);
    }
  }));

test("merged cells cannot blow a table up", () =>
  withDom(() => {
    const r = convert(`<table>${"<tr><td colspan=1000>x</td></tr>".repeat(200)}</table>`);
    assert.equal(r.markdown.match(/x/g).length, 200);
    assert.ok(r.markdown.length < 40_000, String(r.markdown.length));
  }));

test("a gallery never shows a picture it may have held back", () =>
  withDom(() => {
    const attached = () => [{ url: "https://old.test/1.jpg" }, { url: "https://old.test/2.jpg" }];
    const attachment = (id) => (id === 2 ? { url: "https://old.test/2.jpg" } : undefined);
    const known = convert('[gallery exclude="2"]', { attached, attachment });
    assert.deepEqual([known.pictures, known.issues], [["https://old.test/1.jpg"], []]);
    for (const tag of ['[gallery exclude="3"]', '[gallery exclude="2, 3"]', '[gallery id="7"]']) {
      const r = convert(tag, { attached, attachment });
      assert.deepEqual([r.markdown, short(r.issues)], ["", ["gallery"]], tag);
    }
  }));

test("hundreds of forms and players go as one does", () =>
  withDom(() => {
    const unit = '<form>f<input></form>t<video src="/v.mp4"></video>';
    assert.equal(convert(unit.repeat(400)).markdown, convert(unit).markdown.concat("\n\n").repeat(400).trim());
    assert.deepEqual(short(convert(unit.repeat(400)).issues), ["dropped:formx400"]);
  }));

test("among hundreds of forms, text that only looks like one stays", () =>
  withDom(() => {
    const forms = '<form a=">">f</form>'.repeat(600);
    const body = `<p><img src="/a.jpg" alt="use <form > here"><a href='/x?<video >'>it's</a> <span title=don't>b</span></p>${forms}<p>it's c</p><!-- <form > -->`;
    const got = convert(body);
    assert.equal(got.markdown, convert(body.replace(forms, "")).markdown);
    assert.match(got.markdown, /use \\<form > here/);
    assert.deepEqual(short(got.issues), ["dropped:formx600"]);
  }));

test("a body of many shortcodes takes no longer per shortcode", () =>
  withDom(() => {
    const none = { add: () => {}, list: () => [] };
    const time = (n) => {
      const body = "one two <b>three</b> [foo a=1]x[/foo] ".repeat(n);
      let best = Infinity;
      for (let i = 0; i < 3; i++) {
        const t = performance.now();
        expandShortcodes(body, {}, none);
        best = Math.min(best, performance.now() - t);
      }
      return best;
    };
    // 1 and 4 MB. A look at the end of the growing text at each one made this 16x.
    const [small, large] = [time(25_000), time(100_000)];
    assert.ok(large / small < 9, `${small.toFixed(0)} -> ${large.toFixed(0)} ms`);
  }));

// ---- Random bodies ----

/** Nested HTML from a seed; every word is unique, so a lost one is seen. */
function generator(seed) {
  let s = seed;
  let words = 0;
  const rnd = () => (s = (s * 1664525 + 1013904223) >>> 0) / 2 ** 32;
  const pick = (a) => a[Math.floor(rnd() * a.length)];
  const all = ["*", "**", "_", "#", "1.", "-", ">", "|", "\\", "`", "$", "~", "==", "++", "[", "]", "&lt;", "&amp;lt;", "(", "\"", "!", "[^1]"];
  // A few per body: a sign that has no partner in the text is its own case.
  let signs = all;
  const text = () => {
    let out = "";
    for (let i = 1 + Math.floor(rnd() * 3); i > 0; i--) out += (rnd() < 0.6 ? `w${words++}z` : pick(signs)) + pick(["", " ", " ", "\n"]);
    return out;
  };
  const many = (f) => Array.from({ length: 1 + Math.floor(rnd() * 3) }, f).join("");
  const inline = (d) =>
    many(() => {
      if (d <= 0 || rnd() < 0.55) return text();
      const tag = pick(["b", "i", "em", "s", "del", "code", "u", "mark", "span", "a href='/x'", "span style='font-weight: 400'", "em style='font-style:normal'"]);
      return `<${tag}>${inline(d - 1)}</${tag.split(" ")[0]}>`;
    });
  const block = (d) => {
    const tag = d <= 0 ? "p" : pick(["p", "p", "h2", "h3", "ul", "ol", "blockquote", "div", "pre", "table", "loose", "hr", "figure", "details", "around", "css"]);
    if (tag === "hr") return "<hr>";
    if (tag === "figure") return `<figure><img src="/i.png">${rnd() < 0.7 ? `<figcaption>${inline(1)}</figcaption>` : ""}</figure>`;
    if (tag === "details") return `<details><summary>${text()}</summary>${many(() => block(d - 1))}</details>`;
    if (tag === "around") {
      const by = pick(["del", "s", "strong", "i", "u", "mark", "a href='/y'"]);
      return `<${by}>${many(() => block(d - 1))}</${by.split(" ")[0]}>`;
    }
    if (tag === "css") {
      const on = pick(["p", "div", "li"]);
      const css = `<${on} style="${pick(["text-decoration: line-through", "font-style:italic", "font-weight:700", "text-decoration:underline", "font-weight:normal", "font-style: normal"])}">${inline(2)}</${on}>`;
      return on === "li" ? `<ul>${css}</ul>` : css;
    }
    if (tag === "loose") return `\n\n${inline(2)}\n\n`;
    if (tag === "ul" || tag === "ol") return `<${tag}>${many(() => `<li>${inline(2)}${rnd() < 0.4 ? block(d - 1) : ""}</li>`)}</${tag}>`;
    if (tag === "table") return `<table>${many(() => `<tr><td>${inline(2)}</td><td>${rnd() < 0.8 ? inline(1) : block(d - 1)}</td></tr>`)}</table>`;
    if (tag === "div" || tag === "blockquote") return `<${tag}>${many(() => block(d - 1))}</${tag}>`;
    return `<${tag}>${inline(tag === "pre" ? 0 : 3)}</${tag}>`;
  };
  return () => {
    signs = [pick(all), pick(all), "~"];
    // Small ones too: only there does one sign have no other of its kind.
    return rnd() < 0.7 ? `<p>${inline(2)}</p>` : many(() => block(3));
  };
}

const SHOWN = { B: "bold", STRONG: "bold", I: "italic", EM: "italic", S: "strike", DEL: "strike", MARK: "highlight", U: "underline" };
const CSS = { "line-through": "strike", italic: "italic", 700: "bold", underline: "underline" };
const OFF = { "font-weight:400": "bold", "font-weight:normal": "bold", "font-style:normal": "italic" };
/** Each word with the styles and the link it stands in. */
function styledWords(root) {
  const out = new Map();
  (function go(node, has) {
    if (node.nodeType === 3) for (const w of node.nodeValue.match(/w\d+z/g) ?? []) out.set(w, has);
    if (node.nodeType !== 1) return;
    const css = /:\s*([\w-]+)$/.exec(node.getAttribute("style") ?? "")?.[1];
    const off = OFF[/([\w-]+:\s*[\w-]+)$/.exec(node.getAttribute("style") ?? "")?.[1].replace(" ", "")];
    if (off) has = new Set([...has].filter((x) => x !== off));
    const own = [SHOWN[node.tagName] !== off && SHOWN[node.tagName], CSS[css], node.tagName === "A" && "link", /^(H\d|TH)$/.test(node.tagName) && "heading"].filter(Boolean);
    for (const c of node.childNodes) go(c, own.length ? new Set([...has, ...own]) : has);
  })(root, new Set());
  return out;
}

test("random bodies: no exception, and a reader sees every character, style and link", () =>
  withDom((parse) => {
    const next = generator(955);
    const bodies = Array.from({ length: 2000 }, next);
    const got = bodies.map((b) => convert(b));
    const compared = { strike: 0, italic: 0, bold: 0, highlight: 0, underline: 0, link: 0 };
    render(got.map((r) => r.markdown)).forEach((html, i) => {
      const { issues } = got[i];
      const [source, shown] = [parse(bodies[i]).body, parse(html).body];
      const where = JSON.stringify(bodies[i]);
      assert.ok(!issues.some((x) => x.code === "failed"));
      assert.equal(visible(shown.textContent), visible(source.textContent), where);
      const after = styledWords(shown);
      for (const [word, before] of styledWords(source)) {
        for (const style of Object.keys(compared)) {
          // Told about it: a style Markdown cannot place there, a link in a caption or in code.
          if (issues.some((x) => (style === "link" ? x.code === "link_lost" : x.code === "style" && x.what === style))) continue;
          if (style === "bold" && (before.has("heading") || after.get(word).has("heading"))) continue;
          assert.equal(after.get(word).has(style), before.has(style), `${style} of ${word}: ${where} -> ${got[i].markdown}`);
          if (before.has(style)) compared[style]++;
        }
      }
    });
    for (const [style, n] of Object.entries(compared)) assert.ok(n > 60, `${style}: ${n}`);
  }));
