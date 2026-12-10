// The accessibility gate's rules (tools/worker-test/a11y-lib.mjs) without a browser: an allow entry
// needs a real why, a stale entry fails, and only serious and critical violations gate.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { allowProblems, gate } from "../worker-test/a11y-lib.mjs";

const good = { scope: "reader", page: "home", rule: "color-contrast", impact: "serious", why: "Accent on the tinted card is 4.3:1; removed when the card token moves." };
const row = (o) => ({ rule: "color-contrast", impact: "serious", help: "h", targets: ["a"], name: "home", where: "writer | light | 375", ...o });
const res = (...rows) => ({ rows, checked: 5, name: "home", where: "writer | light | 375" });

test("an entry without a why, or with a bad scope, is refused", () => {
  assert.deepEqual(allowProblems([good]), []);
  assert.match(allowProblems([{ ...good, why: "" }])[0], /why/);
  assert.match(allowProblems([{ ...good, why: "later" }])[0], /why/);
  assert.match(allowProblems([{ ...good, scope: "x" }])[0], /scope/);
  assert.match(allowProblems([{ ...good, rule: "" }])[0], /rule/);
  assert.match(allowProblems([{ ...good, impact: "moderate" }])[0], /impact/);
});

test("serious and critical gate, moderate and minor only print", () => {
  const g = gate("reader", []);
  g.add(res(row({ impact: "moderate", rule: "region" }), row({ impact: "minor", rule: "x" })));
  assert.equal(g.judge().ok, true);
  assert.match(g.judge().text, /moderate region \(not gated\)/);
  g.add(res(row({ impact: "critical", rule: "image-alt" })));
  assert.equal(g.judge().ok, false);
});

test("an allowed violation passes; an entry that matches nothing fails", () => {
  const g = gate("reader", [good]);
  g.add(res(row()));
  assert.equal(g.judge().ok, true);
  const stale = gate("reader", [good, { ...good, rule: "image-alt" }]);
  stale.add(res(row()));
  assert.equal(stale.judge().ok, false);
  assert.match(stale.judge().stale[0], /image-alt/);
  // An entry excuses its own impact only: the same rule turning critical fails.
  const worse = gate("reader", [good]);
  worse.add(res(row({ impact: "critical" })));
  assert.equal(worse.judge().ok, false);
  // Another scope's entries are not this run's to judge.
  assert.equal(gate("admin", [good]).judge().ok, true);
});

test("a page where axe judged no node fails, and the page count is exposed", () => {
  const g = gate("reader", []);
  g.add({ ...res(), checked: 0 });
  assert.equal(g.judge().ok, false);
  assert.equal(g.pages(), 1);
});

test("a frame axe could not scan fails the gate", () => {
  const g = gate("reader", []);
  g.add({ ...res(), problems: ["editor | frame pb-preview-1"] });
  assert.equal(g.judge().ok, false);
  assert.match(g.judge().failures[0], /pb-preview-1/);
});

test("scripts/check-a11y-allow shows a thrown import's own message, not a bad-entry one", () => {
  const dir = mkdtempSync(join(tmpdir(), "a11y-lib-"));
  try {
    writeFileSync(join(dir, "lib.mjs"), 'throw new Error("boom-cannot-load-axe");\n');
    const run = spawnSync("scripts/check-a11y-allow", { env: { ...process.env, A11Y_ALLOW_LIB: join(dir, "lib.mjs") }, encoding: "utf8" });
    assert.equal(run.status, 2);
    assert.match(run.stderr, /could not run: .*boom-cannot-load-axe/s);
    assert.doesNotMatch(run.stdout + run.stderr, /without a why/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
  // A good run is exit 0 and quiet.
  assert.equal(spawnSync("scripts/check-a11y-allow", { encoding: "utf8" }).status, 0);
});
