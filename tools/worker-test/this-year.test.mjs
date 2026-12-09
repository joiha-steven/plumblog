// The daily run's `this_year` setting (docs/decisions/2026-12-09-date-style.md): render drops
// the year from this year's dates by the stored year, never the clock, so the write must bump
// the content version when the year changes and touch nothing when it does not.
import assert from "node:assert/strict";
import { after, before, describe, test } from "node:test";

import { d1Exec, startWorker } from "./harness.mjs";
import { contentVersion } from "./r2.mjs";
import { DAILY, NORMAL, cron } from "./subreq.mjs";

/** `plumblog_model::zone::settled_year` of the clock, as stored: a year, or null near New Year. */
function settled(now) {
  const margin = 60 * 3_600_000;
  const before = new Date(now - margin).getUTCFullYear();
  return before === new Date(now + margin).getUTCFullYear() ? String(before) : "null";
}

describe("this_year", () => {
  let w;
  before(async () => {
    w = await startWorker();
  });
  after(() => w?.stop());

  const stored = () => w.query("SELECT value_json v FROM settings WHERE key = 'this_year'")[0]?.v;

  test("only the daily run stores it, and an unchanged year writes nothing", async () => {
    await cron(w, NORMAL);
    assert.equal(stored(), undefined, "a normal run leaves it");
    const v0 = contentVersion(w);
    // The daily run reads the clock (the scheduled time only picks the slot).
    const want = settled(Date.now());
    await cron(w, DAILY);
    assert.equal(stored(), want);
    const v1 = contentVersion(w);
    assert.equal(v1, v0 + 1, "the new year is a new content version");
    await cron(w, DAILY);
    assert.equal(stored(), want);
    assert.equal(contentVersion(w), v1, "the same year again bumps nothing");
  });

  test("a stale year is replaced, and its pages with it", async () => {
    d1Exec(w.state, "UPDATE settings SET value_json = '1999' WHERE key = 'this_year'");
    const v = contentVersion(w);
    await cron(w, DAILY);
    assert.equal(stored(), settled(Date.now()));
    assert.equal(contentVersion(w), v + 1);
  });
});
