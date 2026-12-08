// The media screen's upload logic (web/admin/src/media/logic.ts): what is refused before sending,
// the hex digest the API's `sha256` takes, who sees the upload controls, how a failure is named,
// and the queue that keeps at most two files in flight.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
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

test("the library takes the types the server takes: by the type, else by the extension, with each cap", () => {
  const f = (name, type, size = 1) => ({ name, type, size });
  // Browsers give no type for 7z, RAR or PSD: the extension says it.
  for (const [name, type] of [["a.pdf", "application/pdf"], ["a.7z", ""], ["a.rar", ""], ["a.psd", ""], ["a.mp4", "video/mp4"], ["a.webm", ""], ["a.csv", "application/vnd.ms-excel"], ["a.zip", "application/x-zip-compressed"], ["PHOTO.JPEG", ""], ["a.docx", ""], ["a.svg", "image/svg+xml"]]) {
    assert.equal(m.refuseMedia(f(name, type)), null, name);
  }
  for (const [name, type] of [["a.html", "text/html"], ["a.exe", "application/x-msdownload"], ["a.js", "text/javascript"], ["noext", ""], ["a.bat", ""], ["a.hta", ""], ["a.ps1", ""]]) {
    assert.equal(m.refuseMedia(f(name, type)), "type", name);
  }
  assert.equal(m.mimeOf(f("a.7z", "")), "application/x-7z-compressed");
  assert.equal(m.mimeOf(f("a.jpeg", "")), "image/jpeg");
  assert.equal(m.mimeOf(f("a.docx", "application/octet-stream")), "application/vnd.openxmlformats-officedocument.wordprocessingml.document");
  // Text is capped at 5 MiB, everything else at 20.
  assert.equal(m.refuseMedia(f("a.txt", "text/plain", 5 * 1024 * 1024)), null);
  assert.equal(m.refuseMedia(f("a.txt", "text/plain", 5 * 1024 * 1024 + 1)), "size");
  assert.equal(m.refuseMedia(f("a.mp4", "video/mp4", 20 * 1024 * 1024)), null);
  // Over 20 MiB a file is not refused here: it goes in parts (the server's largest-file setting decides).
  assert.equal(m.refuseMedia(f("a.mp4", "video/mp4", 20 * 1024 * 1024 + 1)), null);
  assert.equal(m.refuseMedia(f("a.pdf", "application/pdf", 400 * 1024 * 1024)), null);
  // The picker offers every extension, so a file the browser types oddly can still be chosen.
  // The caps shown in the "too big" message come from the same table the check does.
  assert.equal(m.capMb("text/csv"), "5");
  assert.equal(m.capMb("application/pdf"), "20");
  assert.equal(m.uploadMaxMb(), "20");
  for (const ext of [".pdf", ".7z", ".rar", ".psd", ".docx", ".mp4", ".webm"]) assert.ok(m.mediaAccept().split(",").includes(ext), ext);
  // The editor's cover and paste uploads stay pictures only.
  assert.equal(m.refuseFile({ type: "application/pdf", size: 1 }), "type");
});

test("a refusal by the server is named: type, and anonymity mode", () => {
  assert.equal(m.faultOf({ code: "media.type_refused", status: 415 }), "type_refused");
  assert.equal(m.faultOf({ code: "media.anonymity_files", status: 409 }), "anonymity");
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
  assert.equal(m.faultOf({ code: "outdated", status: 0 }), "outdated", "a deploy renamed the picture code: reload, not retry");
  assert.equal(m.faultOf({ code: "api.body_too_large", status: 413 }), "too_big");
  assert.equal(m.faultOf({ code: "auth.forbidden", status: 403 }), "forbidden");
  assert.equal(m.faultOf({ code: "input.invalid", status: 0 }), "unreadable", "the client could not read it");
  assert.equal(m.faultOf({ code: "input.invalid", status: 400 }), "refused", "the server refused it");
  assert.equal(m.faultOf({ code: "internal", status: 500 }), "failed");
  // Cloudflare's error page for a Worker out of CPU: the limit is named only for a large file.
  for (const status of [503, 500]) assert.equal(m.faultOf({ code: "bad_response", status }, 17_000_000), "too_heavy");
  assert.equal(m.faultOf({ code: "bad_response", status: 503 }, 3_000_000), "failed");
  assert.equal(m.faultOf({ code: "internal", status: 500 }, 17_000_000), "failed", "the blog's own error is not about size");
  assert.equal(m.faultOf({ code: "store.daily_limit", status: 503 }), "db_limit", "D1's daily limit says so, not a plain failure");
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
  assert.equal(m.sizeText(0, "en"), "0\u00a0MB");
  assert.equal(m.sizeText(100 * 2 ** 20, "en"), "100\u00a0MB");
  assert.equal(m.sizeText(2 ** 30, "en"), "1\u00a0GB");
  assert.equal(m.sizeText(2 * 2 ** 30, "en"), "2\u00a0GB");
  assert.equal(m.sizeText(Math.round(1.56 * 2 ** 30), "en"), "1.6\u00a0GB");
  assert.equal(m.sizeText(Math.round(1.56 * 2 ** 30), "vi"), "1,6\u00a0GB", "a decimal comma in Vietnamese");
});

test("the reset is shown in the reader's time and in UTC", () => {
  const at = Date.UTC(2026, 10, 30, 0, 0);
  assert.equal(m.nextResetAt(Date.UTC(2026, 10, 29, 23, 59, 59)), at);
  assert.equal(m.nextResetAt(Date.UTC(2026, 10, 29, 0, 0, 0)), at);
  assert.deepEqual(m.resetTimes(at, "en-GB", "Asia/Ho_Chi_Minh"), { time: "07:00\u00a0(00:00\u00a0UTC)", utc: "00:00" });
  assert.deepEqual(m.resetTimes(at, "en-GB", "America/New_York"), { time: "19:00\u00a0(00:00\u00a0UTC)", utc: "00:00" });
});

/** One locale's `[admin.media]` messages, filled like the admin's `t()`. */
const media = (lang) => {
  const msgs = {};
  let section = "";
  for (const line of readFileSync(new URL(`../../locales/${lang}.toml`, import.meta.url), "utf8").split("\n")) {
    const sec = /^\[(.+)\]$/.exec(line);
    if (sec) section = sec[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv && section === "admin.media") msgs[kv[1]] = kv[2];
  }
  return ({ key, args }) => msgs[key].replace(/\{(\w+)\}/g, (_, k) => args[k]);
};

test("a picture bigger than what is left says so; only nothing left says the limit is reached", () => {
  const at = Date.UTC(2026, 10, 30);
  const over = { limit_bytes: 2 * 2 ** 30, left_bytes: Math.round(0.1 * 2 ** 30), resets_at: at };
  const none = { ...over, left_bytes: 0 };
  const en = media("en");
  const vi = media("vi");
  assert.equal(en(m.quotaMessage(over, "en-GB", 0, "Asia/Ho_Chi_Minh")), "This file is bigger than what is left today (102\u00a0MB of 2\u00a0GB). Uploads open again at 07:00\u00a0(00:00\u00a0UTC).");
  assert.equal(vi(m.quotaMessage(over, "vi", 0, "Asia/Ho_Chi_Minh")), "T\u1ec7p n\u00e0y l\u1edbn h\u01a1n ph\u1ea7n c\u00f2n l\u1ea1i h\u00f4m nay (c\u00f2n 102\u00a0MB trong 2\u00a0GB). C\u00f3 th\u1ec3 t\u1ea3i l\u00ean l\u1ea1i l\u00fac 07:00\u00a0(00:00\u00a0UTC).");
  assert.equal(en(m.quotaMessage(none, "en-GB", 0, "Asia/Ho_Chi_Minh")), "Today's upload limit of 2\u00a0GB is reached. Uploads open again at 07:00\u00a0(00:00\u00a0UTC).");
  assert.equal(vi(m.quotaMessage(none, "vi", 0, "Asia/Ho_Chi_Minh")), "\u0110\u00e3 ch\u1ea1m gi\u1edbi h\u1ea1n t\u1ea3i l\u00ean h\u00f4m nay (2\u00a0GB). C\u00f3 th\u1ec3 t\u1ea3i l\u00ean l\u1ea1i l\u00fac 07:00\u00a0(00:00\u00a0UTC).");
  // A limit of 0 is uploads turned off: no reset time, in either language.
  const off = m.quotaMessage({ ...none, limit_bytes: 0 }, "en-GB", 0, "Asia/Ho_Chi_Minh");
  assert.deepEqual(off, { key: "up_daily_quota_off", args: {} });
  assert.equal(en(off), "Uploads are turned off for this site. The owner can turn them on in Settings > General.");
  assert.equal(vi(off), "T\u1ea3i l\u00ean \u0111ang t\u1eaft cho trang n\u00e0y. Ch\u1ee7 trang c\u00f3 th\u1ec3 b\u1eadt l\u1ea1i trong C\u00e0i \u0111\u1eb7t > Chung.");
  // Without the numbers: the short message, with the next 00:00 UTC after now.
  const short = m.quotaMessage({ limit_bytes: 1 }, "en-GB", at - 1, "Asia/Ho_Chi_Minh");
  assert.deepEqual(short, { key: "up_daily_quota_short", args: { time: "07:00\u00a0(00:00\u00a0UTC)", utc: "00:00" } });
  assert.equal(en(short), "Today's upload limit is reached. Uploads open again at 07:00\u00a0(00:00\u00a0UTC).");
});

test("a number never ends a line apart from its unit, nor the reset time apart from its UTC note", () => {
  // A plain space is where a line may break: none between a number and its unit, in either language.
  for (const lang of ["en", "vi"]) {
    for (const t of [m.formatBytes(1536, lang), m.formatBytes(5 * 2 ** 20, lang), m.sizeText(102 * 2 ** 20, lang), m.sizeText(2 * 2 ** 30, lang)]) {
      assert.ok(!t.includes(" ") && t.includes("\u00a0"), `${lang}: ${JSON.stringify(t)}`);
    }
  }
  // "12:00 AM (00:00 UTC)" is one unbreakable phrase, AM included; Vietnamese reads "00:00 (00:00 UTC)".
  const at = Date.UTC(2026, 10, 30);
  // Before AM either no-break space ("\u202f" in some ICU builds); never a plain one.
  assert.match(m.resetTimes(at, "en-US", "UTC").time, /^12:00[\u00a0\u202f]AM\u00a0\(00:00\u00a0UTC\)$/);
  assert.equal(m.resetTimes(at, "vi", "Asia/Ho_Chi_Minh").time, "07:00\u00a0(00:00\u00a0UTC)");
});

test("routing by size: exactly 20 MiB is a single upload, one byte more goes in parts", () => {
  assert.equal(m.isLarge({ size: 20 * 1024 * 1024 }), false);
  assert.equal(m.isLarge({ size: 20 * 1024 * 1024 + 1 }), true);
  assert.equal(m.mbText(500 * 1024 * 1024), "500");
});

test("application/octet-stream and .bin are never an upload type: not picked, not recognised, not offered", () => {
  const f = (name, type) => ({ name, type, size: 1 });
  assert.equal(m.mimeOf(f("a.bin", "")), null);
  assert.equal(m.mimeOf(f("a.bin", "application/octet-stream")), null);
  assert.equal(m.refuseMedia(f("a.bin", "application/octet-stream")), "type");
  assert.ok(!m.mediaAccept().includes("octet-stream"));
  assert.ok(!m.mediaAccept().split(",").includes(".bin"));
  // A known extension still wins over the browser's generic type.
  assert.equal(m.mimeOf(f("a.pdf", "application/octet-stream")), "application/pdf");
});

test("a big picture stored as a file gets a picture-like icon and a label from its name", () => {
  assert.equal(m.iconOf("application/octet-stream"), "media");
  assert.equal(m.kindOf("application/octet-stream", "painting.jpg"), "JPEG");
  assert.equal(m.kindOf("application/octet-stream", "scan.TIFF"), "TIFF");
  assert.equal(m.kindOf("application/octet-stream", "noext"), "FILE");
  assert.equal(m.kindOf("application/pdf", "x.pdf"), "PDF");
});

test("a large upload Cloudflare cut off names the free-plan size, but not on a paid blog", async () => {
  const cut = { code: "bad_response", status: 503 };
  const asked = [];
  const api = (answer) => ({ call: async (method, path) => (asked.push(`${method} ${path}`), answer) });
  const plan = (cloudflare_plan) => api({ ok: true, value: { settings: { cloudflare_plan } } });
  assert.equal(await m.faultFor(plan("free"), cut, 17_000_000), "too_heavy");
  assert.equal(await m.faultFor(plan("paid"), cut, 17_000_000), "failed");
  assert.equal(await m.faultFor(plan(undefined), cut, 17_000_000), "too_heavy", "never chosen is Free");
  assert.equal(await m.faultFor(api({ ok: false }), cut, 17_000_000), "too_heavy", "unread is Free");
  asked.length = 0;
  assert.equal(await m.faultFor(plan("paid"), { code: "network", status: 0 }, 17_000_000), "offline");
  assert.deepEqual(asked, [], "the plan is read only for this message");
});
