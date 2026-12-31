// Settings > Update (web/admin/src/update): the screen against a fake Api. Shared setup: update-setup.mjs; the health probe, cancel/roll back boundaries and dismiss: update-guards.test.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";
import { helpProblems } from "./help-check.mjs";
import { $, btn, clip, confirmIt, en, info, leaks, m, paste, PROBE, ready, runAt, SECRET, setup, settle, T, tick, updateBtn, visible, win, FLOW } from "./update-setup.mjs";

/** A token call's body without its proof. */
const plain = (c) => Object.fromEntries(Object.entries(c.body).filter(([k]) => k !== "current_password"));

test("logic: what a run state allows", () => {
  const { canCancel, canRollback, percent } = m.logic;
  assert.equal(canCancel(runAt(3)), true, "up to the restore point nothing in the database changed");
  assert.equal(canCancel(runAt(4)), false, "from the first migration on, cancel is refused by the server");
  assert.equal(canCancel(runAt(6)), false, "from the canary on, the new version may be live");
  assert.equal(canRollback(runAt(5)), false, "nothing is deployed before the canary");
  assert.equal(canRollback(runAt(6)), true, "a run at the canary can be rolled back");
  assert.equal(canRollback(runAt(7, { status: "failed", error: { code: "health_failed", step: "health" } })), true);
  assert.equal(canRollback(runAt(4, { status: "failed", previous_version_id: "v-old", error: { code: "migration_failed", step: "migrate" } })), false);
  assert.equal(canCancel(runAt(2, { can_cancel: false })), false, "the server's flag wins over the step: a migration ran, then the run fell back to an earlier step");
  assert.equal(percent(runAt(4)), 40);
  assert.equal(percent(runAt(9, { status: "done" })), 100);
  assert.equal(percent(runAt(2)), 23, "step 2 of 10 plus a quarter of it (5 of 20 files)");

});

test("shows the running and the new version with its date and notes; the form is described", async () => {
  const s = await ready();
  assert.match(s.box.textContent, new RegExp(T("current", { version: "0.1.1" })));
  assert.match(s.box.textContent, /Version 0\.1\.2 is ready/);
  assert.match(s.box.textContent, /Dec 8, 2026/);
  assert.equal($(s.box, ".upd-notes h2"), null, "the notes' own leading heading is dropped: the label above them says it");
  assert.equal($(s.box, ".upd-notes li").textContent, "Faster feeds");
  assert.equal(s.box.textContent.includes("Fixes"), false);
  assert.equal($(s.box, ".upd-notes a").getAttribute("rel"), "noopener noreferrer");
  assert.ok(updateBtn(s));
  const f = $(s.box, "#upd-token");
  assert.equal(f.type, "password");
  assert.equal(f.getAttribute("autocomplete"), "new-password");
  assert.equal(f.getAttribute("spellcheck"), "false");
  assert.match(s.box.textContent, /Account \| Workers Scripts \| Edit; Account \| D1 \| Edit/);
  assert.equal($(s.box, 'a[href="https://dash.cloudflare.com/profile/api-tokens"]').getAttribute("rel"), "noopener noreferrer");
  assert.deepEqual(helpProblems(s.box), []);
  assert.equal($(s.box, "#upd-remember").checked, false, "remember is off by default");
  assert.equal(s.runs().length, 0);
});

test("nothing newer reads as one calm line, also when the release is older or the same", async () => {
  for (const o of [{ available: false, latest: null }, { available: false, blocked: "same" }, { available: false, blocked: "older" }]) {
    const s = await ready({ i: info(o) });
    assert.match(s.box.textContent, new RegExp(T("up_to_date")));
    assert.equal($(s.box, ".upd-none").hidden, false, "no button uses a token: the panel speaks of keeping one");
    assert.equal(s.box.textContent.includes("Version 0.1.2 is ready"), false);
  }
});

test("anonymity mode: nothing is claimed until Check now, which asks with refresh", async () => {
  const s = await ready({ i: info({ manual_check: true, available: false, latest: null }) });
  assert.ok(s.box.textContent.includes(T("manual_hint")));
  assert.equal(s.box.textContent.includes(T("up_to_date")), false);
  const check = [...s.box.querySelectorAll("button")].find((b) => b.textContent === T("check_now"));
  assert.ok(check);
  check.click();
  await settle();
  assert.equal(s.calls.at(-1).path, "/api/v1/update?refresh=true");
});

test("anonymity mode: Try again after a failed Check now checks again", async () => {
  const s = await ready({ i: info({ manual_check: true, available: false, latest: null }), failCheck: true });
  const press = async (text) => {
    [...s.box.querySelectorAll("button")].find((b) => b.textContent === text).click();
    await settle();
  };
  await press(T("check_now"));
  assert.equal($(s.box, '[role="alert"] h3').textContent, T("check_failed_title"));
  assert.equal($(s.box, '[role="alert"] p').textContent, T("check_failed"));
  await press(T("start_again"));
  assert.equal(s.calls.filter((c) => c.path.endsWith("?refresh=true")).length, 2);
});

test("anonymity mode: the hint sits above the button, also when the check could not reach anyone", async () => {
  const s = await ready({ i: info({ manual_check: true, available: false, latest: null, blocked: "github_unreachable" }) });
  const hint = [...s.box.querySelectorAll("p")].find((p) => p.textContent === T("manual_hint"));
  const next = hint.nextElementSibling;
  assert.equal(next.querySelector("button").textContent, T("check_now"));
});

test("a blog deployed before the updater says to run blog deploy once", async () => {
  const s = await ready({ i: info({ available: true, blocked: "needs_deploy" }) });
  assert.match(s.box.textContent, /Run blog setup, then blog deploy, once from your computer/);
  assert.equal(updateBtn(s), undefined);
});

test("each blocked reason says one plain thing and offers no Update button", async () => {
  for (const [blocked, text] of [["min_from", T("blocked_min_from")], ["no_pack", T("blocked_tool")], ["format", T("blocked_tool")]]) {
    const s = await ready({ i: info({ available: true, blocked, min_from: "0.1.1" }) });
    assert.match(s.box.textContent, new RegExp(text.replace(/[.?]/g, "\\$&")));
    assert.ok($(s.box, `a[href^="https://github.com/"]`), "a link to how to update with the tool");
    assert.equal(updateBtn(s), undefined);
    assert.equal($(s.box, ".upd-none").hidden, false, "no button uses a token: the panel speaks of keeping one");
  }
  const s = await ready({ i: info({ available: false, latest: null, blocked: "github_unreachable" }) });
  assert.match(s.box.textContent, /Couldn't check/);
  const before = s.calls.length;
  btn(s.box, T("check_again")).click();
  await settle();
  assert.equal(s.calls.length, before + 1);
  assert.equal(s.calls.at(-1).path, "/api/v1/update");
});

test("start sends the token and version, then next until done; the token never lands in storage or attributes", async () => {
  const s = await ready();
  paste(s);
  updateBtn(s).click();
  const seen = [];
  const peek = setInterval(() => seen.push(...leaks()), 0);
  await settle();
  await settle();
  clearInterval(peek);
  const runs = s.runs();
  assert.deepEqual(runs[0].body, { action: "start", version: "0.1.2", token: SECRET });
  assert.ok(runs.slice(1).every((r) => r.body.action === "next" && r.body.token === SECRET));
  assert.equal(runs.length, FLOW.length + 1, "one step per call");
  assert.match(s.box.textContent, new RegExp(T("done", { version: "0.1.2" })));
  assert.deepEqual([...seen, ...leaks()], []);
  assert.equal($(s.box, "#upd-token").value, "", "the field is back, empty, once the run ends");
  assert.equal(document.body.innerHTML.includes(SECRET), false);
  btn(s.box, T("reload")).click();
  assert.equal(s.reloaded(), 1);
});

test("progress shows the bar and the step in plain words", async () => {
  const s = await ready();
  paste(s);
  const release = s.hold();
  updateBtn(s).click();
  await settle();
  release();
  const gone = s.hold(); // stop after the first step answers
  await tick();
  await tick();
  const bar = $(s.box, '[role="progressbar"]');
  assert.ok(bar, "a progress bar while running");
  assert.equal(bar.getAttribute("aria-valuenow") !== null, true);
  assert.match($(s.box, ".upd-step").textContent, /Checking the signature|Downloading the update/);
  gone();
  await settle();
});

test("a step shows its detail: files so far and the migration's file name", async () => {
  const s = await ready({ i: info({ run: runAt(2) }) });
  assert.match($(s.box, ".upd-step").textContent, /Uploading files 5 of 20/);
  const t2 = await ready({ i: info({ run: runAt(4) }) });
  assert.match($(t2.box, ".upd-step").textContent, /Updating the database \(0035_x\.sql\)/);
  assert.equal($(t2.box, '[role="progressbar"]').getAttribute("aria-valuenow"), "40");
});

test("no token: nothing is sent and the field says why", async () => {
  const s = await ready();
  updateBtn(s).click();
  await settle();
  assert.equal(s.runs().length, 0);
  assert.equal($(s.box, "#upd-token-err").textContent, T("token_empty"));
  assert.equal($(s.box, "#upd-token-err").hidden, false);
});

test("a dropped connection keeps the run; Continue sends next and finishes", async () => {
  const s = await ready({ dropAt: 3 });
  paste(s);
  updateBtn(s).click();
  await settle();
  assert.match(s.box.textContent, /Lost the connection\. Your blog is still on version 0\.1\.1/);
  const cont = btn(s.box, T("continue"));
  assert.ok(cont);
  assert.equal($(s.box, "#upd-token"), null, "the run still holds the token");
  const n = s.runs().length;
  cont.click();
  await settle();
  await settle();
  assert.equal(s.runs()[n].body.action, "next");
  assert.equal(s.runs()[n].body.token, SECRET);
  assert.match(s.box.textContent, new RegExp(T("done", { version: "0.1.2" })));
});

test("a start that never got an answer shows the loss and the form again, with nothing to continue", async () => {
  const s = await ready({ dropStart: true });
  paste(s);
  updateBtn(s).click();
  await settle();
  assert.match(s.box.textContent, /Lost the connection\. Your blog is still on version 0\.1\.1\. Try again/);
  assert.equal(btn(s.box, T("continue")), undefined);
  assert.ok(updateBtn(s));
  assert.deepEqual(leaks().filter((x) => x === "storage" || x === "url"), []);
});

test("a run already going when the page opens shows its progress and Continue; it needs the token again", async () => {
  const s = await ready({ i: info({ run: runAt(1) }) });
  assert.match(s.box.textContent, /An update to version 0\.1\.2 is in progress/);
  assert.ok($(s.box, '[role="progressbar"]'));
  btn(s.box, T("continue")).click();
  await settle();
  assert.equal(s.runs().length, 0, "no token yet, no request");
  paste(s);
  btn(s.box, T("continue")).click();
  await settle();
  await settle();
  assert.equal(s.runs()[0].body.action, "next");
  assert.match(s.box.textContent, new RegExp(T("done", { version: "0.1.2" })));
});

test("notes that do not begin with a heading are shown whole; only a leading heading goes", async () => {
  const notes = "<p>Intro.</p><h2>Later heading</h2><p>More.</p>";
  const s = await ready({ i: info({ latest: { ...info().latest, notes_html: notes } }) });
  assert.equal($(s.box, ".upd-notes").innerHTML, notes);
  const lead = await ready({ i: info({ latest: { ...info().latest, notes_html: "<h1>Release</h1><h2>Inner</h2><p>Body.</p>" } }) });
  assert.equal($(lead.box, ".upd-notes").innerHTML, "<h2>Inner</h2><p>Body.</p>", "only the first heading is removed");
});

test("a failure after the canary offers Roll back, the restore point and the command; Roll back sends rollback", async () => {
  const s = await ready({ failAt: 7 });
  paste(s);
  updateBtn(s).click();
  await settle();
  await settle();
  assert.match(s.box.textContent, new RegExp(T("err_health_failed")));
  assert.equal(s.box.textContent.includes("It stopped at"), false, "one message, not a second line about the step");
  assert.equal($(s.box, ".upd-bar"), null);
  assert.equal($(s.box, 'input[aria-label="Database restore point"]').value, "blog rollback --db bm-0123 --yes");
  btn(s.box, T("copy")).click();
  await settle();
  assert.equal(clip.copied, "blog rollback --db bm-0123 --yes");
  assert.equal(btn(s.box, T("rollback")).className, "btn primary", "the way back the message recommends is the screen's primary action");
  btn(s.box, T("rollback")).click();
  await settle();
  const last = s.runs().at(-1).body;
  assert.deepEqual(last, { action: "rollback", token: SECRET });
  assert.match(s.box.textContent, /Rolled back\. Your blog is on version 0\.1\.1 again/);
  assert.deepEqual(leaks(), []);
});

test("the roll back sentence depends on the failed step: canary and health reached nobody, promote did", async () => {
  const s = await ready({ failAt: 7 });
  paste(s);
  updateBtn(s).click();
  await settle();
  await settle();
  assert.match(s.box.textContent, /The new version didn't pass its test\. No visitor saw it\. Roll back to stay on 0\.1\.1\./);
  assert.equal(s.box.textContent.includes("already reached"), false);
  const p = await ready({ failAt: 8 });
  paste(p);
  updateBtn(p).click();
  await settle();
  await settle();
  assert.match(p.box.textContent, /Some visitors already saw it\. Roll back to put 0\.1\.1 back\./);
  assert.equal(p.box.textContent.includes("No visitor saw"), false);
});

test("a health timeout with no migration run is one message and one Roll back, with no restore card", async () => {
  const s = await ready({ failAt: 7, failCode: "health_timeout", migrated: false });
  paste(s);
  updateBtn(s).click();
  await settle();
  await settle();
  const text = s.box.textContent;
  assert.match(text, /The new version didn't come online within 3 minutes\. No visitor saw it\. Roll back to stay on 0\.1\.1\./);
  for (const gone of ["It stopped at", "Roll back first", "Roll back to remove it"]) assert.equal(text.includes(gone), false, gone);
  assert.equal($(s.box, 'input[aria-label="Database restore point"]'), null, "no migration ran: nothing to restore");
  assert.equal([...s.box.querySelectorAll('[role="alert"]')].filter((a) => a.textContent !== "").length, 1, "one alert");
  assert.equal([...s.box.querySelectorAll("button")].filter((b) => b.textContent === T("rollback")).length, 1);
});

test("a timeout after a migration ran keeps the restore card beside the one message", async () => {
  const s = await ready({ failAt: 7, failCode: "health_timeout" });
  paste(s);
  updateBtn(s).click();
  await settle();
  await settle();
  assert.match(s.box.textContent, /No visitor saw it\. Roll back to stay on 0\.1\.1\./);
  assert.equal($(s.box, 'input[aria-label="Database restore point"]').value, "blog rollback --db bm-0123 --yes");
  assert.equal([...s.box.querySelectorAll('[role="alert"]')].filter((a) => a.textContent !== "").length, 1);
});

test("a failure before the canary has no Roll back; it keeps the restore point until the owner clears it", async () => {
  const s = await ready({ failAt: 4, failCode: "migration_failed" });
  paste(s);
  updateBtn(s).click();
  await settle();
  await settle();
  assert.match(s.box.textContent, new RegExp(T("err_migration_failed")));
  assert.equal(btn(s.box, T("rollback")), undefined);
  assert.equal(btn(s.box, T("start_again")), undefined, "a new run would overwrite the restore point");
  assert.equal(btn(s.box, T("cancel")), undefined);
  assert.equal($(s.box, 'input[aria-label="Database restore point"]'), null, "the failed migration changed nothing: no restore card");
  assert.ok(btn(s.box, T("dismiss")), "the held bookmark still blocks a new run until cleared");
});

test("a failure before the restore point offers Try again; the token was dropped with the run", async () => {
  const s = await ready({ failAt: 2, failCode: "cloudflare_error" });
  paste(s);
  updateBtn(s).click();
  await settle();
  await settle();
  assert.equal($(s.box, 'input[aria-label="Database restore point"]'), null);
  assert.ok(btn(s.box, T("start_again")));
  assert.equal(btn(s.box, T("dismiss")), undefined);
  assert.equal($(s.box, "#upd-token") !== null, true);
  assert.equal($(s.box, "#upd-token").value, "");
});

test("an unknown error code is shown inside a plain sentence", async () => {
  const s = await ready({ failAt: 1, failCode: "brand_new_code" });
  paste(s);
  updateBtn(s).click();
  await settle();
  assert.match(s.box.textContent, /The update failed \(brand_new_code\)/);
});

test("Cancel before the canary sends cancel with the next request", async () => {
  const s = await ready();
  paste(s);
  const release = s.hold();
  updateBtn(s).click();
  await tick();
  const cancel = btn(s.box, T("cancel"));
  assert.ok(cancel, "Cancel is offered while a step before the canary runs");
  cancel.click();
  release();
  await settle();
  await settle();
  assert.equal(s.runs().at(-1).body.action, "cancel");
  assert.match(s.box.textContent, /The update was cancelled\. Your blog is still on version 0\.1\.1/);
});

test("remember: needs a token, asks plainly, then PUTs with remember true; Forget sends remember false", async () => {
  const s = await ready();
  $(s.box, "#upd-remember").checked = true;
  $(s.box, "#upd-remember").dispatchEvent(new win.Event("change", { bubbles: true }));
  await settle();
  assert.equal(s.calls.filter((c) => c.method === "PUT").length, 0);
  assert.equal($(s.box, "#upd-remember").checked, false);
  assert.equal($(s.box, "#upd-token-err").hidden, false);
  paste(s);
  $(s.box, "#upd-remember").checked = true;
  $(s.box, "#upd-remember").dispatchEvent(new win.Event("change", { bubbles: true }));
  await settle();
  const ask = document.querySelector(".pop, .confirm.inline");
  assert.match(ask.textContent, /separate Cloudflare account just for the blog/);
  assert.match(ask.textContent, /can change every Worker and database/);
  assert.equal(s.calls.filter((c) => c.method === "PUT").length, 0, "nothing is saved before the answer");
  btn(ask, "Cancel").click();
  await settle();
  assert.equal($(s.box, "#upd-remember").checked, false);
  // Cancel emptied the field: paste again.
  paste(s);
  $(s.box, "#upd-remember").checked = true;
  $(s.box, "#upd-remember").dispatchEvent(new win.Event("change", { bubbles: true }));
  await settle();
  await confirmIt();
  const puts = s.calls.filter((c) => c.method === "PUT");
  assert.deepEqual(puts.map(plain), [{ token: SECRET, remember: true }]);
  assert.ok(puts.every((c) => c.body.current_password && c.body.current_password !== "hunter2"), "the stretched proof goes out, never the password");
  assert.match(s.box.textContent, new RegExp(T("remembered")));
  assert.equal($(s.box, "#upd-token").closest("[hidden]") !== null, true, "the field is hidden while the saved token is used");
  assert.deepEqual(leaks(), []);
  // With a saved token an update needs no token in the request.
  updateBtn(s).click();
  await settle();
  await settle();
  assert.deepEqual(s.runs()[0].body, { action: "start", version: "0.1.2" });
  assert.ok(s.runs().slice(1).every((r) => r.body.token === undefined));
});

test("forget sends remember false and brings the field back", async () => {
  const s = await ready({ i: info({ remember_token: true }) });
  assert.match(s.box.textContent, new RegExp(T("remembered")));
  btn(s.box, T("forget")).click();
  await settle();
  await confirmIt();
  assert.deepEqual(s.calls.filter((c) => c.method === "PUT").map(plain), [{ remember: false }]);
  assert.equal($(s.box, "#upd-token").closest("[hidden]"), null);
});

test("forget says up front that statistics may stop, and afterwards when they did", async () => {
  for (const stopped of [false, true]) {
    const s = await ready({ i: info({ remember_token: true }), forgetAnswer: { stats_stopped: stopped } });
    btn(s.box, T("forget")).click();
    await settle();
    assert.ok(document.body.textContent.includes(T("forget_body")), "the confirm names statistics");
    await confirmIt();
    assert.equal($(s.box, ".upd-note").textContent.includes(T("forget_stats_stopped")), stopped, `stats_stopped ${stopped}`);
  }
});

test("storage unreadable: the refusal says nothing changed, in plain words", async () => {
  const s = await ready({ refuse: "update.state_unreadable" });
  await remember(s);
  assert.equal($(document.body, ".confirm .auth-alert").textContent, T("token_state_unreadable"));
});

test("while a run goes, leaving the page asks first; once it ends it does not", async () => {
  const s = await ready();
  paste(s);
  const release = s.hold();
  updateBtn(s).click();
  await tick();
  const e = new win.Event("beforeunload", { cancelable: true });
  win.dispatchEvent(e);
  assert.equal(e.defaultPrevented, true);
  release();
  await settle();
  await settle();
  const after = new win.Event("beforeunload", { cancelable: true });
  win.dispatchEvent(after);
  assert.equal(after.defaultPrevented, false);
});

test("the loop stops when the screen is gone", async () => {
  const s = await ready();
  paste(s);
  const release = s.hold();
  updateBtn(s).click();
  await tick();
  s.box.replaceChildren();
  release();
  await settle();
  assert.equal(s.runs().length, 1, "no step after the screen left");
});

test("offline: nothing can be sent until the connection is back", async () => {
  const s = await ready({ offline: true });
  assert.equal(updateBtn(s).disabled, true);
  assert.equal($(s.box, "p.hint:not([hidden])").textContent.length > 0, true);
  s.go(false);
  assert.equal(updateBtn(s).disabled, false);
});

test("only the owner has the Update entry in the settings list", () => {
  const owner = [...m.settingsNav("owner", "general").querySelectorAll("a")].map((a) => a.getAttribute("href"));
  assert.ok(owner.includes("/admin/settings/update"));
  assert.equal(m.settingsNav("writer", "general").querySelectorAll("a").length, 0);
  assert.equal([...m.settingsNav("admin", "general").querySelectorAll("a")].some((a) => a.getAttribute("href") === "/admin/settings/update"), false);
});

const remember = async (s) => {
  paste(s);
  $(s.box, "#upd-remember").checked = true;
  $(s.box, "#upd-remember").dispatchEvent(new win.Event("change", { bubbles: true }));
  await settle();
  await confirmIt();
};

test("after saving, an old token left alone or not yet revoked is said, with the tokens page", async () => {
  const quiet = await ready();
  await remember(quiet);
  assert.equal($(quiet.box, ".upd-note").textContent, "");

  const s = await ready({ tokenAnswer: { old_token_left: "my own token", old_tokens_kept: ["stats"] } });
  await remember(s);
  const note = $(s.box, ".upd-note");
  assert.equal(note.getAttribute("role"), "status");
  assert.ok(note.textContent.includes(T("token_left", { name: "my own token" })), note.textContent);
  assert.ok(note.textContent.includes(T("token_kept")), note.textContent);
  // The tokens blog minted are account tokens: /profile lists only user tokens.
  assert.equal($(note, "a").getAttribute("href"), "https://dash.cloudflare.com/?to=/:account/api-tokens");
  btn(s.box, T("forget")).click();
  await settle();
  await confirmIt();
  assert.equal(note.textContent, "");
});

test("a token lacking a permission: the missing one is named and nothing is said to have changed", async () => {
  for (const key of ["token_needs_d1", "token_needs_analytics"]) {
    const s = await ready({ refuse: `update.${key}` });
    await remember(s);
    assert.equal($(document.body, ".confirm .auth-alert").textContent, T(key));
    assert.equal($(s.box, "#upd-token").value, "", "the token does not stay on screen");
  }
});

test("save and forget ask the owner to confirm it's them; a refused proof reads as on the passkey screen", async () => {
  for (const [code, key] of [
    ["auth.reauth_required", "admin.account.err_reauth"],
    ["auth.invalid_credentials", "admin.account.err_wrong_password"],
    ["auth.locked", "admin.auth.err_locked"],
  ]) {
    const s = await ready({ reauth: code });
    await remember(s);
    const form = document.querySelector("form.reauth-pop");
    assert.equal($(form, ".auth-alert").textContent, en[key], code);
    assert.equal($(s.box, ".upd-saved").hidden, true, `${code}: nothing saved`);
    const f = await ready({ reauth: code, i: info({ remember_token: true }) });
    btn(f.box, T("forget")).click();
    await settle();
    await confirmIt();
    assert.equal($(document.querySelector("form.reauth-pop"), ".auth-alert").textContent, en[key], `forget: ${code}`);
    assert.equal($(f.box, ".upd-saved").hidden, false, `${code}: still remembered`);
  }
  // No password typed: said before anything is sent.
  const s = await ready({ i: info({ remember_token: true }) });
  btn(s.box, T("forget")).click();
  await settle();
  const form = document.querySelector("form.reauth-pop");
  form.dispatchEvent(new win.Event("submit", { bubbles: true, cancelable: true }));
  await settle();
  assert.equal($(form, ".auth-alert").textContent, en["admin.account.err_password_empty"]);
  assert.equal(s.calls.filter((c) => c.method === "PUT").length, 0);
});

test("Replace shows the paste field again without forgetting the saved token; Cancel puts it back", async () => {
  const s = await ready({ i: info({ remember_token: true }) });
  const hidden = (q) => $(s.box, q).closest("[hidden]") !== null;
  assert.equal(hidden("#upd-token"), true);
  btn(s.box, T("replace")).click();
  await settle();
  assert.equal(hidden("#upd-token"), false, "the paste field is back");
  assert.equal(hidden("#upd-remember"), false);
  assert.equal(document.activeElement, $(s.box, "#upd-token"));
  assert.equal(s.calls.filter((c) => c.method === "PUT").length, 0, "nothing forgotten");
  btn(s.box, "Cancel").click();
  await settle();
  assert.equal(hidden("#upd-token"), true);
  assert.match(s.box.textContent, new RegExp(T("remembered")));
  // Replace for real: the new token is saved over the old one, no forget first.
  btn(s.box, T("replace")).click();
  await remember(s);
  assert.deepEqual(s.calls.filter((c) => c.method === "PUT").map(plain), [{ token: SECRET, remember: true }]);
  assert.equal(hidden("#upd-token"), true, "the saved view again");
  assert.deepEqual(leaks(), []);
});
