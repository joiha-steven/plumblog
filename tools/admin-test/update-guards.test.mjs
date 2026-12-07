// Settings > Update guards: the health probe, the cancel and roll back boundaries, an unsafe release, a failed run that holds its restore point.
import assert from "node:assert/strict";
import { test } from "node:test";
import { $, btn, clip, en, info, leaks, m, paste, PROBE, ready, runAt, SECRET, setup, settle, T, tick, updateBtn, visible, win, FLOW } from "./update-setup.mjs";

test("at health the browser probes the new version with the override header and the nonce, then sends next", async () => {
  const s = await ready();
  paste(s);
  updateBtn(s).click();
  await settle();
  await settle();
  const i = s.calls.findIndex((c) => c.path === PROBE.path);
  assert.ok(i > 0, "the probe was sent");
  const p = s.calls[i];
  assert.deepEqual([p.method, p.body, p.headers], ["POST", { nonce: PROBE.nonce }, { [PROBE.header]: PROBE.value }]);
  assert.equal(JSON.stringify(p).includes(SECRET), false, "the token does not go to the probe");
  assert.deepEqual([s.calls[i - 1].body.action, s.calls[i + 1].body.action], ["next", "next"]);
  assert.equal(s.calls.filter((c) => c.path === PROBE.path).length, 1);
  assert.match(s.box.textContent, new RegExp(T("done", { version: "0.1.2" })));
});

test("a refused or lost probe keeps the loop going; the step shows the try", async () => {
  const s = await ready({ refuseProbes: 2 });
  paste(s);
  updateBtn(s).click();
  await settle();
  await settle();
  await settle();
  assert.equal(s.calls.filter((c) => c.path === PROBE.path).length, 3, "two refusals, then the proof");
  assert.deepEqual(s.pauses, [2000, 2000], "no tight loop: a pause before every probe after the first");
  assert.match(s.box.textContent, new RegExp(T("done", { version: "0.1.2" })));
  const lost = await ready({ probeLost: true, i: info({ run: runAt(7, { detail: { health_tries: 2 } }) }) });
  assert.equal($(lost.box, ".upd-step").textContent, T("step_health_try", { n: 3 }));
  paste(lost);
  btn(lost.box, T("continue")).click();
  await settle();
  await settle();
  assert.equal(lost.calls.filter((c) => c.path === PROBE.path).length, 3, "a run found open at health probes before every next, until the server gives up");
  assert.equal(lost.runs()[0].body.action, "next");
  assert.equal(lost.box.textContent.includes(T("lost_live")), false, "a lost probe is not a lost connection");
  assert.match(lost.box.textContent, new RegExp(T("err_health_failed")));
  assert.ok(btn(lost.box, T("rollback")), "after the canary a failed health check offers Roll back");
});

test("Cancel is offered up to the restore point and hidden from the first migration on", async () => {
  const early = await ready({ i: info({ run: runAt(3) }) });
  assert.ok(visible(early.box, T("cancel")));
  const late = await ready({ i: info({ run: runAt(4) }) });
  assert.equal(visible(late.box, T("cancel")), undefined);
  assert.ok(btn(late.box, T("continue")));
});

test("Roll back is not offered before the canary, and is from the canary on", async () => {
  const before = await ready({ i: info({ run: runAt(5) }) });
  assert.equal(btn(before.box, T("rollback")), undefined);
  const at = await ready({ i: info({ run: runAt(6) }) });
  assert.ok(visible(at.box, T("rollback")));
  paste(at);
  btn(at.box, T("rollback")).click();
  await settle();
  assert.deepEqual(at.runs().at(-1).body, { action: "rollback", token: SECRET });
});

test("a release that failed its safety check says so once, links to the issues page and has no Update button", async () => {
  for (const error of ["signature_invalid", "hash_mismatch", "pack_invalid"]) {
    const s = await ready({ i: info({ error, available: false }) });
    assert.match(s.box.textContent, new RegExp(T("unsafe")));
    assert.equal($(s.box, 'a[href="https://github.com/joiha-steven/plumblog/issues"]').getAttribute("rel"), "noopener noreferrer");
    assert.equal(updateBtn(s), undefined);
    assert.equal($(s.box, "#upd-token"), null);
  }
  const worse = await ready({ i: info({ error: "pack_invalid", available: true }) });
  assert.equal(updateBtn(worse), undefined, "even if the status also says available");
});

test("a run that failed after the canary says to roll back first, with no Update button", async () => {
  const failed = runAt(7, { status: "failed", error: { code: "health_failed", step: "health", detail: "x" } });
  const s = await ready({ i: info({ run: failed }) });
  assert.match(s.box.textContent, new RegExp(T("rollback_first")));
  assert.ok(btn(s.box, T("rollback")));
  assert.equal(updateBtn(s), undefined);
  assert.equal(btn(s.box, T("start_again")), undefined);
  assert.equal(btn(s.box, T("dismiss")), undefined, "after the canary: roll back first, then clear");
});

test("a failed run with a restore point is shown on load with its command; clearing it asks, then dismisses and starts over", async () => {
  const early = runAt(4, { status: "failed", error: { code: "migration_failed", step: "migrate", detail: "x" } });
  const s = await ready({ i: info({ run: early }) });
  assert.equal($(s.box, 'input[aria-label="Database restore point"]').value, "blog rollback --db bm-0123");
  assert.equal(updateBtn(s), undefined, "no Update while the restore point is held");
  btn(s.box, T("dismiss")).click();
  await settle();
  const ask = document.querySelector(".pop, .confirm.inline");
  assert.match(ask.textContent, /restore point/);
  assert.equal(s.runs().length, 0, "nothing is sent before the answer");
  btn(ask, T("dismiss_confirm")).click();
  await settle();
  assert.deepEqual(s.runs().map((r) => r.body), [{ action: "dismiss" }]);
  assert.ok(updateBtn(s), "after clearing, the Update button is back");
  assert.equal($(s.box, 'input[aria-label="Database restore point"]'), null);
});

test("a rolled back run keeps its restore point until cleared", async () => {
  const s = await ready({ i: info({ run: runAt(7, { status: "rolled_back" }) }) });
  assert.ok($(s.box, 'input[aria-label="Database restore point"]'));
  assert.ok(btn(s.box, T("dismiss")));
  assert.equal(updateBtn(s), undefined);
});
