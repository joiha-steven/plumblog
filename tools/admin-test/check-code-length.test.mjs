// scripts/check-code-length on planted sources: what counts as a function and as a production
// file, their length, and the ratchet over the list file.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";

const root = new URL("../../", import.meta.url).pathname;
const script = join(root, "scripts/check-code-length");
const { functions } = createRequire(import.meta.url)(script);

/** `n` lines of body. */
const body = (n) => Array.from({ length: n }, (_, i) => `  x${i}();`).join("\n");
/** Each found function as `name:lines`. */
const found = (src) => functions(src).map((f) => `${f.name}:${f.lines}`);

test("functions: declarations, arrows, methods and callbacks, with their lines", () => {
  const src = [
    "export function a(x: { n: number; m: string }, y = 1): { ok: boolean } {", // 1
    "  const s = `${ { b: 1 }.b } }`;", // braces in a template and its hole
    "  const r = /\\{[}]/g;", // braces in a regex
    "  // a } in a comment",
    "  return { ok: s !== '}' && r.test('{') };",
    "}", // 6
    "const b = async (v: number): Promise<void> => {", // 7
    "  el.addEventListener('click', () => {", // 8
    "    if (v) {",
    "    } else {",
    "    }",
    "  });", // 12
    "  el.addEventListener('keyup', () => {", // 13
    "  });", // 14
    "};", // 15
    "class C {",
    "  private go(a: string): void {", // 17
    "    for (const z of [a]) {",
    "    }",
    "  }", // 20
    "}",
    "const o = { k: 1, m() {", // 22
    "} };", // 23
  ].join("\n");
  assert.deepEqual(found(src), [
    "a:6",
    "b:9",
    "b>addEventListener:5",
    "b>addEventListener#2:2",
    "go:4",
    "m:2",
  ]);
});

/**
 * Runs the check on a planted repo (`files` by path) and list; `{dir}` in a flag is the repo.
 * Returns exit code, output and the list after.
 */
function run(files, list, ...flags) {
  // Planted repos are not git repositories: run as a local check (CI fails closed without
  // origin/main, which its own test covers), whether or not these tests run in CI.
  return runEnv({ ...process.env, CI: "" }, files, list, ...flags);
}

/** `run` with its own environment for the script. */
function runEnv(env, files, list, ...flags) {
  const dir = mkdtempSync(join(tmpdir(), "code-length-"));
  try {
    for (const [path, text] of Object.entries(files)) {
      mkdirSync(dirname(join(dir, path)), { recursive: true });
      writeFileSync(join(dir, path), text);
    }
    writeFileSync(join(dir, "list.txt"), list);
    const args = flags.map((f) => f.replace("{dir}", dir));
    const r = spawnSync(script, ["--root", dir, "--list", join(dir, "list.txt"), ...args], { encoding: "utf8", env });
    return { code: r.status, out: r.stdout + r.stderr, list: readFileSync(join(dir, "list.txt"), "utf8") };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

const A = "web/admin/src/a.ts";
const B = "web/admin/src/b.ts";
const C = "web/admin/src/c.ts";
const fn = (name, inner) => `export function ${name}(): void {\n${body(inner)}\n}\n`;

test("the limit: 150 lines pass, 151 fail with the place and size", () => {
  assert.equal(run({ [A]: fn("ok", 148) }, "").code, 0);
  const r = run({ [A]: fn("big", 149) }, "");
  assert.equal(r.code, 1);
  assert.match(r.out, /a\.ts:1 big: function is 151 lines \(max 150\): split it/);
});

test("the ratchet: listed may stay, never grow; shrinking or passing needs the list lowered", () => {
  const list = `# why\n200 ${A} big\n`;
  assert.equal(run({ [A]: fn("big", 198) }, list).code, 0);
  const grew = run({ [A]: fn("big", 199) }, list);
  assert.equal(grew.code, 1);
  assert.match(grew.out, /big: function grew to 201 lines \(listed 200\)/);
  const shrank = run({ [A]: fn("big", 180) }, list);
  assert.equal(shrank.code, 1);
  assert.match(shrank.out, /shrank to 182 \(listed 200\)/);
  const gone = run({ [A]: fn("big", 10) }, list);
  assert.equal(gone.code, 1);
  assert.match(gone.out, /no longer over its limit/);
});

test("--write lowers and drops entries, keeps comments, and never adds or raises", () => {
  const list = `# why\n200 ${A} big\n300 ${B} huge\n`;
  const w = run({ [A]: fn("big", 180), [B]: fn("huge", 10) }, list, "--write");
  assert.equal(w.code, 0, w.out);
  assert.equal(w.list, `# why\n182 ${A} big\n`);
  const add = run({ [A]: fn("big", 198), [C]: fn("fresh", 160) }, list, "--write");
  assert.equal(add.code, 1);
  assert.equal(add.list, list);
  const raise = run({ [A]: fn("big", 250), [B]: fn("huge", 298) }, list, "--write");
  assert.equal(raise.code, 1);
  assert.equal(raise.list, list);
});

/** A Rust file of `n` production lines, then `tail`. */
const rs = (n, tail = "") => `${Array.from({ length: n }, (_, i) => `fn f${i}() {}`).join("\n")}\n${tail}`;
const tests = `#[cfg(test)]\nmod tests {\n${body(900)}\n}\n`;

test("files: production Rust and TS over 800 lines fail; tests and generated files do not count", () => {
  assert.equal(run({ "crates/x/src/ok.rs": rs(800) }, "").code, 0);
  const big = run({ "crates/x/src/big.rs": rs(801) }, "");
  assert.equal(big.code, 1);
  assert.match(big.out, /crates\/x\/src\/big\.rs: file is 801 lines \(max 800\): split it/);
  const ts = run({ [A]: `${body(801)}\n` }, "");
  assert.match(ts.out, /web\/admin\/src\/a\.ts: file is 801 lines/);
  const notCounted = {
    "crates/x/src/inline.rs": rs(700, tests),
    "crates/x/tests/t.rs": rs(900),
    "crates/x/src/a_tests.rs": rs(900),
    "crates/x/src/reader_tests/b.rs": rs(900),
    "crates/store/src/contract/c.rs": rs(900),
    "web/admin/src/api/model.gen.ts": `${body(900)}\n`,
    "tools/x.mjs": `${body(900)}\n`,
  };
  const r = run(notCounted, "");
  assert.equal(r.code, 0, r.out);
});

test("files: the ratchet holds file entries too", () => {
  const list = "900 crates/x/src/big.rs\n";
  assert.equal(run({ "crates/x/src/big.rs": rs(900) }, list).code, 0);
  assert.match(run({ "crates/x/src/big.rs": rs(901) }, list).out, /file grew to 901 lines \(listed 900\)/);
  const w = run({ "crates/x/src/big.rs": rs(850) }, list, "--write");
  assert.equal(w.list, "850 crates/x/src/big.rs\n");
});

test("files: only a `mod x {` test module is left out; `mod x;` and code after it count", () => {
  const lineMod = `#[cfg(test)]\nmod upkeep_tests;\n${rs(799)}`;
  assert.match(run({ "crates/x/src/a.rs": lineMod }, "").out, /a\.rs: file is 801 lines/);
  // Braces in strings, raw strings, chars and comments do not end the module early.
  const tricky = `#[cfg(test)]\nmod tests {\n    const A: &str = "}";\n    const B: &str = r#"}}"#;\n    const C: char = '}';\n    // }\n    fn f<'a>(x: &'a str) -> &'a str { x }\n${body(900)}\n}\n`;
  assert.equal(run({ "crates/x/src/b.rs": rs(700, tricky) }, "").code, 0);
  // A test module in the middle: the code after it counts.
  const middle = `${rs(400)}#[cfg(test)]\nmod t {\n${body(300)}\n}\n${rs(401)}`;
  assert.match(run({ "crates/x/src/c.rs": middle }, "").out, /c\.rs: file is 801 lines/);
});

test("functions: object methods in any argument, object return types, expression-body arrows", () => {
  const b = body(10);
  assert.deepEqual(found(`mount(el, {\n  onSave() {\n${b}\n  },\n});`), ["onSave:12"]);
  assert.deepEqual(found(`mount({\n  onSave() {\n${b}\n  },\n});`), ["onSave:12"]);
  assert.deepEqual(found(`class A {\n  foo(): { a: number } {\n${b}\n    return { a: 1 };\n  }\n}`), ["foo:13"]);
  assert.deepEqual(found(`const f = () => ({\n${b.replace(/\(\);/g, ": 1,")}\n});`), ["f:12"]);
  assert.deepEqual(found("const v = (x: number) => html`\n<p>${x}</p>\n<b>${ {a: 1}.a }</b>\n`;\nconst w = () => 1;"), ["v:4"]);
});

test("a raise above main's list needs a `# why:` line right above it", () => {
  const files = { [A]: fn("big", 208), "base.txt": `200 ${A} big\n` };
  const base = ["--base", "{dir}/base.txt"];
  const raised = run(files, `210 ${A} big\n`, ...base);
  assert.equal(raised.code, 1);
  assert.match(raised.out, /listed 210, above main's 200: put a "# why: <reason>" line directly above it/);
  assert.equal(run(files, `# why: the new form needs it\n210 ${A} big\n`, ...base).code, 0);
  // A new entry is a raise from nothing.
  const fresh = { [A]: fn("big", 208), "base.txt": "" };
  assert.match(run(fresh, `210 ${A} big\n`, ...base).out, /above main's \(none\)/);
  // An empty reason is no reason.
  assert.equal(run(files, `# why:\n210 ${A} big\n`, ...base).code, 1);
  assert.equal(run(files, `# why:   \n210 ${A} big\n`, ...base).code, 1);
  // Equal to main, or lowered: no reason needed.
  assert.equal(run({ [A]: fn("big", 208), "base.txt": `210 ${A} big\n` }, `210 ${A} big\n`, ...base).code, 0);
});

test("fails closed: an unreadable --base, or no origin/main in CI", () => {
  const files = { "crates/x/src/new.rs": rs(900) };
  const list = "# why: planted\n900 crates/x/src/new.rs\n";
  const missing = run(files, list, "--base", "{dir}/nonexistent");
  assert.equal(missing.code, 1);
  assert.match(missing.out, /cannot read --base/);
  // The planted repo is not a git repository, so it has no origin/main.
  const env = { ...process.env, CI: "1" };
  const ci = runEnv(env, files, list);
  assert.equal(ci.code, 1);
  assert.match(ci.out, /no origin\/main to compare the list with/);
  const local = runEnv({ ...process.env, CI: "" }, files, list);
  assert.equal(local.code, 0, local.out);
  assert.match(local.out, /note: no origin\/main here/);
});
