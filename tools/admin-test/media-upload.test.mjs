// The media screen's upload logic (web/admin/src/media/logic.ts): what is refused before sending,
// the hex digest the API's `sha256` takes, who sees the upload controls, how a failure is named,
// and the queue that keeps at most two files in flight.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url);
const out = await build({ entryPoints: [new URL("web/admin/src/media/logic.ts", root).pathname], bundle: true, write: false, format: "esm", logLevel: "silent" });
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

test("only the five picture types the API takes are sent, up to 20 MiB", () => {
  for (const type of ["image/avif", "image/webp", "image/jpeg", "image/png", "image/gif"]) assert.equal(m.refuseFile({ type, size: 1 }), null, type);
  for (const type of ["image/svg+xml", "image/bmp", "application/pdf", "text/plain", ""]) assert.equal(m.refuseFile({ type, size: 1 }), "type", type);
  assert.equal(m.refuseFile({ type: "image/png", size: 20 * 1024 * 1024 }), null, "exactly 20 MiB is allowed");
  assert.equal(m.refuseFile({ type: "image/png", size: 20 * 1024 * 1024 + 1 }), "size");
  // A wrong type is reported before a wrong size.
  assert.equal(m.refuseFile({ type: "text/plain", size: 99 * 1024 * 1024 }), "type");
});

test("the digest is lowercase hex, two characters per byte, as the API's sha256 field wants", async () => {
  assert.equal(m.toHex(new Uint8Array([0, 1, 15, 16, 255]).buffer), "00010f10ff");
  const bytes = Buffer.from("plumblog picture");
  const want = createHash("sha256").update(bytes).digest("hex");
  assert.equal(await m.sha256Of(new Blob([bytes])), want);
  assert.match(want, /^[0-9a-f]{64}$/);
});

test("upload controls are offered to those with media.upload, so owners and writers", () => {
  assert.equal(m.canUpload({ role: "owner" }), true);
  assert.equal(m.canUpload({ role: "writer" }), true);
  assert.equal(m.canUpload({ role: "reader" }), false);
});

test("a failed upload is named by what the writer can do about it", () => {
  assert.equal(m.faultOf({ code: "network", status: 0 }), "offline");
  assert.equal(m.faultOf({ code: "api.body_too_large", status: 413 }), "too_big");
  assert.equal(m.faultOf({ code: "auth.forbidden", status: 403 }), "forbidden");
  assert.equal(m.faultOf({ code: "input.invalid", status: 0 }), "unreadable", "the client could not read it");
  assert.equal(m.faultOf({ code: "input.invalid", status: 400 }), "refused", "the server refused it");
  assert.equal(m.faultOf({ code: "internal", status: 500 }), "failed");
});

test("the queue runs at most N jobs at once, in order, and goes on after a failing job", async () => {
  const pool = new m.Pool(2);
  assert.equal(m.UPLOAD_PARALLEL, 2);
  let running = 0;
  let peak = 0;
  const started = [];
  const gates = [];
  const jobs = Array.from({ length: 5 }, (_, i) => () =>
    new Promise((resolve, reject) => {
      running++;
      peak = Math.max(peak, running);
      started.push(i);
      gates.push(() => {
        running--;
        // The third job fails; the queue must not stall on it.
        i === 2 ? reject(new Error("boom")) : resolve();
      });
    }),
  );
  const logged = console.error;
  console.error = () => undefined;
  try {
    for (const j of jobs) pool.add(j);
    assert.deepEqual(started, [0, 1], "two start at once");
    assert.equal(pool.idle, false);
    gates.shift()(); // job 0 ends
    await new Promise((r) => setImmediate(r));
    assert.deepEqual(started, [0, 1, 2]);
    gates.shift()(); // job 1
    await new Promise((r) => setImmediate(r));
    gates.shift()(); // job 2 fails
    await new Promise((r) => setImmediate(r));
    assert.deepEqual(started, [0, 1, 2, 3, 4]);
    while (gates.length) {
      gates.shift()();
      await new Promise((r) => setImmediate(r));
    }
  } finally {
    console.error = logged;
  }
  assert.equal(peak, 2);
  assert.equal(pool.idle, true);
});

test("a sizes run ends in at most one message: cancel, refused size, nothing made (by reason), or a partial run", () => {
  const run = (o) => m.sizesNote({ cancelled: false, storeFailed: false, made: 6, skipped: [], ...o });
  assert.equal(run({}), null, "everything made and stored: no message");
  assert.equal(run({ cancelled: true, storeFailed: true, made: 0 }), "cancelled", "a cancel wins");
  assert.equal(run({ cancelled: true, made: 2 }), "some", "a cancel after some sizes were stored does not say there are none");
  assert.equal(run({ storeFailed: true }), "store");
  for (const [reason, note] of [["too_large", "big"], ["timeout", "slow"], ["decode_failed", "unreadable"], ["encoder_unavailable", "none"], ["worker_failed", "none"]]) {
    assert.equal(run({ made: 0, skipped: [{ reason }] }), note, reason);
  }
  assert.equal(run({ made: 0, skipped: [] }), "none", "no sizes and no reason is still a message");
  assert.equal(run({ made: 3, skipped: [{ reason: "encoder_unavailable", mime: "image/avif" }] }), "no_avif");
  assert.equal(run({ made: 3, skipped: [{ reason: "native_unsupported", mime: "image/webp" }] }), "some");
});

test("the daily cap and the write limit are named, and neither is a generic failure", () => {
  assert.equal(m.faultOf({ code: "media.daily_quota", status: 429 }), "daily_quota");
  assert.equal(m.faultOf({ code: "api.rate_limited", status: 429 }), "rate_limited");
});

test("sizes read in MB below 1 GB and in GB with one decimal above, in the admin's language", () => {
  assert.equal(m.sizeText(0, "en"), "0 MB");
  assert.equal(m.sizeText(100 * 2 ** 20, "en"), "100 MB");
  assert.equal(m.sizeText(2 ** 30, "en"), "1 GB");
  assert.equal(m.sizeText(2 * 2 ** 30, "en"), "2 GB");
  assert.equal(m.sizeText(Math.round(1.56 * 2 ** 30), "en"), "1.6 GB");
  assert.match(m.sizeText(Math.round(1.56 * 2 ** 30), "vi"), /^1,6\s?GB$/, "a decimal comma in Vietnamese");
});

test("the reset is shown in the reader's time and in UTC", () => {
  const at = Date.UTC(2026, 10, 30, 0, 0);
  assert.equal(m.nextResetAt(Date.UTC(2026, 10, 29, 23, 59, 59)), at);
  assert.equal(m.nextResetAt(Date.UTC(2026, 10, 29, 0, 0, 0)), at);
  assert.deepEqual(m.resetTimes(at, "en-GB", "Asia/Ho_Chi_Minh"), { time: "07:00", utc: "00:00" });
  assert.deepEqual(m.resetTimes(at, "en-GB", "America/New_York"), { time: "19:00", utc: "00:00" });
});

test("the quota message gets the cap, what is left and when it opens, or null without the numbers", () => {
  const e = { limit_bytes: 2 * 2 ** 30, left_bytes: Math.round(0.1 * 2 ** 30), resets_at: Date.UTC(2026, 10, 30) };
  assert.deepEqual(m.quotaArgs(e, "en-GB", "Asia/Ho_Chi_Minh"), { limit: "2 GB", left: "102 MB", time: "07:00", utc: "00:00" });
  assert.equal(m.quotaArgs({ limit_bytes: 1 }, "en"), null);
  assert.equal(m.quotaArgs({}, "en"), null);
});
