// Anonymity mode (docs/privacy.md): the daily cron and a look at Settings > Update ask nobody
// about new releases; only the owner's "Check now" (?refresh=true) does. The fake is
// fake-update.mjs: its counter stands for the update server.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { bump, makeKey, makeRelease, startFake } from "./fake-update.mjs";
import { startWorker } from "./harness.mjs";
import { DAILY, cron } from "./subreq.mjs";

const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const SESSION = randomBytes(32).toString("base64url");
const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(SESSION)}', 1, ${T}, ${T + 86_400_000});`,
  `INSERT INTO settings (key, value_json, updated_at) VALUES ('anonymity', 'true', ${T});`,
].join("\n");

const key = makeKey();
let fake, w, next;

before(async () => {
  fake = await startFake();
  fake.state.counter.mode = "ok";
  w = await startWorker({ seedSql, vars: { PLUMBLOG_TEST_UPDATE_BASE: fake.url, PLUMBLOG_TEST_RELEASE_KEY: key.pub } });
});
after(async () => {
  await w?.stop();
  await fake?.close();
});

async function call(method, path, body) {
  const headers = { cookie: `__Host-plumblog_session=${SESSION}`, origin: w.url };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(`${w.url}/api/v1${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}
/** Every request the fake got: the update server's and GitHub's. */
const asked = () => fake.state.counter.calls.length + fake.calls.length;

test("anonymity on: the daily cron and the status page ask nobody", async () => {
  await cron(w, DAILY);
  const r = await call("GET", "/update");
  assert.equal(r.status, 200, r.text);
  assert.deepEqual([r.json.manual_check, r.json.latest, r.json.available, r.json.blocked], [true, null, false, null]);
  assert.equal(asked(), 0, JSON.stringify([fake.state.counter.calls, fake.calls]));
});

test("Check now asks, and later looks show that answer without asking again", async () => {
  const running = (await call("GET", "/update")).json.running.version;
  next = bump(running, 1);
  fake.state.release = makeRelease(key, next);
  const r = await call("GET", "/update?refresh=true");
  assert.equal(r.json.latest.version, next, r.text);
  assert.equal(fake.state.counter.calls.length, 1);
  const after = asked();
  const again = await call("GET", "/update");
  assert.equal(again.json.latest.version, next, again.text);
  await cron(w, DAILY + 86_400_000);
  assert.equal(asked(), after);
});

test("anonymity off again: the daily cron asks the update server", async () => {
  const off = await call("PUT", "/settings/anonymity", { value: false });
  assert.equal(off.status, 204, off.text);
  const n = fake.state.counter.calls.length;
  await cron(w, DAILY + 2 * 86_400_000);
  assert.equal(fake.state.counter.calls.length, n + 1);
  assert.equal(new URL(fake.state.counter.calls[n].url, "http://x").searchParams.get("via"), "cron");
});
