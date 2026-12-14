// Settings > Update: the token panel shows in every state where no run is under way, exactly once, whether a
// token is stored or not; where no button needs a token it says so in its own words.
import assert from "node:assert/strict";
import { test } from "node:test";
import { $, info, paste, ready, runAt, settle, T, updateBtn, visible } from "./update-setup.mjs";

const quiet = { available: false, latest: null };
const failedAt = (i, over = {}) => runAt(i, { status: "failed", error: { code: "health_failed", step: "health", detail: "x" }, ...over });

/** States whose buttons never send a pasted token. */
const STATES = {
  "up to date": quiet,
  older: { available: false, blocked: "older" },
  "needs deploy": { blocked: "needs_deploy" },
  "needs the tool": { blocked: "min_from", min_from: "0.1.1" },
  "GitHub unreachable": { ...quiet, blocked: "github_unreachable" },
  "unsafe release": { available: false, error: "signature_invalid" },
  "manual check": { ...quiet, manual_check: true },
  "updates off": { admin_updates: false },
  "updates off, up to date": { ...quiet, admin_updates: false },
  "failed, restore point held": { run: failedAt(5) },
  "failed, updates off": { admin_updates: false, run: failedAt(2, { can_dismiss: false }) },
};

const panels = (s) => s.box.querySelectorAll(".upd-token").length;

for (const [name, over] of Object.entries(STATES)) {
  test(`${name}: a stored token can be seen, replaced and forgotten`, async () => {
    const s = await ready({ i: info({ ...over, remember_token: true }) });
    assert.equal(panels(s), 1);
    for (const key of ["view_show", "replace", "forget"]) assert.ok(visible(s.box, T(key)), key);
  });

  test(`${name}: with none kept, the paste field says so and promises no update`, async () => {
    const s = await ready({ i: info(over) });
    assert.equal(panels(s), 1);
    assert.equal($(s.box, "#upd-token").closest("[hidden]"), null);
    assert.equal($(s.box, ".upd-none").hidden, false);
    assert.equal($(s.box, ".upd-none").textContent, T("token_none"));
    assert.equal($(s.box, 'label.opt[for="upd-remember"]').textContent, T("remember_label_keep"));
    assert.ok(!$(s.box, "#upd-token-help").textContent.includes("used just this once"));
  });
}

test("beside a button that sends the token, the words are the update's", async () => {
  const s = await ready();
  assert.equal(panels(s), 1);
  assert.equal($(s.box, ".upd-none").hidden, true);
  assert.equal($(s.box, 'label.opt[for="upd-remember"]').textContent, T("remember_label"));
  assert.match($(s.box, "#upd-token-help").textContent, /used just this once/);
});

test("a run under way keeps to what it needs: no panel while the token is stored", async () => {
  assert.equal(panels(await ready({ i: info({ run: runAt(4), remember_token: true }) })), 0);
  assert.equal(panels(await ready({ i: info({ run: runAt(4) }) })), 1);
});

// A finished run stays on screen only for the page that drove it (a loaded one counts as closed).
for (const [name, over, said] of [
  ["done", {}, () => T("done", { version: "0.1.2" })],
  ["failed before the canary", { failAt: 2 }, () => T("failed_title")],
  ["failed after the canary", { failAt: 7 }, () => T("failed_title")],
]) {
  for (const stored of [true, false]) {
    test(`after a run that is ${name}, the panel is there once (token stored: ${stored})`, async () => {
      const s = await ready({ i: info({ remember_token: stored }), ...over });
      if (!stored) paste(s);
      updateBtn(s).click();
      await settle();
      await settle();
      assert.ok(s.box.textContent.includes(said()), s.box.textContent);
      assert.equal(panels(s), 1);
      if (stored) assert.ok(visible(s.box, T("forget")));
      else assert.equal($(s.box, "#upd-token").value, "");
    });
  }
}
