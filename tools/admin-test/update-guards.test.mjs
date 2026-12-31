// Settings > Update guards: the health probe, the cancel and roll back boundaries, an unsafe release, a failed run that holds its restore point.
import assert from "node:assert/strict";
import { test } from "node:test";
import { $, btn, clip, confirmIt, en, info, leaks, m, paste, PROBE, ready, runAt, SECRET, setup, settle, T, tick, updateBtn, visible, win, FLOW } from "./update-setup.mjs";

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
  assert.deepEqual(s.calls[i + 1].body.seen, { status: 200, version: null }, "next carries what the probe got back");
  assert.equal(s.calls.filter((c) => c.path === PROBE.path).length, 1);
  assert.match(s.box.textContent, new RegExp(T("done", { version: "0.1.2" })));
});

test("a refused or lost probe keeps the loop going; the step shows the seconds; no proof in time rolls back", async () => {
  const s = await ready({ refuseProbes: 2 });
  paste(s);
  updateBtn(s).click();
  await settle();
  await settle();
  await settle();
  assert.equal(s.calls.filter((c) => c.path === PROBE.path).length, 3, "two refusals, then the proof");
  assert.deepEqual(s.pauses, [3000, 3000], "no tight loop: a pause before every probe after the first");
  const sent = s.runs().map((c) => c.body.seen).filter(Boolean);
  assert.deepEqual(sent.slice(0, 2), [{ status: 409, version: "v-old" }, { status: 409, version: "v-old" }], "the old version's refusals go to the server as seen");
  assert.match(s.box.textContent, new RegExp(T("done", { version: "0.1.2" })));
  const lost = await ready({ probeLost: true, i: info({ run: runAt(7, { detail: { health_tries: 2, health_ms: 25_400 } }) }) });
  assert.equal($(lost.box, ".upd-step").textContent, T("step_health_wait", { s: 25 }));
  paste(lost);
  btn(lost.box, T("continue")).click();
  await settle();
  await settle();
  assert.equal(lost.calls.filter((c) => c.path === PROBE.path).length, 3, "a run found open at health probes before every next, until the server gives up");
  assert.equal(lost.runs()[0].body.action, "next");
  assert.deepEqual(lost.runs()[1].body.seen, { status: null, version: null }, "no answer is sent as nulls");
  assert.equal(lost.box.textContent.includes(T("lost_live")), false, "a lost probe is not a lost connection");
  assert.ok(lost.box.textContent.includes(T("rolled_back_timeout", { version: "0.1.1" })), lost.box.textContent);
  assert.ok(!btn(lost.box, T("rollback")), "already rolled back: nothing to roll back");
  assert.ok(btn(lost.box, T("dismiss")), "the restore point is shown until the owner dismisses it");
});

test("the new version's own server error goes to the server, which rolls back at once", async () => {
  const s = await ready({ probeBroken: true, i: info({ run: runAt(7) }) });
  paste(s);
  btn(s.box, T("continue")).click();
  await settle();
  await settle();
  assert.equal(s.calls.filter((c) => c.path === PROBE.path).length, 1, "one probe was enough");
  assert.deepEqual(s.runs()[0].body.seen, { status: 500, version: "v-new" });
  assert.ok(s.box.textContent.includes(T("rolled_back_failed", { version: "0.1.1" })), s.box.textContent);
  assert.ok(!btn(s.box, T("rollback")), "already rolled back");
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
    assert.equal($(s.box, ".upd-none").hidden, false, "no button uses a token");
  }
  const worse = await ready({ i: info({ error: "pack_invalid", available: true }) });
  assert.equal(updateBtn(worse), undefined, "even if the status also says available");
});

test("a run that failed after the canary says to roll back first, with no Update button", async () => {
  const failed = runAt(7, { status: "failed", error: { code: "health_failed", step: "health", detail: "x" } });
  const s = await ready({ i: info({ run: failed }) });
  assert.match(s.box.textContent, /Roll back to stay on 0\.1\.1/);
  assert.equal(s.box.textContent.includes("Roll back first"), false);
  assert.ok(btn(s.box, T("rollback")));
  assert.equal(updateBtn(s), undefined);
  assert.equal(btn(s.box, T("start_again")), undefined);
  assert.equal(btn(s.box, T("dismiss")), undefined, "after the canary: roll back first, then clear");
});

test("Stop this update shows only on a stalled run; it needs no token and ends on the restore point", async () => {
  const fresh = await ready({ i: info({ run: runAt(5) }) });
  assert.equal(btn(fresh.box, T("abandon")), undefined, "a run that still moves is continued, not stopped");
  assert.ok(!fresh.box.textContent.includes(T("abandon_hint")));
  const s = await ready({ i: info({ run: runAt(5, { can_abandon: true }) }) });
  assert.ok(s.box.textContent.includes(T("abandon_hint")), "says what stopping keeps before offering it");
  assert.ok(btn(s.box, T("continue")), "Continue stays");
  btn(s.box, T("abandon")).click();
  await settle();
  assert.deepEqual(s.runs().map((r) => r.body), [{ action: "abandon" }], "no token goes with it");
  assert.match(s.box.textContent, new RegExp(T("err_stalled")));
  assert.equal($(s.box, 'input[aria-label="Database restore point"]').value, "blog rollback --db bm-0123 --yes");
  assert.ok(btn(s.box, T("dismiss")), "Done, start over");
  assert.equal(btn(s.box, T("abandon")), undefined);
  const stuck = await ready({ i: info({ run: runAt(5) }), busyNext: true });
  paste(stuck);
  btn(stuck.box, T("continue")).click();
  await settle();
  await settle();
  assert.ok(btn(stuck.box, T("abandon")), "a refused Continue reads the run again and offers Stop without a reload");
  const off = await ready({ i: info({ run: runAt(5, { can_abandon: true }) }), offline: true });
  assert.equal(btn(off.box, T("abandon")).disabled, true, "offline: nothing can be sent");
});

test("a failed run with a restore point is shown on load with its command; clearing it asks, then dismisses and starts over", async () => {
  // An earlier migration of this run was applied, then a later one failed: the restore point is worth showing.
  const early = runAt(4, { status: "failed", migrated: true, error: { code: "migration_failed", step: "migrate", detail: "x" } });
  const s = await ready({ i: info({ run: early }) });
  assert.equal($(s.box, 'input[aria-label="Database restore point"]').value, "blog rollback --db bm-0123 --yes");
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

test("rollback_first: a refused start and a refused token change each say so in their own sentence", async () => {
  const s = await ready({ refuse: "update.rollback_first" });
  paste(s);
  updateBtn(s).click();
  await settle();
  assert.match(s.box.textContent, new RegExp(T("err_rollback_first").replace(/[.?]/g, "\\$&")));
  assert.doesNotMatch(s.box.textContent, /update\.rollback_first/, "the code is not the message");
  const t = await ready({ refuse: "update.rollback_first", i: info({ remember_token: true }) });
  btn(t.box, T("forget")).click();
  await settle();
  await confirmIt();
  // Said in the confirm pop, which stays open: nothing changed.
  assert.match(document.querySelector("form.reauth-pop .auth-alert").textContent, new RegExp(T("token_rollback_first").replace(/[.?]/g, "\\$&")));
  assert.match(t.box.textContent, new RegExp(T("remembered")), "the token is still remembered");
});

test("newest_not_live: a refused token change names the version nobody deployed, not a failed update", async () => {
  const s = await ready({ refuse: "update.newest_not_live", i: info({ remember_token: true }) });
  btn(s.box, T("forget")).click();
  await settle();
  await confirmIt();
  const said = document.querySelector("form.reauth-pop .auth-alert").textContent;
  assert.ok(said.includes(T("err_not_live")), said);
});

test("Allow updates from the admin: off hides the token and the start button and says why; the switch saves alone", async () => {
  const s = await ready({ i: info({ admin_updates: false }) });
  const sw = $(s.box, "#upd-allow");
  assert.equal(sw.checked, false);
  assert.ok(s.box.textContent.includes(T("admin_label")) && s.box.textContent.includes(T("admin_off")), s.box.textContent);
  assert.equal(updateBtn(s), undefined, "no start button while off");
  assert.equal($(s.box, ".upd-none").hidden, false, "off: the token panel only speaks of keeping one");
  assert.ok(s.box.textContent.includes("0.1.2"), "the release and its notes are still shown");
  sw.click();
  await settle();
  assert.deepEqual(s.calls.filter((c) => c.method === "PUT").map((c) => [c.path, c.body]), [["/api/v1/settings/admin_updates", { value: true }]]);
  assert.ok(updateBtn(s) && $(s.box, "#upd-token"), "on: the usual screen");
  assert.ok(!s.box.textContent.includes(T("admin_off")));
  $(s.box, "#upd-allow").click();
  await settle();
  assert.equal(updateBtn(s), undefined, "off again");
});

test("Allow updates from the admin: a refused save puts the switch back and says so; offline it cannot be flipped", async () => {
  const s = await ready({ i: info({ admin_updates: false }), refuse: "auth.forbidden" });
  $(s.box, "#upd-allow").click();
  await settle();
  assert.equal($(s.box, "#upd-allow").checked, false, "the saved value stays");
  assert.ok($(s.box, "#upd-allow-err") && !$(s.box, "#upd-allow-err").hidden && $(s.box, "#upd-allow-err").textContent === T("err_forbidden"));
  const o = await ready({ i: info({ admin_updates: false }), offline: true });
  assert.equal($(o.box, "#upd-allow").disabled, true);
});

test("Allow updates from the admin: a run found open still continues and can be rolled back while the switch is off", async () => {
  const s = await ready({ i: info({ admin_updates: false, run: runAt(7) }) });
  assert.ok(btn(s.box, T("continue")), "Continue stays");
  assert.ok(btn(s.box, T("rollback")), "Roll back stays");
});

test("Allow updates from the admin: off with a token still remembered, the owner can forget it", async () => {
  const s = await ready({ i: info({ admin_updates: false, remember_token: true }) });
  assert.equal(updateBtn(s), undefined);
  assert.ok(s.box.textContent.includes(T("remembered")), "says the token is remembered");
  btn(s.box, T("forget")).click();
  await settle();
  await confirmIt();
  assert.deepEqual(s.calls.filter((c) => c.method === "PUT").map((c) => [c.path, c.body.remember, typeof c.body.current_password]), [["/api/v1/update/token", false, "string"]]);
  assert.equal(s.box.querySelector("#upd-token").closest("[hidden]"), null, "nothing kept: the field to paste one is there");
  assert.equal(s.box.querySelector(".upd-none").textContent, T("token_none"));
});

test("Allow updates from the admin: a start refused as admin_disabled reads the switch again", async () => {
  const s = await ready({ i: info({ admin_updates: true }), refuse: "update.admin_disabled" });
  // Another tab turned it off: the next read says so.
  s.setInfo({ admin_updates: false });
  paste(s);
  updateBtn(s).click();
  await settle();
  await settle();
  assert.equal($(s.box, "#upd-allow").checked, false, "the switch follows the server");
  assert.equal(updateBtn(s), undefined, "no Start while off");
});

/** Pastes a token and flips "Remember", which opens the confirm. */
async function askToRemember(s) {
  paste(s);
  $(s.box, "#upd-remember").checked = true;
  $(s.box, "#upd-remember").dispatchEvent(new win.Event("change", { bubbles: true }));
  await settle();
}

test("the token field asks the browser not to offer saving it", async () => {
  const s = await ready();
  assert.equal($(s.box, "#upd-token").getAttribute("autocomplete"), "new-password");
});

test("a failed save empties the paste field", async () => {
  for (const code of ["update.token_needs_d1", "update.token_needs_analytics", "update.state_unreadable", "network"]) {
    const s = await ready({ reauth: code });
    await askToRemember(s);
    await confirmIt();
    assert.equal($(s.box, "#upd-token").value, "", code);
  }
});

test("a cancelled confirm, by button or by Escape, empties the paste field and switches Remember off", async () => {
  const cancel = () => btn(document.querySelector("form.reauth-pop"), "Cancel").click();
  const escape = () => document.dispatchEvent(new win.KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  // ui.ts listens on the bare `document` global, which here is the happy-dom one.
  for (const [how, close] of [["button", cancel], ["escape", escape]]) {
    const s = await ready();
    await askToRemember(s);
    close();
    await settle();
    assert.equal(document.querySelector("form.reauth-pop"), null, how);
    assert.equal($(s.box, "#upd-token").value, "", how);
    assert.equal($(s.box, "#upd-remember").checked, false, how);
  }
});

test("a call that throws leaves no button stuck busy", async () => {
  // `withProof` catches what its call throws and logs it; a log that throws too gets past that guard.
  const log = console.error;
  console.error = (text) => {
    if (String(text).startsWith("auth:")) throw new Error("the log broke");
  };
  try {
    const s = await ready({ i: info({ remember_token: true }), throws: true });
    btn(s.box, T("forget")).click();
    await settle();
    const form = await confirmIt();
    assert.equal(form.getAttribute("aria-busy"), "false");
    assert.equal(form.querySelector("button[type=submit]").disabled, false);
    assert.notEqual($(form, ".auth-alert").textContent, "");
    btn(form, "Cancel").click();
    assert.equal(btn(s.box, T("forget")).disabled, false);
  } finally {
    console.error = log;
  }
});
