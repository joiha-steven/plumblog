// The accessibility gate's rules (tools/worker-test/a11y-lib.mjs) without a browser: an allow entry
// needs a real why, a stale entry fails, and only serious and critical violations gate.
import assert from "node:assert/strict";
import { test } from "node:test";
import { allowProblems, gate } from "../worker-test/a11y-lib.mjs";

const good = { scope: "reader", page: "home", rule: "color-contrast", why: "Accent on the tinted card is 4.3:1; removed when the card token moves." };
const row = (o) => ({ rule: "color-contrast", impact: "serious", help: "h", targets: ["a"], name: "home", where: "writer | light | 375", ...o });

test("an entry without a why, or with a bad scope, is refused", () => {
  assert.deepEqual(allowProblems([good]), []);
  assert.match(allowProblems([{ ...good, why: "" }])[0], /why/);
  assert.match(allowProblems([{ ...good, why: "later" }])[0], /why/);
  assert.match(allowProblems([{ ...good, scope: "x" }])[0], /scope/);
  assert.match(allowProblems([{ ...good, rule: "" }])[0], /rule/);
});

test("serious and critical gate, moderate and minor only print", () => {
  const g = gate("reader", []);
  g.add([row({ impact: "moderate", rule: "region" }), row({ impact: "minor", rule: "x" })]);
  assert.equal(g.judge().ok, true);
  assert.match(g.judge().text, /moderate region \(not gated\)/);
  g.add([row({ impact: "critical", rule: "image-alt" })]);
  assert.equal(g.judge().ok, false);
});

test("an allowed violation passes; an entry that matches nothing fails", () => {
  const g = gate("reader", [good]);
  g.add([row()]);
  assert.equal(g.judge().ok, true);
  const stale = gate("reader", [good, { ...good, rule: "image-alt" }]);
  stale.add([row()]);
  assert.equal(stale.judge().ok, false);
  assert.match(stale.judge().stale[0], /image-alt/);
  // Another scope's entries are not this run's to judge.
  assert.equal(gate("admin", [good]).judge().ok, true);
});
