// The zone the admin reads and types times in (web/admin/src/zone.ts and zone-clock.ts): the site's when it has one,
// else this browser's. Wall time to instant follows the Worker's rule (`plumblog_model::zone`):
// a time in the skipped hour moves forward by the gap, a time that happens twice is the earlier.
// The same cases run in crates/model/src/zone/tests.rs, so the two sides cannot drift apart.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url);
const out = await build({ entryPoints: [new URL("web/admin/src/zone-clock.ts", root).pathname], bundle: true, write: false, format: "esm", logLevel: "silent" });
const Z = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
const utc = (y, mo, d, h = 0, mi = 0) => Date.UTC(y, mo - 1, d, h, mi);

test("without a site zone the browser's is used, and a name this browser lacks counts as none", () => {
  Z.setSiteZone(undefined);
  assert.equal(Z.hasSiteZone(), false);
  assert.equal(Z.activeZone(), Z.browserZone());
  Z.setSiteZone("Mars/Base");
  assert.equal(Z.hasSiteZone(), false);
  assert.equal(Z.lostZone(), "Mars/Base", "a zone this browser lacks is remembered, so the picker can say so");
  Z.setSiteZone(7);
  assert.equal(Z.hasSiteZone(), false);
  Z.setSiteZone("Asia/Ho_Chi_Minh");
  assert.equal(Z.lostZone(), undefined);
  assert.equal(Z.hasSiteZone(), true);
  assert.equal(Z.activeZone(), "Asia/Ho_Chi_Minh");
});

test("a picked time is the site zone's, and reads back the same", () => {
  Z.setSiteZone("Asia/Ho_Chi_Minh");
  assert.equal(Z.atMs("2026-12-31T14:05"), utc(2026, 12, 31, 7, 5));
  assert.equal(Z.localValue(utc(2026, 12, 31, 7, 5)), "2026-12-31T14:05");
  assert.equal(Z.localValue(utc(2026, 12, 31, 20, 0)), "2027-01-01T03:00");
  assert.equal(Z.zoneLabel(utc(2026, 12, 31, 7, 5)), "Ho Chi Minh (UTC+7)");
  assert.equal(Z.zoneNice("America/Argentina/Buenos_Aires", utc(2026, 7, 1)), "Buenos Aires (UTC-3)");
  assert.ok(Number.isNaN(Z.atMs("")));
  assert.ok(Number.isNaN(Z.atMs("2026-12-31")));
});

test("clocks going forward: a time that does not exist moves forward by the gap", () => {
  Z.setSiteZone("Europe/Paris");
  assert.equal(Z.atMs("2026-03-29T02:30"), utc(2026, 3, 29, 1, 30));
  assert.equal(Z.atMs("2026-03-29T01:59"), utc(2026, 3, 29, 0, 59));
  assert.equal(Z.atMs("2026-03-29T03:00"), utc(2026, 3, 29, 1, 0));
  Z.setSiteZone("America/New_York");
  assert.equal(Z.atMs("2026-03-08T02:30"), utc(2026, 3, 8, 7, 30));
});

test("clocks going back: a time that happens twice is the earlier", () => {
  Z.setSiteZone("Europe/Paris");
  assert.equal(Z.atMs("2026-10-25T02:30"), utc(2026, 10, 25, 0, 30));
  assert.equal(Z.atMs("2026-10-24T02:30"), utc(2026, 10, 24, 0, 30));
  assert.equal(Z.atMs("2026-10-26T02:30"), utc(2026, 10, 26, 1, 30));
});

test("the offset follows daylight time, half hours and negative offsets included", () => {
  Z.setSiteZone("Europe/Paris");
  assert.equal(Z.offsetText(utc(2026, 1, 15)), "UTC+1");
  assert.equal(Z.offsetText(utc(2026, 7, 15)), "UTC+2");
  Z.setSiteZone("Asia/Kolkata");
  assert.equal(Z.offsetText(utc(2026, 7, 15)), "UTC+5:30");
  Z.setSiteZone("America/St_Johns");
  assert.equal(Z.offsetText(utc(2026, 1, 15)), "UTC-3:30");
  Z.setSiteZone("UTC");
  assert.equal(Z.offsetText(utc(2026, 7, 15)), "UTC");
});

test("the date line: 26 hours apart, so the same instant is on different days", () => {
  const t = utc(2026, 12, 31, 12, 0);
  Z.setSiteZone("Pacific/Kiritimati");
  assert.equal(Z.localValue(t), "2027-01-01T02:00");
  Z.setSiteZone("Etc/GMT+12");
  assert.equal(Z.localValue(t), "2026-12-31T00:00");
  assert.equal(Z.atMs("2027-01-01T12:00"), utc(2027, 1, 2, 0, 0));
  Z.setSiteZone("Pacific/Kiritimati");
  assert.equal(Z.atMs("2027-01-01T00:00"), utc(2026, 12, 31, 10, 0));
});

test("Lord Howe's half-hour daylight saving", () => {
  Z.setSiteZone("Australia/Lord_Howe");
  assert.equal(Z.offsetText(utc(2026, 7, 1)), "UTC+10:30");
  assert.equal(Z.offsetText(utc(2026, 1, 1)), "UTC+11");
  // 2026-10-04 02:00 standard time skips to 02:30: 02:15 does not exist.
  assert.equal(Z.atMs("2026-10-04T02:15"), utc(2026, 10, 3, 15, 45));
});
