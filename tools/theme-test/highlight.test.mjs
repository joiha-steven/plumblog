// The spring theme's code highlighter on hostile input: every language, text never changed,
// work linear in the block size. Runs the real script against a tiny stand-in DOM.
//
// Wall time on a shared CI runner is a poor clock, so no test gates on a number of
// milliseconds. Linearity is shown two ways: the regex calls and characters matched (counted,
// so exact) grow in proportion to the input, and a large block's CPU time stays near that of the
// same text cut into 16 small blocks (`timed`), well under the 16x a quadratic scan would take.
// The absolute bound catches blowups.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const SRC = readFileSync(new URL("../../themes/spring/assets/highlight.js", import.meta.url), "utf8");
const LANGS = ["sh", "console", "js", "ts", "python", "rust", "go", "c", "html", "css", "json", "yaml", "toml", "sql", "markdown", "diff"];
const SMALL = 6_000;
const LARGE = 48_000; // under the script's 50,000 limit; 8x: linear work grows 8x, quadratic 64x
const TINY = 3_000; // the time ratio's small blocks: 16 of them hold LARGE's text
// Time ratio of equal text, one large block against 16 small ones: linear work is about 1 and a
// quadratic scan 16. A large block holds ~24,000 live tokens at once (a run of quotes), and the
// garbage collector makes it cost up to ~4x (1.4x with a bigger young heap, so it is GC, not the
// scan): 6 sits between. A real quadratic regex at 48,000 chars takes seconds, which the backstop
// catches by itself in every language.
const RATIO_MAX = 6;
// The time ratio costs ~2 s a language, so it runs on the rule sets most prone to backtracking:
// variable-length lookbehinds (css, yaml) and the regex literal and template string (js; ts shares
// its rules). The counts and the backstop run in every language.
const TIMED = new Set(["js", "css", "yaml"]);
const MIN_MS = 20; // both sides of a ratio run this long at least, so timer noise stays small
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

// Counted run: regex calls and matched chars are exact, the same every run.
function count(lang, text, lined = false) {
  const b = block(lang, text, lined);
  return { ...run([b], true), b };
}

// Best of two runs of `copies` blocks of the text in one run (each 20 ms or more): the minimum is
// the least noisy.
function best(lang, text, lined, copies) {
  let ms = Infinity;
  for (let k = 0; k < 2; k++) ms = Math.min(ms, run(Array.from({ length: copies }, () => block(lang, text, lined))).ms);
  return ms;
}

// Time one large block against 16 small ones of the same total length, both sides repeated
// until the small side (the cheaper one) takes MIN_MS, so the ratio measures work, not timer
// noise (a 2.6 ms run once read x32.7 on CI). Linear work gives about 1, quadratic 16.
function timed(lang, smallText, largeText, lined = false, one = run([block(lang, largeText, lined)]).ms) {
  const n = Math.round(largeText.length / smallText.length);
  // Under 1 ms the language left the text alone: fixed per-run cost is all a ratio would measure.
  if (one < 1) return { ratio: 0, msg: `large ${one.toFixed(2)} ms` };
  const few = run(Array.from({ length: n }, () => block(lang, smallText, lined))).ms;
  let c = Math.max(1, Math.ceil(MIN_MS / Math.max(few, 0.1)));
  let s = best(lang, smallText, lined, n * c);
  // One run can read slow, so a best of two may still fall short: size up once from it.
  if (s < MIN_MS) { c = Math.ceil(c * MIN_MS / Math.max(s, 0.1)); s = best(lang, smallText, lined, n * c); }
  const l = best(lang, largeText, lined, c);
  const ratio = l / s;
  if (ratio > worst.ratio) worst = { ratio, at: `${lang}, ${l.toFixed(1)} ms vs ${s.toFixed(1)} ms` };
  return { ratio, msg: `${c} x large ${l.toFixed(1)} ms, ${n * c} x small ${s.toFixed(1)} ms (x${ratio.toFixed(1)})` };
}

let worst = { ratio: 0 };
test.after?.(() => console.log(`worst time ratio: ${worst.ratio.toFixed(1)} (${worst.at}); linear is about 1, quadratic 16`));

for (const lang of LANGS) {
  test(`${lang}: hostile input costs work linear in its size and keeps the text`, () => {
    const small = CORPUS(SMALL);
    const large = CORPUS(LARGE);
    const tiny = CORPUS(TINY);
    for (const name of Object.keys(large)) {
      const at = `${lang} / ${name}`;
      const s = count(lang, small[name]);
      const l = count(lang, large[name]);
      // The script tries every rule at a position, so calls are a fixed multiple of the
      // text; a rescan from each position would add a factor of n. 8x input is 8x work;
      // the bound of 12 leaves room for the fixed cost of compiling the rules.
      assert.ok(l.calls < 12 * s.calls, `${at}: regex calls ${s.calls} -> ${l.calls}`);
      assert.ok(l.matched < 12 * Math.max(s.matched, SMALL), `${at}: matched chars ${s.matched} -> ${l.matched}`);
      if (l.b.code.out !== null) assert.equal(l.b.code.out, large[name], `${at}: text changed`);
      const ms = run([block(lang, large[name])]).ms;
      assert.ok(ms < BACKSTOP_MS, `${at}: ${ms.toFixed(0)} ms`);
      // Time inside one regex cannot be counted: `timed` compares equal amounts of text.
      if (TIMED.has(lang)) {
        const { ratio, msg } = timed(lang, tiny[name], large[name], false, ms);
        assert.ok(ratio < RATIO_MAX, `${at}: ${msg}`);
      }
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
// block (tokens that span lines included: block comments, heredocs, output) costs what 8 250-line
// blocks cost together, and keeps every line, text unchanged.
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
    const l = count(lang, text(2000), true);
    const { ratio, msg } = timed(lang, text(125), text(2000), true);
    assert.equal(l.b.code.out, text(2000), `${lang}: text changed`);
    assert.equal(l.b.code.lines.length, 2000, `${lang}: one span per line`);
    assert.ok(l.b.code.lines.every((t) => t.endsWith("\n") && t.indexOf("\n") === t.length - 1), `${lang}: a span holds exactly one line`);
    assert.ok(l.b.code.tokens.length > 0, `${lang}: tokens kept inside the lines`);
    assert.ok(ratio < RATIO_MAX, `${lang}: ${msg}`);
    const ms = run([block(lang, text(2000), true)]).ms;
    assert.ok(ms < BACKSTOP_MS, `${lang}: ${ms.toFixed(0)} ms`);
  }
});
