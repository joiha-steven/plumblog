// scripts/check-admin-css on planted files: the "two danger roles" rule in CSS and in markup.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, mkdirSync, rmSync, writeFileSync, appendFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const root = new URL("../../", import.meta.url).pathname;

/** Runs the check on a copy of the admin CSS with `css` appended to a page file and `ts` as a source file. */
function run({ css = "", ts = "" }) {
  const dir = mkdtempSync(join(tmpdir(), "admin-css-"));
  try {
    cpSync(join(root, "web/admin/css"), join(dir, "css"), { recursive: true });
    appendFileSync(join(dir, "css/pages/editor.css"), `\n${css}\n`);
    mkdirSync(join(dir, "src"));
    writeFileSync(join(dir, "src/planted.ts"), ts);
    const r = spawnSync(join(root, "scripts/check-admin-css"), [join(dir, "css")], { encoding: "utf8" });
    return { code: r.status, out: r.stdout + r.stderr };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test("the admin CSS as it is passes", () => {
  const r = run({});
  assert.equal(r.code, 0, r.out);
});

test("a .btn.danger rule indented inside @media is the allowed one, not a third style", () => {
  const r = run({ css: "@media (max-width: 599px) {\n  .btn.danger {\n    color: var(--st-err);\n  }\n}" });
  assert.doesNotMatch(r.out, /third danger style/, r.out);
});

test("a third danger style is refused, also in a selector over several lines, with its line", () => {
  const one = run({ css: ".x .btn.danger.big { color: var(--st-err); }" });
  assert.equal(one.code, 1);
  assert.match(one.out, /editor\.css:\d+: a third danger style in '\.x \.btn\.danger\.big'/);
  const multi = run({ css: ".big.danger,\n.y { color: var(--st-err); }" });
  assert.equal(multi.code, 1);
  assert.match(multi.out, /a third danger style in '\.big\.danger'/);
});

test("markup may name the two danger roles and known hooks only, reported by file and line", () => {
  assert.equal(run({ ts: 'h("button", { class: "btn danger" });\nh("button", { class: "btn quiet danger flush" });\nh("button", { class: "btn danger tok-revoke" });' }).code, 0);
  for (const bad of ['"btn quiet danger"', '"btn danger primary"', '"btn danger big-red"', "'danger'", "`btn danger ${x}`"]) {
    const r = run({ ts: `const a = 1;\nh("button", { class: ${bad} });` });
    assert.equal(r.code, 1, `${bad}: ${r.out}`);
    assert.match(r.out, /planted\.ts:2: danger class list/, bad);
  }
  // A selector string is not a class list.
  assert.equal(run({ ts: 'q(".tok button.danger");' }).code, 0);
});
