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
  assert.deepEqual(of("output"), ["file.txt\n", "hi"], "an output line takes its newline");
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

/** The copy key's text for one `lang` block, with `clipboard` as navigator.clipboard. */
async function copied(lang, text, clipboard) {
  doc.body.innerHTML = '<div class="prose" data-copy="Copy" data-copied="Copied" data-selected="Selected"><div class="code"><pre><code></code></pre></div></div>';
  const box = doc.querySelector(".code");
  box.dataset.lang = lang;
  box.querySelector("code").textContent = text;
  let got = null, selected = false;
  const nav = { clipboard: clipboard && { writeText: async (t) => { got = t; } } };
  const sel = () => ({ selectAllChildren: () => { selected = true; } });
  new Function("document", "console", "navigator", "getSelection", src)(doc, { warn() {} }, nav, sel);
  // happy-dom has no layout, so innerText is the text content.
  Object.defineProperty(doc.querySelector("pre"), "innerText", { get() { return this.textContent; } });
  const key = doc.querySelector(".copy");
  key.click();
  await new Promise((r) => setTimeout(r, 0));
  return { got, selected, label: key.textContent };
}

test("console: a command carried on after '\\' stays a command, output after it does not", async () => {
  const text = "$ docker run \\\n  -p 80:80 \\\n  nginx\nabc123\n$ docker ps";
  const runs = paint("console", text);
  const of = (cls) => runs.filter(([c]) => c === cls).map(([, t]) => t);
  assert.deepEqual(of("output"), ["abc123\n"]);
  assert.deepEqual(of("prompt"), ["$ ", "$ "]);
  assert.equal((await copied("console", text, true)).got, "docker run \\\n  -p 80:80 \\\n  nginx\ndocker ps");
});

test("console: a heredoc body is part of the command up to its terminator, blank lines kept", async () => {
  const text = "$ cat <<'EOF' > notes.txt\nfirst\n\n# not a prompt\nEOF\n$ wc -l notes.txt\n3 notes.txt\n\n$ ls";
  const runs = paint("console", text);
  const of = (cls) => runs.filter(([c]) => c === cls).map(([, t]) => t);
  assert.deepEqual(of("prompt"), ["$ ", "$ ", "$ "], "a '# ' line inside the heredoc is not a prompt");
  assert.deepEqual(of("output"), ["3 notes.txt\n\n"], "output and the blank line after it");
  assert.equal(
    (await copied("console", text, true)).got,
    "cat <<'EOF' > notes.txt\nfirst\n\n# not a prompt\nEOF\nwc -l notes.txt\nls",
  );
});

test("copy without a clipboard (plain http): the code is selected and the key says so", async () => {
  const r = await copied("sh", "$ echo hi", false);
  assert.equal(r.got, null);
  assert.ok(r.selected, "the code is selected for a manual copy");
  assert.equal(r.label, "Selected");
  const ok = await copied("sh", "$ echo hi", true);
  assert.equal(ok.got, "echo hi");
  assert.equal(ok.label, "Copied");
});
