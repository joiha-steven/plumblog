// The cron revokes the updater token `blog` minted before #908 once the one token is stored
// next to it (crates/worker/js/update-old-token.mjs, api::v1::update::old_token): the old token
// verifies itself for its id, the stored token revokes it only under its minted name, and each
// outcome is one system log row, never the same one twice in a row. Real Worker over HTTP
// against tools/worker-test/fake-update.mjs.

import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { after, before, test } from "node:test";

import { makeKey, startFake } from "./fake-update.mjs";
import { startWorker, startWorkers, wrangler } from "./harness.mjs";
import { r2, versionId } from "./r2.mjs";
import { assertWithinBudget, cron, gate, jobRuns, subrequests } from "./subreq.mjs";

const ACCOUNT = "00000000000000000000000000000000";
const tok = () => `cfut_${randomBytes(24).toString("hex")}`;
// Test values, accepted only by the fake.
const ONE = tok();
const OLD_UPD = tok();
const OLD_STATS = tok();
const MINTED = "plumblog plumblog-dev updater";
const MINTED_STATS = "plumblog plumblog-dev stats";

let fake, both, onlyOne, stats, vars;
const runs = { both: 0, onlyOne: 0, stats: 0 };

before(async () => {
  fake = await startFake();
  vars = { PLUMBLOG_TEST_UPDATE_BASE: fake.url, PLUMBLOG_TEST_RELEASE_KEY: makeKey().pub };
  [both, onlyOne, stats] = await startWorkers([
    { vars: { ...vars, CLOUDFLARE_TOKEN: ONE, UPDATE_TOKEN: OLD_UPD } },
    { vars: { ...vars, CLOUDFLARE_TOKEN: ONE } },
    // `blog stats connect` before #908, then a deploy that stored the one token; no STATS_ACCOUNT_ID yet.
    { vars: { ...vars, CLOUDFLARE_TOKEN: ONE, STATS_READ_TOKEN: OLD_STATS } },
  ]);
});
after(async () => {
  await Promise.all([both?.stop(), onlyOne?.stop(), stats?.stop()]);
  await fake?.close();
});

/** The fake as a blog with the one token and a leftover updater token named `name` (and a stats token named `statsName`). */
function account(name, statsName = MINTED_STATS) {
  const cf = fake.state.cf;
  cf.token = ONE;
  cf.secrets = { CLOUDFLARE_TOKEN: ONE, UPDATE_TOKEN: OLD_UPD, STATS_READ_TOKEN: OLD_STATS };
  cf.tokens = {
    [ONE]: { id: "one-id", status: "active" },
    [OLD_UPD]: { id: "upd-id", status: "active", account: ACCOUNT, name },
    [OLD_STATS]: { id: "stats-id", status: "active", account: ACCOUNT, name: statsName },
  };
  cf.revoked = [];
  for (const k of ["tokenApiDown", "noAnalytics", "permDown"]) delete cf[k];
  fake.calls.length = 0;
}

const rows = (w) => w.query("SELECT error_code, detail FROM system_log WHERE kind = 'job.run' AND detail LIKE 'update.old_token%' ORDER BY id").map((r) => [r.error_code, r.detail.split("\n").slice(1).join(" ").replaceAll("\t", " ")]);
const tokenCalls = () => fake.calls.filter((c) => /\/tokens(\/|$)/.test(c.path));
const bearerOf = (c) => String(c.headers.authorization).slice("Bearer ".length);

/** Restarts `w` (run counter `name`) on its state with `workerVars`, as a newly stored token does. */
async function restarted(w, name, workerVars) {
  const state = w.state;
  await w.stop({ keepState: true });
  runs[name] = 0;
  return startWorker({ state, vars: workerVars });
}

/** One cron run on `w`; its gate line. */
async function tick(w, name) {
  await cron(w);
  runs[name] += 1;
  return gate(w, runs[name]);
}

test("the cron revokes the minted updater token by id, once, and logs each outcome once in a row", async () => {
  // Cloudflare's token API down: kept, one failure row, and the same failure is not logged again.
  account(MINTED);
  fake.state.cf.tokenApiDown = [ONE];
  const first = await tick(both, "both");
  assert.ok(first.why.split(",").includes("old_token"), first.why);
  assert.equal(fake.state.cf.secrets.UPDATE_TOKEN, OLD_UPD, "kept for the next run");
  assert.deepEqual(rows(both), [["update.cloudflare_error", "old updater reason cloudflare_error HTTP 500 (10000)"]]);
  fake.calls.length = 0;
  await tick(both, "both");
  assert.equal(rows(both).length, 1, "the same failure is not logged every run");
  assert.ok(tokenCalls().length > 0, "a passing failure is tried again the next run");

  // Another name: the owner's own token. Its secret goes, the token stays.
  account("my own token");
  await tick(both, "both");
  assert.deepEqual(fake.state.cf.revoked, []);
  assert.ok(fake.state.cf.tokens[OLD_UPD], "never revoked");
  assert.equal(fake.state.cf.secrets.UPDATE_TOKEN, undefined);
  assert.deepEqual(rows(both).at(-1), [null, "old updater outcome left"]);

  // The minted name: revoked with the stored token, by the id the old token gave for itself.
  account(MINTED);
  await tick(both, "both");
  assert.deepEqual(fake.state.cf.revoked, ["upd-id"]);
  assert.equal(fake.state.cf.secrets.UPDATE_TOKEN, undefined);
  assert.deepEqual(fake.state.cf.secrets.CLOUDFLARE_TOKEN, ONE, "the one token stays");
  assert.deepEqual(rows(both).at(-1), [null, "old updater outcome revoked"]);
  const calls = tokenCalls();
  assert.ok(!calls.some((c) => c.method === "GET" && /\/tokens$/.test(c.path)), "never a list of tokens");
  assert.deepEqual(calls.filter((c) => bearerOf(c) === OLD_UPD).map((c) => c.path), [`/client/v4/accounts/${ACCOUNT}/tokens/verify`]);
  assert.ok(calls.filter((c) => c.method === "DELETE").every((c) => bearerOf(c) === ONE));

  // A run of the version from before the secret went (this test Worker keeps its vars): the
  // token is gone already, nothing is revoked and nothing more is logged.
  const count = rows(both).length;
  fake.state.cf.revoked = [];
  await tick(both, "both");
  assert.deepEqual(fake.state.cf.revoked, []);
  assert.equal(rows(both).length, count);
  // No token value in any row.
  assert.ok(!JSON.stringify(rows(both)).includes(ONE) && !JSON.stringify(rows(both)).includes(OLD_UPD));
  // Its rows (one D1 call each) stay within what it counted, in every run.
  const w = both;
  await subrequests(w, runs.both);
  assertWithinBudget(jobRuns(w, "update.old_token"), "update.old_token");
});

test("without an old updater token the gate never names the job and nothing is asked of Cloudflare", async () => {
  account(MINTED);
  for (let i = 0; i < 2; i++) {
    const g = await tick(onlyOne, "onlyOne");
    assert.ok(!g.why.split(",").includes("old_token"), g.why);
  }
  assert.deepEqual(tokenCalls(), []);
  assert.deepEqual(rows(onlyOne), []);
});

test("the cron retires the old stats token only once the one token reads Analytics, its account id stored first", async () => {
  const secretWrites = () => fake.calls.filter((c) => c.path.includes("/secrets")).filter((c) => c.method !== "GET");
  // Analytics refused: the old token keeps reading the statistics; one row, not repeated.
  account(MINTED);
  fake.state.cf.noAnalytics = true;
  const first = await tick(stats, "stats");
  assert.ok(first.why.split(",").includes("old_token"), first.why);
  assert.deepEqual(rows(stats), [["update.token_needs_analytics", "old stats reason account_mismatch HTTP 403 (10000)"]]);
  fake.calls.length = 0;
  await tick(stats, "stats");
  assert.equal(rows(stats).length, 1, "the same failure is not logged every run");
  // A refusal lasts: the runs after it wait, asking Cloudflare nothing.
  assert.deepEqual(fake.calls.filter((c) => /\/tokens|analytics_engine/.test(c.path)), [], "a lasting failure waits");
  assert.deepEqual(fake.state.cf.revoked, []);
  assert.deepEqual(secretWrites(), [], "nothing written while Analytics is refused");
  assert.equal(fake.state.cf.secrets.STATS_READ_TOKEN, OLD_STATS);

  // A newly stored token does not wait out the old one's back-off (its own failure starts its own).
  const ONE2 = tok();
  stats = await restarted(stats, "stats", { ...vars, CLOUDFLARE_TOKEN: ONE2, STATS_READ_TOKEN: OLD_STATS });
  account(MINTED);
  fake.state.cf.tokens[ONE2] = { id: "one2-id", status: "active" };
  await tick(stats, "stats");
  assert.ok(fake.calls.some((c) => bearerOf(c) === ONE2), "the new token is tried at once");
  stats = await restarted(stats, "stats", { ...vars, CLOUDFLARE_TOKEN: ONE, STATS_READ_TOKEN: OLD_STATS });

  // Analytics unknown (500): still kept; the reason changed, so one more row.
  account(MINTED);
  fake.state.cf.permDown = true;
  await tick(stats, "stats");
  assert.deepEqual(rows(stats).at(-1), ["update.cloudflare_error", "old stats reason cloudflare_error HTTP 500 (10000)"]);
  assert.deepEqual(secretWrites(), []);
  assert.deepEqual(fake.state.cf.revoked, []);

  // Analytics present: STATS_ACCOUNT_ID, then the revoke by the id the old token gave, then its secret.
  account(MINTED);
  await tick(stats, "stats");
  assert.deepEqual(fake.state.cf.revoked, ["stats-id"]);
  assert.equal(fake.state.cf.secrets.STATS_READ_TOKEN, undefined);
  assert.equal(fake.state.cf.secrets.STATS_ACCOUNT_ID, ACCOUNT);
  assert.equal(fake.state.cf.secrets.UPDATE_TOKEN, OLD_UPD, "this Worker holds no updater token: untouched");
  const at = (f) => fake.calls.findIndex(f);
  const put = at((c) => c.method === "PUT" && c.path.endsWith("/secrets") && JSON.parse(c.body).name === "STATS_ACCOUNT_ID");
  const revoked = at((c) => c.method === "DELETE" && c.path.endsWith("/tokens/stats-id"));
  const dropped = at((c) => c.method === "DELETE" && c.path.endsWith("/secrets/STATS_READ_TOKEN"));
  assert.ok(put >= 0 && put < revoked && revoked < dropped, `${put} ${revoked} ${dropped}`);
  assert.deepEqual(tokenCalls().filter((c) => bearerOf(c) === OLD_STATS).map((c) => c.path), [`/client/v4/accounts/${ACCOUNT}/tokens/verify`]);
  assert.deepEqual(rows(stats).at(-1), [null, "old stats outcome revoked"]);

  // Another name: never revoked, its secret goes.
  account(MINTED, "plumblog other-blog stats");
  await tick(stats, "stats");
  assert.deepEqual(fake.state.cf.revoked, []);
  assert.ok(fake.state.cf.tokens[OLD_STATS]);
  assert.equal(fake.state.cf.secrets.STATS_READ_TOKEN, undefined);
  assert.deepEqual(rows(stats).at(-1), [null, "old stats outcome left"]);
  assert.ok(!JSON.stringify(rows(stats)).includes(OLD_STATS));
});

/** Restarts `w` on its state with the updater's run object set to `run` (null: removed); R2 is written while no Worker holds it. */
async function withRun(w, run) {
  const state = w.state;
  await w.stop({ keepState: true });
  const key = "plumblog-dev/_plumblog/update/run.json";
  const file = join(state, "run.json");
  writeFileSync(file, JSON.stringify(run));
  wrangler(run ? ["r2", "object", "put", key, "--file", file, "--local", "--persist-to", state] : ["r2", "object", "delete", key, "--local", "--persist-to", state]);
  return startWorker({ state, vars: w.vars });
}

test("the cron changes no secret and revokes nothing while an update runs or the newest upload is not live alone, and says nothing", async () => {
  const workerVars = { ...vars, CLOUDFLARE_TOKEN: ONE, UPDATE_TOKEN: OLD_UPD };
  let w = await startWorker({ vars: workerVars });
  w.vars = workerVars;
  const cf = fake.state.cf;
  const writes = () => fake.calls.filter((c) => c.method !== "GET" && (c.path.includes("/secrets") || /\/tokens\/[^/]+$/.test(c.path)) && !c.path.endsWith("/verify"));
  const untouched = (why) => {
    assert.deepEqual(writes(), [], `${why}: no secret written or deleted, no token revoked`);
    assert.equal(cf.secrets.UPDATE_TOKEN, OLD_UPD, why);
    assert.deepEqual(rows(w), [], `${why}: no system log row`);
    assert.ok(!/old updater token/.test(w.log()), `${why}: no console line`);
  };
  try {
    // A run in progress: its next step would redeploy the version from before a secret change.
    w = await withRun(w, { id: "r1", version: "9.9.9", from_version: "0.0.1", step: "upload_assets", status: "running", detail: {}, error: null, bookmark: null, previous_version_id: "v-old" });
    w.vars = workerVars;
    account(MINTED);
    await cron(w);
    untouched("run in progress");
    // A failed run past its canary: it holds its rollback.
    w = await withRun(w, { id: "r2", version: "9.9.9", from_version: "0.0.1", step: "deploy_canary", status: "failed", detail: {}, error: "x", bookmark: null, previous_version_id: "v-old" });
    w.vars = workerVars;
    account(MINTED);
    await cron(w);
    untouched("failed run holding its rollback");
    w = await withRun(w, null);
    w.vars = workerVars;
    // A split deployment: a canary at 0% next to the live version.
    account(MINTED);
    cf.deployments.push({ strategy: "percentage", versions: [{ percentage: 100, version_id: cf.baseVersionId }, { percentage: 0, version_id: "c" }] });
    await cron(w);
    cf.deployments.pop();
    untouched("split deployment");
    // The newest upload is not the one serving (a rolled back canary).
    account(MINTED);
    cf.versions.push({ id: "0bad0bad-0000-4000-8000-0000000000aa" });
    await cron(w);
    cf.versions.pop();
    untouched("newest upload not live");
    // Nothing in the way: the next tick retires it.
    account(MINTED);
    await cron(w);
    assert.deepEqual(cf.revoked, ["upd-id"]);
    assert.equal(cf.secrets.UPDATE_TOKEN, undefined);
    assert.deepEqual(rows(w), [[null, "old updater outcome revoked"]]);
  } finally {
    await w.stop();
  }
});

test("a back-off at its 24 h cap ends when a token is stored again, the same one included", async () => {
  account(MINTED);
  fake.state.cf.noAnalytics = true;
  await tick(stats, "stats");
  await tick(stats, "stats");
  assert.deepEqual(fake.calls.filter((c) => /analytics_engine/.test(c.path)).length, 1, "the same version waits");
  // The cap, as many refusals in a row would leave it (written while no Worker holds R2).
  const before = await versionId(stats);
  const state = stats.state;
  await stats.stop({ keepState: true });
  const key = "%_plumblog/update/old-token.json";
  const meta = r2(stats, (db) => JSON.parse(db.prepare("SELECT custom_metadata FROM _mf_objects WHERE key LIKE ?").get(key).custom_metadata));
  const day = 24 * 3_600_000;
  const capped = JSON.stringify({ ...meta, next: String(Date.now() + day), wait: String(day) });
  r2(stats, (db) => db.prepare("UPDATE _mf_objects SET custom_metadata = ? WHERE key LIKE ?").run(capped, key));
  // `blog deploy` or the admin's Replace storing the same token (a permission added to it): on
  // Cloudflare every secret store deploys a new version, as this restart gives a new version id.
  runs.stats = 0;
  stats = await startWorker({ state, vars: { ...vars, CLOUDFLARE_TOKEN: ONE, STATS_READ_TOKEN: OLD_STATS } });
  assert.notEqual(await versionId(stats), before);
  account(MINTED);
  // A new version's first run spends its budget on the pre-render; old_token runs on the one after.
  if (!(await tick(stats, "stats")).why.split(",").includes("old_token")) await tick(stats, "stats");
  assert.ok(fake.calls.some((c) => /analytics_engine/.test(c.path) && bearerOf(c) === ONE), "the same token is tried at once");
  assert.ok(meta.of.endsWith(`:${before}`), `the mark names the version it was seen with: ${meta.of}`);
});
