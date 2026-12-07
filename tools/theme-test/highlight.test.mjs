// The spring theme's code highlighter on hostile input: every language, text never changed,
// work linear in the block size. Runs the real script against a tiny stand-in DOM.
//
// Wall time on a shared CI runner is a poor clock, so no test gates on a number of
// milliseconds. Linearity is shown two ways: the regex calls and characters matched (counted,
// so exact) grow in proportion to the input, and the time of an 8x larger block (CPU time, not wall time) stays well
// under the 64x a quadratic scan would take. The absolute bound only catches blowups.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const SRC = readFileSync(new URL("../../themes/spring/assets/highlight.js", import.meta.url), "utf8");
const LANGS = ["sh", "console", "js", "ts", "python", "rust", "go", "c", "html", "css", "json", "yaml", "toml", "sql", "markdown", "diff"];
const SMALL = 6_000;
const LARGE = 48_000; // under the script's 50,000 limit; 8x: linear work grows 8x, quadratic 64x
const BACKSTOP_MS = 300; // laptop worst 23 ms, CI about 2.5x that: this is 5x CI-normal
const big = (s, n) => s.repeat(Math.ceil(n / s.length)).slice(0, n);

// Shapes that make backtracking regexes slow: unclosed openers, runs of brackets, long lines
// with no terminator, escapes, and the review's regex-literal case.
const CORPUS = (n) => ({
  "regex literal, [a] repeated": "x = /" + "[a]".repeat(Math.round(n / 1_600)) + "/ y",
  "[a] runs": big("[a]", n),
  "quotes": big("\"", n),
  "escaped quotes": big("\"\\\"", n),
  "single quotes": big("'", n),
  "backticks": big("`", n),
  "template opener": big("`${", n),
  "block comment openers": big("/* ", n),
  "html comment openers": big("<!-- ", n),
  "triple quotes": big("\"\"\" ", n),
  "raw string openers": big("r#\"r#\"", n),
  "brackets": big("[[[]", n),
  "slashes": big("/", n),
  "words without colon": big("a b ", n),
  "dotted run": big("a.", n),
  "dashed run": big("a-", n),
  "stars": big("*a ", n),
  "spaces then word": " ".repeat(n) + "a:",
  "long word": "a".repeat(n),
  "dollar braces": big("${", n),
  "lifetimes": big("'a ", n),
});

// Strings appended become text nodes, as in a real DOM; an element's text grows with what is
// appended to it (a line span holding its tokens).
const node = (n) => (typeof n === "string" ? { nodeType: 3, textContent: n } : n);
function element() {
  return {
    nodeType: 1, className: "", textContent: "", childNodes: [],
    append(...n) { for (const c of n.map(node)) { this.childNodes.push(c); this.textContent += c.textContent; } },
    cloneNode() { return Object.assign(element(), { className: this.className }); },
  };
}

function stubDom(blocks) {
  const frag = () => {
    const parts = [];
    return { parts, childNodes: parts, append: (...n) => parts.push(...n.map(node)) };
  };
  return {
    createDocumentFragment: frag,
    createElement: element,
    querySelectorAll: () => blocks,
    querySelector: () => null, // no .prose: the code-block keys (same file) stay out of the timing
  };
}

// `lined`: the renderer gave the block one .ln span per line (3+ lines), so painting re-cuts its
// tokens into fresh line spans.
function block(lang, text, lined = false) {
  const flat = (ps) => ps.flatMap((p) => (p.className === "ln" ? flat(p.childNodes) : [p]));
  const code = {
    textContent: text,
    out: null,
    querySelector: (sel) => (lined && sel === ":scope > .ln" ? {} : null),
    replaceChildren(f) {
      this.out = f.parts.map((p) => p.textContent).join("");
      this.lines = f.parts.filter((p) => p.className === "ln").map((p) => p.textContent);
      this.tokens = flat(f.parts).filter((p) => p.nodeType !== 3).map((p) => [p.className.slice(4), p.textContent]);
    },
  };
  return { dataset: { lang }, querySelector: () => code, code };
}

// Regex work the script does: every `exec` call and the characters those calls matched.
// Counting is exact, so it does not depend on how busy the machine is.
const realExec = RegExp.prototype.exec;
function run(blocks, count) {
  const work = { calls: 0, matched: 0 };
  // Counting slows every regex call, so timed runs go without it.
  if (count) {
    RegExp.prototype.exec = function (s) {
      const m = realExec.call(this, s);
      work.calls++;
      if (m) work.matched += m[0].length;
      return m;
    };
  }
  const t = process.cpuUsage();
  try {
    new Function("document", "console", SRC)(stubDom(blocks), { warn() {}, error() {} });
  } finally {
    RegExp.prototype.exec = realExec;
  }
  const used = process.cpuUsage(t); // CPU time: a busy machine descheduling us is not counted
  return { ms: (used.user + used.system) / 1000, ...work };
}

// Counts come from one run (they are the same every run); time is the best of seven, the
// minimum being the least noisy estimate.
function measure(lang, text, lined = false) {
  const b = block(lang, text, lined);
  const { calls, matched } = run([b], true);
  let ms = Infinity;
  for (let k = 0; k < 7; k++) ms = Math.min(ms, run([block(lang, text, lined)]).ms);
  return { ms, calls, matched, b };
}

let worst = { ratio: 0 };
test.after?.(() => console.log(`worst 8x time ratio: ${worst.ratio.toFixed(1)} (${worst.at}); linear is about 8, quadratic 64`));

for (const lang of LANGS) {
  test(`${lang}: hostile input costs work linear in its size and keeps the text`, () => {
    const small = CORPUS(SMALL);
    const large = CORPUS(LARGE);
    for (const name of Object.keys(large)) {
      const at = `${lang} / ${name}`;
      const s = measure(lang, small[name]);
      const l = measure(lang, large[name]);
      // The script tries every rule at a position, so calls are a fixed multiple of the
      // text; a rescan from each position would add a factor of n. 8x input is 8x work;
      // the bound of 12 leaves room for the fixed cost of compiling the rules.
      assert.ok(l.calls < 12 * s.calls, `${at}: regex calls ${s.calls} -> ${l.calls}`);
      assert.ok(l.matched < 12 * Math.max(s.matched, SMALL), `${at}: matched chars ${s.matched} -> ${l.matched}`);
      // Time inside one regex cannot be counted: compare the sizes with a wide bound (linear
      // 8x, quadratic 64x; up to 2.7x over linear seen under load, CPU time); the floor keeps timer
      // noise on tiny runs out.
      const ratio = l.ms / Math.max(s.ms, 2);
      if (ratio > worst.ratio) worst = { ratio, at };
      assert.ok(ratio < 32, `${at}: ${s.ms.toFixed(1)} ms -> ${l.ms.toFixed(1)} ms (x${ratio.toFixed(1)})`);
      assert.ok(l.ms < BACKSTOP_MS, `${at}: ${l.ms.toFixed(0)} ms`);
      if (l.b.code.out !== null) assert.equal(l.b.code.out, large[name], `${at}: text changed`);
    }
  });
}

test("a block named like an Object property does not stop later blocks", () => {
  const later = block("js", "const x = 1;");
  run([block("constructor", "x"), block("__proto__", "x"), block("toString", "x"), later]);
  assert.ok(later.code.out !== null, "the js block after them was highlighted");
});

test("a JS template literal holding a backtick in ${} is one string", () => {
  const b = block("js", "const s = `a ${f(`b`)} c`; x");
  run([b]);
  assert.deepEqual(b.code.tokens.find(([c]) => c === "string"), ["string", "`a ${f(`b`)} c`"]);
});

test("Rust block comments nest", () => {
  const b = block("rust", "/* a /* b */ still comment */ let x = 1;");
  run([b]);
  assert.deepEqual(b.code.tokens[0], ["comment", "/* a /* b */ still comment */"]);
  assert.deepEqual(b.code.tokens[1], ["keyword", "let"]);
});

// Numbered blocks: painting cuts the tokens again at every newline into line spans. A 2,000-line
// block (tokens that span lines included: block comments, heredocs, output) costs 8x a 250-line one
// and keeps every line, text unchanged.
test("line spans: a 2,000-line block is re-cut in linear time, one span per line, text unchanged", () => {
  const unit = {
    js: "const x = `a ${b}`; /* two\n lines */ f(1);\n",
    console: "$ cat <<EOF > f\nbody\nEOF\nok\n",
    python: "def f(x):\n    return \"\"\"doc\n  more\"\"\"\n",
    diff: "@@ -1 +1 @@\n-old\n+new\n",
  };
  for (const [lang, u] of Object.entries(unit)) {
    const per = u.split("\n").length - 1;
    const text = (lines) => u.repeat(Math.ceil(lines / per)).split("\n").slice(0, lines).join("\n") + "\n";
    const s = measure(lang, text(250), true);
    const l = measure(lang, text(2000), true);
    assert.equal(l.b.code.out, text(2000), `${lang}: text changed`);
    assert.equal(l.b.code.lines.length, 2000, `${lang}: one span per line`);
    assert.ok(l.b.code.lines.every((t) => t.endsWith("\n") && t.indexOf("\n") === t.length - 1), `${lang}: a span holds exactly one line`);
    assert.ok(l.b.code.tokens.length > 0, `${lang}: tokens kept inside the lines`);
    const ratio = l.ms / Math.max(s.ms, 2);
    assert.ok(ratio < 32, `${lang}: ${s.ms.toFixed(1)} ms -> ${l.ms.toFixed(1)} ms (x${ratio.toFixed(1)})`);
    assert.ok(l.ms < BACKSTOP_MS, `${lang}: ${l.ms.toFixed(0)} ms`);
  }
});
