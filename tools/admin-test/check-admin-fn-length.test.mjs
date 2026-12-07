// scripts/check-admin-fn-length on planted sources: what counts as a function, its length, and
// the ratchet over the list file.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const root = new URL("../../", import.meta.url).pathname;
const script = join(root, "scripts/check-admin-fn-length");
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

/** Runs the check on a planted `src/` and list; returns exit code, output and the list after. */
function run(files, list, ...flags) {
  const dir = mkdtempSync(join(tmpdir(), "fn-length-"));
  try {
    mkdirSync(join(dir, "src"));
    for (const [name, text] of Object.entries(files)) writeFileSync(join(dir, "src", name), text);
    writeFileSync(join(dir, "list.txt"), list);
    const r = spawnSync(script, [join(dir, "src"), join(dir, "list.txt"), ...flags], { encoding: "utf8" });
    return { code: r.status, out: r.stdout + r.stderr, list: readFileSync(join(dir, "list.txt"), "utf8") };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

const fn = (name, inner) => `export function ${name}(): void {\n${body(inner)}\n}\n`;

test("the limit: 150 lines pass, 151 fail with the place and size", () => {
  assert.equal(run({ "a.ts": fn("ok", 148) }, "").code, 0);
  const r = run({ "a.ts": fn("big", 149) }, "");
  assert.equal(r.code, 1);
  assert.match(r.out, /a\.ts:1 big is 151 lines \(max 150\): split it/);
});

test("the ratchet: listed may stay, never grow; shrinking or passing needs the list lowered", () => {
  const list = "# why\n200 a.ts big\n";
  assert.equal(run({ "a.ts": fn("big", 198) }, list).code, 0);
  const grew = run({ "a.ts": fn("big", 199) }, list);
  assert.equal(grew.code, 1);
  assert.match(grew.out, /big grew to 201 lines \(listed 200\)/);
  const shrank = run({ "a.ts": fn("big", 180) }, list);
  assert.equal(shrank.code, 1);
  assert.match(shrank.out, /shrank to 182 \(listed 200\)/);
  const gone = run({ "a.ts": fn("big", 10) }, list);
  assert.equal(gone.code, 1);
  assert.match(gone.out, /no longer over 150 lines/);
});

test("--write lowers and drops entries, keeps comments, and never adds or raises", () => {
  const list = "# why\n200 a.ts big\n300 b.ts huge\n";
  const w = run({ "a.ts": fn("big", 180), "b.ts": fn("huge", 10) }, list, "--write");
  assert.equal(w.code, 0, w.out);
  assert.equal(w.list, "# why\n182 a.ts big\n");
  const add = run({ "a.ts": fn("big", 198), "c.ts": fn("fresh", 160) }, list, "--write");
  assert.equal(add.code, 1);
  assert.equal(add.list, list);
  const raise = run({ "a.ts": fn("big", 250), "b.ts": fn("huge", 298) }, list, "--write");
  assert.equal(raise.code, 1);
  assert.equal(raise.list, list);
});
