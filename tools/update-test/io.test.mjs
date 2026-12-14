// The updater's I/O helpers without a Worker: production URLs unless the wasm handed over a
// test origin, redirects only to GitHub's hosts, the Cloudflare token scrubbed from every error,
// the module refusing anything but its listed input, and the run lease under racing requests.
import assert from "node:assert/strict";
import { test } from "node:test";

import { context, handle } from "../../crates/worker/js/update-api.mjs";
import { redact, scrub, tokenShaped } from "../../crates/worker/js/update-cf-token.mjs";
import { classify, site } from "../../crates/worker/js/update-cloudflare.mjs";
import { bases, downloadAllowed, PRODUCTION } from "../../crates/worker/js/update-fetch.mjs";
import { clean, record } from "../../crates/worker/js/update-run.mjs";
import { busy, canCancel, canDismiss, canRollBack, dropLease, holdsRestore, LEASE_MS, loadRun, publicRun, saveRun, STALL_MS, takeLease } from "../../crates/worker/js/update-state.mjs";

test("production bases unless the wasm handed over a test origin", () => {
  assert.equal(bases(undefined), PRODUCTION);
  assert.equal(bases(null), PRODUCTION);
  assert.equal(PRODUCTION.githubApi, "https://api.github.com/repos/joiha-steven/plumblog");
  assert.equal(PRODUCTION.cloudflare, "https://api.cloudflare.com/client/v4");
  const t = bases({ base: "http://127.0.0.1:5" });
  assert.equal(t.githubApi, "http://127.0.0.1:5/repos/joiha-steven/plumblog");
  assert.equal(t.cloudflare, "http://127.0.0.1:5/client/v4");
});

test("the health window is 3 minutes unless a test build hands over another", () => {
  const input = { request_id: "r", fields: {}, running: {} };
  assert.equal(context(input, {}).healthWindowMs, 180_000, "a release build hands over no `test`");
  assert.equal(context({ ...input, test: { base: "http://127.0.0.1:9" } }, {}).healthWindowMs, 180_000);
  assert.equal(context({ ...input, test: { base: "x", health_window_ms: 5000 } }, {}).healthWindowMs, 5000);
});

test("downloads and redirects only to GitHub's hosts over HTTPS", () => {
  const b = PRODUCTION;
  assert.ok(downloadAllowed(b, "https://github.com/joiha-steven/plumblog/releases/download/v1.2.3/SHA256SUMS"));
  assert.ok(downloadAllowed(b, "https://objects.githubusercontent.com/x"));
  assert.ok(downloadAllowed(b, "https://release-assets.githubusercontent.com/x"));
  for (const bad of [
    "http://objects.githubusercontent.com/x",
    "https://objects.githubusercontent.com.evil.test/x",
    "https://github.com/joiha-steven/plumblog/releases/downloadx",
    "https://github.com/other/plumblog/releases/download/v1/x",
  ]) {
    assert.ok(!downloadAllowed(b, bad), bad);
  }
});

test("Cloudflare errors never carry the token, and are sorted", () => {
  const tok = "cfut_secret_token_value_123456";
  const e = classify(500, { success: false, errors: [{ code: 7003, message: `bad ${tok}` }] }, tok);
  assert.ok(!e.message.includes(tok) && e.message.includes("[token]"), e.message);
  assert.equal(e.code, "cloudflare_error");
  assert.equal(classify(400, { errors: [{ code: 1000, message: "Invalid API Token" }] }, "x").code, "token_rejected");
  assert.equal(classify(401, null, "x").code, "token_rejected");
  assert.equal(classify(404, { errors: [{ code: 10007, message: "script_not_found" }] }, "x").code, "account_mismatch");
  assert.equal(classify(403, null, "x").code, "account_mismatch");
  assert.equal(classify(502, null, "x").code, "cloudflare_error");
  // The secrets API after a rolled back canary (drill 2026-12-07): roll back and dismiss first.
  const notDeployed = { success: false, errors: [{ code: 10215, message: "latest version isn't currently deployed" }] };
  assert.equal(classify(400, notDeployed, "x").code, "rollback_first");
  assert.equal(classify(500, notDeployed, "x").code, "cloudflare_error", "only Cloudflare's 400 means that");
  assert.equal(scrub("a".repeat(400), "").length, 300);
  assert.equal(redact(`${"x".repeat(400)} first-token`, "first-token"), `${"x".repeat(400)} [token]`, "an internal error keeps its whole stack");
  // Every token goes before the cut, so the cut never leaves half of one.
  assert.equal(scrub(`${"x".repeat(290)}first-token second-token`, "first-token", "second-token"), `${"x".repeat(290)}[token] [t`);
});

test("site values must be URL-safe; tokens must look like tokens", () => {
  const acct = "0123456789abcdef0123456789abcdef";
  assert.deepEqual(site({ CF_ACCOUNT_ID: acct, CF_SCRIPT_NAME: "plumblog" }), { account: acct, script: "plumblog" });
  for (const [a, s] of [["", "plumblog"], [acct, ""], [`${acct.slice(1)}/`, "x"], [acct, "../evil"], [acct, "a?b"], [undefined, undefined]]) {
    assert.equal(site({ CF_ACCOUNT_ID: a, CF_SCRIPT_NAME: s }), null, `${a} ${s}`);
  }
  assert.ok(tokenShaped("a".repeat(40)));
  assert.ok(!tokenShaped("short"));
  assert.ok(!tokenShaped(`${"a".repeat(30)} x`));
  assert.ok(!tokenShaped(`${"a".repeat(30)}\n`));
});

test("the module refuses any input or binding it is not listed for", async () => {
  const input = { route: "status", request_id: "r", fields: {}, plan: "free", running: { version: "0.1.1", version_id: null }, release_key: "x" };
  const cookie = await handle({ ...input, cookie: "__Host-plumblog_session=abc" }, {});
  assert.equal(cookie.error, "internal");
  assert.match(cookie.detail, /refused input cookie/);
  const env = await handle(input, { ASSETS: {} });
  assert.match(env.detail, /refused input ASSETS/);
  const run = await handle({ ...input, route: "run", fields: { action: "upgrade" } }, {});
  assert.equal(run.error, "input.invalid", "an unknown action, refused before any state is read");
});

/** An R2 bucket with etags and `onlyIf` (etagMatches, or `if-none-match: *` Headers), as R2 answers: null when the condition fails. */
function fakeBucket() {
  const objs = new Map();
  let n = 0;
  return {
    objs,
    async get(key) {
      const o = objs.get(key);
      return o ? { etag: o.etag, text: async () => o.text } : null;
    },
    async put(key, text, { onlyIf } = {}) {
      const cur = objs.get(key);
      if (onlyIf instanceof Headers ? cur !== undefined : onlyIf && cur?.etag !== onlyIf.etagMatches) return null;
      const o = { etag: `e${++n}`, text };
      objs.set(key, o);
      return { etag: o.etag };
    },
  };
}

test("one lease at a time; a dead holder's lease frees itself; a stale run write loses", async () => {
  const b = fakeBucket();
  const a = await takeLease(b, "req-a", 1000);
  assert.ok(a);
  assert.equal(await takeLease(b, "req-b", 1000 + LEASE_MS - 1), null, "held");
  const b2 = await takeLease(b, "req-b", 1000 + LEASE_MS);
  assert.ok(b2, "expired: taken over");
  await dropLease(b, a);
  assert.equal(await takeLease(b, "req-c", 1000 + LEASE_MS), null, "a's stale drop did not free b's lease");
  await dropLease(b, b2);
  assert.ok(await takeLease(b, "req-c", 1000 + LEASE_MS), "dropped: free");

  const run = { id: "r", version: "0.2.0", from_version: "0.1.1", step: "verify_sums", status: "running", detail: {}, error: null, bookmark: null, previous_version_id: "v1", assets_jwt: "s" };
  const e1 = await saveRun(b, run, null);
  assert.ok(e1);
  assert.equal(await saveRun(b, run, null), null, "a second start loses");
  const e2 = await saveRun(b, { ...run, step: "fetch_index" }, e1);
  assert.ok(e2);
  assert.equal(await saveRun(b, { ...run, step: "fetch_blob" }, e1), null, "a resent request with the old etag loses");
  const stored = await loadRun(b);
  assert.equal(stored.run.step, "fetch_index");
  assert.ok(busy(stored.run));
  assert.deepEqual(Object.keys(publicRun(stored.run)), ["id", "version", "from_version", "step", "index", "total", "status", "detail", "error", "bookmark", "migrated", "previous_version_id", "can_cancel", "can_roll_back", "can_dismiss", "can_abandon", "probe"]);
  assert.equal(publicRun(stored.run).index, 1);
  assert.equal(publicRun(stored.run).probe, null, "no probe before health");
  const probe = { path: "/api/v1/update/probe", header: "h", value: "v", nonce: "n" };
  assert.deepEqual(publicRun({ ...stored.run, step: "health", probe }).probe, probe);
  assert.equal(publicRun({ ...stored.run, step: "health", status: "failed", probe }).probe, null, "only while running");
});

test("the run route: run_missing without a run, the lease given back, the token in no answer or record", async () => {
  const b = fakeBucket();
  const token = `cfut_${"9".repeat(40)}`;
  const input = { route: "run", request_id: "req-1", fields: { action: "next", token }, plan: "free", running: { version: "0.1.1", version_id: "v1" }, release_key: "x" };
  const out = await handle(input, { MEDIA: b });
  assert.equal(out.error, "update.run_missing");
  assert.ok(!JSON.stringify(out).includes(token));
  assert.ok(await takeLease(b, "req-2", Date.now()), "the lease was dropped after the refusal");
  const failed = { id: "r", version: "0.2.0", from_version: "0.1.1", step: "fetch_blob", status: "failed", error: { code: "hash_mismatch", step: "fetch_blob" } };
  assert.deepEqual(record("update.failed", failed).fields, [["action", "update.failed"], ["from", "0.1.1"], ["to", "0.2.0"], ["step", "fetch_blob"], ["error", "hash_mismatch"]]);
  assert.deepEqual(record("update.failed", { ...failed, bookmark: "bm-1" }).fields.at(-1), ["bookmark", "bm-1"], "the restore point goes to the log");
});

test("what a run allows is computed from its facts, never from the step's position", () => {
  const r = (o) => ({ id: "r", version: "0.2.0", from_version: "0.1.1", step: "migrate", status: "running", bookmark: null, migrations_applied: [], previous_version_id: "v1", ...o });
  assert.equal(canCancel(r({ step: "bookmark" })), true);
  assert.equal(canCancel(r({ bookmark: "bm" })), false, "a restore point exists: D1 may change next");
  // upload_version fell back to upload_assets after a migration: an early position, a changed D1.
  assert.equal(canCancel(r({ step: "upload_assets", bookmark: "bm", migrations_applied: ["0035.sql"] })), false);
  assert.equal(canCancel(r({ step: "upload_assets", migrations_applied: ["0035.sql"] })), false);
  assert.equal(canRollBack(r({ step: "upload_version" })), false);
  assert.equal(canRollBack(r({ step: "health" })), true);
  assert.deepEqual([publicRun(r({ step: "health", bookmark: "bm" })).can_cancel, publicRun(r({ step: "health" })).can_roll_back], [false, true]);
  const failedEarly = r({ status: "failed", bookmark: "bm", step: "migrate" });
  assert.equal(holdsRestore(failedEarly), true, "a failed run with a restore point is kept until dismissed");
  assert.equal(holdsRestore(r({ status: "failed" })), false, "failed with nothing to restore may be replaced");
  assert.equal(holdsRestore({ ...failedEarly, dismissed: true }), false);
  assert.equal(holdsRestore(r({ status: "failed", step: "health" })), true);
  assert.equal(canDismiss(r({ status: "failed", step: "health" })), false, "after the canary: roll back first");
  assert.equal(canDismiss(failedEarly), true);
  assert.equal(canDismiss(r({ status: "rolled_back", step: "health" })), true);
  const stuck = r({ step: "upload_version", bookmark: "bm", moved_at: 0 });
  assert.deepEqual([publicRun(stuck, STALL_MS + 1).can_abandon, publicRun(stuck, STALL_MS + 1, STALL_MS + 2).can_abandon, publicRun(stuck, STALL_MS).can_abandon], [true, false, false], "stalled; leased; fresh");
});

test("a run's error text is cut even when there is no token to take out: it goes to the reply, the System log and R2", () => {
  const page = "<html>".repeat(200);
  assert.equal(clean({ token: "", env: {} }, page).length, 300);
  assert.equal(clean({ token: "secret-one", env: {} }, `secret-one ${page}`).slice(0, 8), "[token] ");
});
