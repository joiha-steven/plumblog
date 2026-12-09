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

test("the ratchet: listed may stay or shrink (a note with the batch command), never grow", () => {
  const list = `# why\n200 ${A} big\n`;
  const same = run({ [A]: fn("big", 198) }, list);
  assert.equal(same.code, 0);
  assert.doesNotMatch(same.out, /NOTE/);
  const grew = run({ [A]: fn("big", 199) }, list);
  assert.equal(grew.code, 1);
  assert.match(grew.out, /big: function grew to 201 lines \(listed 200\)/);
  const shrank = run({ [A]: fn("big", 180) }, list);
  assert.equal(shrank.code, 0, shrank.out);
  assert.match(shrank.out, /NOTE stale list entries \(1\); .*scripts\/check-code-length --write/);
  assert.match(shrank.out, /shrank to 182 \(listed 200\)/);
  assert.equal(shrank.list, list);
  const gone = run({ [A]: fn("big", 10) }, list);
  assert.equal(gone.code, 0, gone.out);
  assert.match(gone.out, /no longer over its limit/);
  // The slack is bounded: a shrunk entry may regrow to its number, not past it.
  assert.equal(run({ [A]: fn("big", 198) }, list).code, 0);
  assert.equal(run({ [A]: fn("big", 199) }, list).code, 1);
  // A stale entry does not hide a real failure next to it.
  const both = run({ [A]: fn("big", 180), [C]: fn("fresh", 160) }, list);
  assert.equal(both.code, 1);
  assert.match(both.out, /fresh: function is 162 lines/);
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
    // Test-named files count as tests when their module is declared for tests (issue #478).
    "crates/x/src/lib.rs": "#[cfg(test)]\nmod a_tests;\n#[cfg(test)]\nmod reader_tests;\n",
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

// #494: a PR branched before main lowered a line, and never touched it, is not raising it.
test("raises are judged against main's list at the branch point, not main's tip", () => {
  const dir = mkdtempSync(join(tmpdir(), "code-length-git-"));
  const sh = (...args) => {
    const r = spawnSync("git", ["-C", dir, ...args], { encoding: "utf8" });
    assert.equal(r.status, 0, r.stderr);
  };
  const put = (path, text) => {
    mkdirSync(dirname(join(dir, path)), { recursive: true });
    writeFileSync(join(dir, path), text);
  };
  const commit = (msg) => {
    sh("add", "-A");
    sh("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--no-verify", "-m", msg);
  };
  const check = () => {
    const r = spawnSync(script, ["--root", dir], { encoding: "utf8", env: { ...process.env, CI: "1" } });
    return { code: r.status, out: r.stdout + r.stderr };
  };
  try {
    sh("init", "-q", "-b", "main");
    put("crates/x/src/big.rs", rs(850));
    put("tools/code-length.txt", "# why: planted\n900 crates/x/src/big.rs\n");
    commit("base");
    sh("branch", "pr");
    // Main shrinks the file and lowers its line after the branch point.
    put("crates/x/src/big.rs", rs(820));
    put("tools/code-length.txt", "# why: planted\n820 crates/x/src/big.rs\n");
    commit("main lowers");
    sh("update-ref", "refs/remotes/origin/main", "main");
    sh("checkout", "-q", "pr");
    put("guides/x.md", "a guide\n");
    commit("pr: a guide only");
    const untouched = check();
    assert.equal(untouched.code, 0, untouched.out);
    // The PR raising the line itself still needs its reason.
    put("crates/x/src/big.rs", rs(950));
    put("tools/code-length.txt", "# planted\n950 crates/x/src/big.rs\n");
    commit("pr: raise");
    const raised = check();
    assert.equal(raised.code, 1);
    assert.match(raised.out, /listed 950, above main's 900: put a "# why: <reason>" line/);
    // No common ancestor with main in CI: fail closed.
    sh("checkout", "-q", "--orphan", "lone");
    commit("unrelated");
    const lone = check();
    assert.equal(lone.code, 1);
    assert.match(lone.out, /no common ancestor of HEAD and origin\/main/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

// Issue #478: forms the first scanner missed.
test("functions: decorated, computed and string-named methods; regex after `)` and `}`", () => {
  const b = body(10);
  assert.deepEqual(found(`class A {\n  @dec({ a: 1 })\n  m() {\n${b}\n  }\n}`), ["m:13"]);
  assert.deepEqual(found(`class A {\n  [Symbol.iterator]() {\n${b}\n  }\n}`), ["[Symbol.iterator]:12"]);
  assert.deepEqual(found(`const o = {\n  "foo-bar"() {\n${b}\n  },\n};`), ["foo-bar:12"]);
  // A brace inside a regex must not end the function.
  assert.deepEqual(found(`function r() {\n  if (a) /}/.test(x);\n${b}\n}`), ["r:13"]);
  assert.deepEqual(found(`function r() {\n  if (a) {\n  }\n  /}/.test(x);\n${b}\n}`), ["r:15"]);
  // Division after a value's `)` stays division.
  assert.deepEqual(found(`function d() {\n  const z = (a + b) / 2 / c;\n${b}\n}`), ["d:13"]);
});

test("functions: typed and curried arrows count once; names from assignments", () => {
  const b = body(10);
  assert.deepEqual(found(`const f: (x: number) => void = (x) => {\n${b}\n};`), ["f:12"]);
  assert.deepEqual(found(`const f = (a) => (b) => {\n${b}\n};`), ["f:12"]);
  assert.deepEqual(found(`const o = {\n  foo: function () {\n${b}\n  },\n};`), ["foo:12"]);
  assert.deepEqual(found(`export const g = async function* () {\n${b}\n};`), ["g:12"]);
  assert.deepEqual(found(`const h = ok ? () => {\n${b}\n} : null;`), ["h:12"]);
});

// `function f(): () => Promise<boolean> {` was read as an arrow running to the end of the file (2026-12-09).
test("functions: a return type that is a function type is not an arrow", () => {
  const b = body(10);
  const after = `\nexport function next() {\n${b}\n}\n`;
  assert.deepEqual(found(`function f(api: Api): () => Promise<boolean> {\n${b}\n}${after}`), ["f:12", "next:12"]);
  assert.deepEqual(found(`const o = {\n  get(): (x: number) => void {\n${b}\n  },\n};${after}`), ["get:12", "next:12"]);
  assert.deepEqual(found(`export async function g(): Promise<() => void> {\n${b}\n}${after}`), ["g:12", "next:12"]);
  assert.deepEqual(found(`const p = {\n  get<T>(): () => T {\n${b}\n  },\n};${after}`), ["get:12", "next:12"], "a generic method");
  assert.deepEqual(found(`class C {\n  #get(): () => void {\n${b}\n  }\n}${after}`), ["get:12", "next:12"], "a private method");
  assert.deepEqual(found(`const n = {\n  get<T extends A<B>>(): () => T {\n${b}\n  },\n};${after}`), ["get:12", "next:12"], "a nested generic, function return type");
  assert.deepEqual(found(`class D {\n  run<T extends Map<K, V>>(x: T) {\n${b}\n  }\n}${after}`), ["run:12", "next:12"], "a nested generic method is counted");
  // Known gap: generics nested two levels deep (`<T extends A<B<C>>>`) are not read as a method head.
  // A ternary that ends in an arrow is still an arrow.
  assert.deepEqual(found(`const h = ok ? f(a) : () => {\n${b}\n};`), ["h:12"]);
});

test("rust test modules: all(test, ..), same line, brace on the next line, raw C strings, pub(in ..)", () => {
  const cases = {
    "all.rs": `#[cfg(all(test, feature = "x"))]\nmod t {\n${body(900)}\n}\n`,
    "same.rs": `#[cfg(test)] mod t {\n${body(900)}\n}\n`,
    "next.rs": `#[cfg(test)]\nmod t\n{\n${body(900)}\n}\n`,
    "cstr.rs": `#[cfg(test)]\nmod t {\n    const B: &CStr = cr#"a"b}"#;\n${body(900)}\n}\n`,
    "pubin.rs": `#[cfg(test)]\npub(in crate::d1) mod plans {\n${body(900)}\n}\n`,
  };
  for (const [name, text] of Object.entries(cases)) {
    const r = run({ [`crates/x/src/${name}`]: rs(700, text) }, "");
    assert.equal(r.code, 0, `${name}: ${r.out}`);
  }
  // Not test-only: `not(test)`, `any(test, ..)`, and code after the closing brace on its line.
  assert.equal(run({ "crates/x/src/not.rs": rs(700, `#[cfg(not(test))]\nmod t {\n${body(200)}\n}\n`) }, "").code, 1);
  assert.equal(run({ "crates/x/src/any.rs": rs(700, `#[cfg(any(test, feature = "x"))]\nmod t {\n${body(200)}\n}\n`) }, "").code, 1);
  const after = `${rs(795)}#[cfg(test)]\nmod t {\n${body(50)}\n} fn sneaky() {}\n${rs(5)}`;
  assert.match(run({ "crates/x/src/after.rs": after }, "").out, /after\.rs: file is 801 lines/);
});

test("rust test files: left out only when their module is declared for tests", () => {
  const big = rs(900);
  const lib = (decl) => ({ "crates/x/src/lib.rs": `${decl}\n`, "crates/x/src/foo_tests.rs": big });
  assert.match(run(lib("mod foo_tests;"), "").out, /foo_tests\.rs: file is 900 lines/);
  assert.equal(run(lib("#[cfg(test)]\nmod foo_tests;"), "").code, 0);
  assert.equal(run(lib('#[cfg(feature = "contract-tests")]\nmod foo_tests;'), "").code, 0);
  // A folder of tests, declared in the parent's mod.rs.
  const dir = {
    "crates/x/src/pages/mod.rs": "#[cfg(test)]\nmod page_tests;\n",
    "crates/x/src/pages/page_tests/a.rs": big,
  };
  assert.equal(run(dir, "").code, 0);
  dir["crates/x/src/pages/mod.rs"] = "mod page_tests;\n";
  assert.match(run(dir, "").out, /page_tests\/a\.rs: file is 900 lines/);
});
