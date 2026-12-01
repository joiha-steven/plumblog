// The admin's code box (web/admin/src/options/code.ts) colors code with a copy of the spring
// theme's rules (themes/spring/assets/highlight.js): the theme ships that file as is, and no theme
// code runs in the admin, so they cannot share a module. This test runs both on the same samples
// and fails when any token differs, so a change to one must be made to the other. It also holds
// that the colored copy is only ever escaped text: a value never becomes markup in the admin.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const root = new URL("../../", import.meta.url);
const win = new Window({ url: "http://localhost/" });
const doc = win.document;

const out = await build({
  stdin: { contents: `export { highlight } from ${JSON.stringify(new URL("web/admin/src/options/code.ts", root).pathname)};`, resolveDir: new URL("tools/", root).pathname, loader: "ts" },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  nodePaths: [new URL("tools/node_modules", root).pathname],
});
const { highlight } = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

/** [class, text] runs of a colored element, adjacent runs of one class merged (blocks split tokens at lines). */
function runs(el) {
  const list = [];
  for (const n of el.childNodes) {
    const cls = n.nodeType === 1 ? n.className.replace(/^tok-/, "") : "";
    const last = list.at(-1);
    if (last && last[0] === cls) last[1] += n.textContent;
    else list.push([cls, n.textContent]);
  }
  return list;
}

/** Spring's highlight.js on one code block of `lang`, in the page shape the theme renders. */
function spring(lang, text) {
  doc.body.innerHTML = "";
  const box = doc.createElement("div");
  box.className = "code";
  box.dataset.lang = lang;
  const pre = doc.createElement("pre");
  const code = doc.createElement("code");
  code.textContent = text;
  pre.append(code);
  const prose = doc.createElement("div");
  prose.className = "prose";
  prose.append(box);
  box.append(pre);
  doc.body.append(prose);
  const src = readFileSync(new URL("themes/spring/assets/highlight.js", root), "utf8");
  new Function("document", "console", src)(doc, console);
  return runs(code);
}

/** The admin's colored copy of `text` in a field of `format`, as runs. */
function admin(format, text) {
  const el = doc.createElement("code");
  el.innerHTML = highlight(text, format).join("");
  assert.equal(el.textContent.replace(/ $/, ""), text, "the copy holds exactly the text");
  return runs(el);
}

/** The runs inside [from, to) of `list` (no run crosses those bounds). */
function slice(list, from, to) {
  const outRuns = [];
  let at = 0;
  for (const [cls, s] of list) {
    if (at >= from && at + s.length <= to) outRuns.push([cls, s]);
    at += s.length;
  }
  return outRuns;
}

const CSS = `/* Brand colors,
   over two lines */
@import url("x.css");
:root { --brand: #e11d48; --pad: calc(4px + 1vw); }
.site-name::after { content: " \\2014 notes"; color: var(--brand) !important; }
@media (max-width: 600px) and (min-width: 20em) {
  main > p:first-child, a[href^='http'] ~ span { font-size: 1.125rem; margin-block: 0 1.5em; }
}
#id.cls:hover{transform:rotate(-45deg) scale(1.5)}
/* unclosed comment`;
const HTML = `<!doctype html>
<!-- Analytics -->
<meta name="theme-color" content="#e11d48">
<a href='/about' data-x=1 @click="go()" :class="{ on }">Read &amp; more &#8212; now</a>
<img src=x alt="">
<div class="banner"
  hidden>Line one
line two</div>
<p>unclosed "string and <b>tag`;
const JS = `// queue until loaded
window.dataLayer = window.dataLayer || [];
const re = /a[/\\]]+b/gi, n = 0x1f + 1.5e3;
dataLayer.push({ event: \`view \${location.pathname}\`, at: Date.now(), ok: true, nil: null });
/* block
   comment */ async function go(x) { return await fetch("/x?a='b'"); }
class Foo extends Bar { static get y() { return typeof NaN !== 'number'; } }`;

test("CSS fields color exactly like spring's css blocks", () => {
  assert.deepEqual(admin("css", CSS), spring("css", CSS));
});

test("HTML fields color exactly like spring's html blocks", () => {
  assert.deepEqual(admin("html", HTML), spring("html", HTML));
});

test("inside an HTML field, <style> bodies color as spring's css and <script> bodies as its js", () => {
  const style = `<style media="screen">`;
  const both = `${style}${CSS}</style>\n<script type="module">${JS}</script>\n`;
  const list = admin("html", both);
  assert.deepEqual(slice(list, style.length, style.length + CSS.length), spring("css", CSS));
  const js = both.indexOf("<script type=\"module\">") + `<script type="module">`.length;
  assert.deepEqual(slice(list, js, js + JS.length), spring("javascript", JS));
  // The tags around them are HTML.
  assert.deepEqual(list[0], ["tag", "<style"]);
});

test("the colored copy is escaped text only: a value never becomes markup", () => {
  const evil = `<img src=x onerror="alert(1)"></textarea><script>alert(2)</script><style>*{}</style>&lt;b&gt;`;
  for (const format of ["html", "css"]) {
    const el = doc.createElement("code");
    el.innerHTML = highlight(evil, format).join("");
    assert.equal(el.querySelectorAll("img, script, style, textarea, b").length, 0, format);
    assert.ok([...el.querySelectorAll("*")].every((n) => n.tagName === "SPAN" && /^tok-\w+$/.test(n.className) && n.attributes.length === 1), format);
    assert.equal(el.textContent, evil, format);
  }
});
