// Spring's highlight.js reads a terminal session (```console) as prompts, commands and output, and a
// "$ " at the start of a shell line as a prompt, so the theme can show them apart and copy commands only.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { Window } from "happy-dom";

const root = new URL("../../", import.meta.url);
const win = new Window({ url: "http://localhost/" });
const doc = win.document;
const src = readFileSync(new URL("themes/spring/assets/highlight.js", root), "utf8");

/** [class, text] runs of one highlighted block of `lang`, adjacent runs of one class merged. */
function paint(lang, text) {
  doc.body.innerHTML = '<div class="prose"><div class="code"><pre><code></code></pre></div></div>';
  const box = doc.querySelector(".code");
  box.dataset.lang = lang;
  const code = box.querySelector("code");
  code.textContent = text;
  new Function("document", "console", src)(doc, console);
  const list = [];
  for (const n of code.childNodes) {
    const cls = n.nodeType === 1 ? n.className.replace(/^tok-/, "") : "";
    const last = list.at(-1);
    if (last && last[0] === cls) last[1] += n.textContent;
    else list.push([cls, n.textContent]);
  }
  return list;
}

test("console: prompts, commands and output lines", () => {
  const runs = paint("console", "$ ls /tmp\nfile.txt\n# reboot\n% echo hi\nhi");
  const of = (cls) => runs.filter(([c]) => c === cls).map(([, t]) => t);
  assert.deepEqual(of("prompt"), ["$ ", "# ", "% "]);
  assert.deepEqual(of("output"), ["file.txt", "hi"]);
  assert.ok(of("builtin").includes("ls") && of("builtin").includes("echo"), JSON.stringify(runs));
  assert.ok(!of("output").some((t) => t.includes("reboot")), "a root prompt line is a command");
});

test("sh: a leading '$ ' is a prompt; '#' stays a comment and a mid-line '$' a variable", () => {
  const runs = paint("sh", "$ curl -sL x\n# note\necho $HOME");
  const of = (cls) => runs.filter(([c]) => c === cls).map(([, t]) => t);
  assert.deepEqual(of("prompt"), ["$ "]);
  assert.deepEqual(of("comment"), ["# note"]);
  assert.deepEqual(of("property"), ["$HOME"]);
  assert.deepEqual(of("output"), [], "a script has no output lines");
});

// The wrap key (highlight.js, with the copy key): shown only on a block wider than the column, toggles wrapped lines and its pressed
// state, and stays shown while wrapped (the block then fits, but the reader must be able to undo).
test("wrap key: only on an overflowing block, toggles wrapped lines and aria-pressed", () => {
  doc.body.innerHTML = '<div class="prose" data-copy="Copy" data-wrap="Wrap long lines" data-scroll-code="Code">'
    + '<div class="code" data-lang="sh"><pre id="long"><code>x</code></pre></div>'
    + '<div class="code"><pre id="short"><code>y</code></pre></div></div>';
  // No layout in happy-dom: give each block its widths; a wrapped block fits its column.
  const size = (pre, wide) => {
    Object.defineProperty(pre, "clientWidth", { get: () => 300 });
    Object.defineProperty(pre, "scrollWidth", { get: () => (wide && !pre.classList.contains("is-wrapped") ? 900 : 300) });
  };
  size(doc.getElementById("long"), true);
  size(doc.getElementById("short"), false);
  new Function("document", "console", src)(doc, console);
  const key = (id) => doc.getElementById(id).parentNode.querySelector(".wrap-key");
  const long = doc.getElementById("long");
  assert.equal(key("short").hidden, true, "a block that fits has no wrap key");
  assert.equal(key("long").hidden, false);
  assert.equal(key("long").getAttribute("aria-label"), "Wrap long lines");
  assert.ok(long.classList.contains("more-end") && !long.classList.contains("more-start"), "fades at the hidden side");
  key("long").click();
  assert.ok(long.classList.contains("is-wrapped"));
  assert.equal(key("long").getAttribute("aria-pressed"), "true");
  assert.equal(key("long").hidden, false, "still there to unwrap");
  assert.ok(!long.classList.contains("more-end"), "a wrapped block has no hidden side");
  key("long").click();
  assert.equal(key("long").getAttribute("aria-pressed"), "false");
  assert.ok(!long.classList.contains("is-wrapped") && long.classList.contains("more-end"));
});
