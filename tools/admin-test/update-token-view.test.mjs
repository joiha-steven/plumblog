// Settings > Update: the stored token's masked view (web/admin/src/update/token-view.ts). Shared setup: update-setup.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";
import { $, btn, confirmIt, en, info, leaks, ready, setup, settle, T, win } from "./update-setup.mjs";

const need = (group, required, present, used = true) => ({ group, required, used, probe: null, present });
const shown = (over = {}) => ({
  stored: true,
  token_start: "v1a9",
  token_end: "Qk3f",
  token_length: 40,
  permissions: null,
  permissions_unread: "refused",
  list_needs_tokens_read: true,
  lights_read_only: true,
  needed: [
    need("Workers Scripts Write", true, true),
    need("D1 Write", true, false),
    need("Workers R2 Storage Write", false, false),
    need("Turnstile Sites Write", false, false),
    need("Account Analytics Read", false, null, false),
    need("Account API Tokens Write", false, true),
  ],
  extra: [],
  ...over,
});
const saved = () => info({ remember_token: true });
const posts = (s) => s.calls.filter((c) => c.method === "POST" && c.path.endsWith("/view"));

/** Presses "Show token" and proves who it is. */
async function show(s) {
  btn(s.box, T("view_show")).click();
  await settle();
  return confirmIt();
}
const lights = (s) =>
  [...s.box.querySelectorAll(".upd-perm")].map((li) => [$(li, "strong").textContent, $(li, ".st").className, $(li, ".st").textContent, $(li, ".hint").textContent]);

test("nothing is read until the owner confirms; then the masked token and one worded light per permission", async () => {
  const s = await ready({ i: saved(), view: shown() });
  assert.equal(posts(s).length, 0, "opening the screen reads no token");
  btn(s.box, T("view_show")).click();
  await settle();
  assert.equal(posts(s).length, 0, "not before the proof");
  await confirmIt();
  assert.deepEqual(posts(s).map((c) => Object.keys(c.body)), [["current_password"]]);
  assert.equal($(s.box, ".upd-masked").textContent, T("view_masked", { start: "v1a9", end: "Qk3f" }));
  assert.deepEqual(lights(s), [
    ["Workers Scripts Write", "st published", T("perm_ok"), T("perm_scripts_use")],
    ["D1 Write", "st error", T("perm_missing"), `${T("perm_d1_use")} ${T("perm_d1_missing")}`],
    ["Workers R2 Storage Write", "st scheduled", T("perm_missing"), `${T("perm_r2_use")} ${T("perm_r2_missing")}`],
    ["Turnstile Sites Write", "st scheduled", T("perm_missing"), `${T("perm_turnstile_use")} ${T("perm_turnstile_missing")}`],
    ["Account Analytics Read", "st", T("perm_unused"), T("perm_analytics_use")],
    ["Account API Tokens Write", "st published", T("perm_ok"), T("perm_tokens_use")],
  ]);
  const text = $(s.box, ".upd-view").textContent;
  assert.ok(text.includes(T("token_list_hidden")));
  assert.equal(text.split(T("view_read_only")).length, 2, "said once");
  assert.equal($(s.box, ".upd-view .err"), null, "a hidden list is not a warning");
  assert.deepEqual(leaks(), []);
});

test("a readable list names the extra permissions; a short token shows only its length; an inactive one warns", async () => {
  const full = await ready({ i: saved(), view: shown({ permissions: ["D1 Write"], permissions_unread: null, list_needs_tokens_read: false, lights_read_only: false, extra: ["DNS Write", "Zone Read"] }) });
  await show(full);
  const text = $(full.box, ".upd-view").textContent;
  assert.ok(text.includes(T("perm_extra", { names: "DNS Write, Zone Read" })));
  assert.ok(!text.includes(T("token_list_hidden")) && !text.includes(T("view_read_only")));

  const short = await ready({ i: saved(), view: shown({ token_start: null, token_end: null, token_length: 12, permissions_unread: "inactive", list_needs_tokens_read: false }) });
  await show(short);
  assert.equal($(short.box, ".upd-masked").textContent, T("view_length", { length: "12" }));
  assert.equal($(short.box, ".upd-view .err").textContent, T("view_inactive"));
  assert.ok(!$(short.box, ".upd-view").textContent.includes(T("view_read_only")), "nothing was checked, so nothing is said about the checks");
});

test("nothing stored: the saved-token row gives way to the paste field, and the line says why", async () => {
  const s = await ready({ i: saved(), view: shown({ stored: false }) });
  await show(s);
  assert.equal($(s.box, ".upd-saved").hidden, true);
  assert.equal($(s.box, "#upd-token").closest("[hidden]"), null);
  assert.equal($(s.box, ".upd-note").textContent, T("view_none"));
});

test("a refusal stays in the confirm pop and shows nothing; a needed redeploy is said about the token, not the Update button", async () => {
  const bad = await ready({ i: saved(), view: "update.needs_deploy" });
  const form = await show(bad);
  assert.equal($(form, ".auth-alert").textContent, T("view_needs_deploy"));
  assert.notEqual(T("view_needs_deploy"), T("blocked_deploy"));
  assert.equal($(bad.box, ".upd-view").textContent, "");
  assert.equal($(bad.box, ".upd-saved").hidden, false);
});

test("Replace and Forget drop the shown view; offline the key is off", async () => {
  const s = await ready({ i: saved(), view: shown() });
  await show(s);
  btn(s.box, T("replace")).click();
  assert.equal($(s.box, ".upd-view").textContent, "");

  const f = await ready({ i: saved(), view: shown() });
  await show(f);
  btn(f.box, T("forget")).click();
  await settle();
  await confirmIt();
  assert.equal($(f.box, ".upd-view").textContent, "");

  const off = setup({ i: saved(), view: shown(), offline: true });
  await settle();
  assert.equal(btn(off.box, T("view_show")).disabled, true);
  assert.ok(en["admin.update.view_show"]);
});

test("sent here by Settings > Comments, the page says what comes next and leads back; otherwise it does not", async () => {
  const back = (s) => $(s.box, 'a[href="/admin/settings/comments"]');
  assert.equal(back(await ready({ i: info() })), null);
  win.happyDOM.setURL("http://localhost/admin/settings/update?for=comments");
  try {
    const s = await ready({ i: info() });
    assert.equal(back(s).textContent, T("back_comments"));
    assert.ok(s.box.textContent.includes(T("for_comments")));
  } finally {
    win.happyDOM.setURL("http://localhost/admin/settings/update");
  }
});

test("a token that reaches too many Workers says which one to use", async () => {
  const s = await ready({ i: saved(), view: "update.too_many_workers" });
  await show(s);
  assert.ok(document.body.textContent.includes(T("token_too_many")));
});
