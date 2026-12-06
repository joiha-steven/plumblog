// The "Make sizes" backfill's pure parts (web/admin/src/media/logic.ts): which pictures are the
// work, which are someone else's, and how one picture's run ends.
import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import { build } from "esbuild";
import { WIDTHS, pickWidths } from "../../web/admin/src/encode/plan.ts";

const root = new URL("../../", import.meta.url);
const out = await build({ entryPoints: [new URL("web/admin/src/media/logic.ts", root).pathname], bundle: true, write: false, format: "esm", logLevel: "silent" });
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const full = (...widths) => widths.flatMap((width) => ["image/avif", "image/webp"].map((mime) => ({ mime, width })));
const pic = (id, uploaded_by, variants, width = 1000, height = 700) => ({ id, uploaded_by, kind: "picture", width, height, ...(variants ? { variants } : {}) });
const writer = { id: 2, role: "writer" };
const owner = { id: 1, role: "owner" };

test("a picture lacks sizes when none are stored, or its set is left part-way", () => {
  const lacks = (variants, width = 1000, height = 700) => m.lacksSizes({ kind: "picture", variants, width, height });
  assert.equal(lacks([]), true);
  assert.equal(m.lacksSizes({ kind: "picture", width: 1000, height: 700 }), true, "an absent list counts as none");
  // A file or video holds no pixels (null) and never lacks sizes: not a tiny picture to be sized.
  for (const kind of ["file", "video"]) {
    assert.equal(m.lacksSizes({ kind, width: null, height: null, variants: [] }), false, kind);
    assert.equal(m.lacksSizes({ kind, width: 1, height: 1 }), false, `${kind} even at 1 x 1`);
  }
  assert.equal(lacks(full(480, 960)), false, "1000 px wide: 480 and 960, each in AVIF and WebP (under 10% past 960, no own width)");
  assert.equal(lacks(full(480)), true, "a stop after the first width");
  assert.equal(lacks(full(480, 960).slice(0, 3)), true, "the WebP 960 is missing");
  assert.equal(lacks(full(480, 960).filter((v) => v.mime === "image/avif")), true, "AVIF only");
  assert.equal(lacks(full(480, 960, 1600)), false, "extra sizes do not matter");
  assert.equal(lacks(full(480, 960, 1600, 2400), 2400, 1600), false);
  assert.equal(lacks(full(480, 960, 1600), 2400, 1600), true, "2400 is expected too");
  // Narrower than every width: the picture's own width.
  assert.equal(lacks(full(300), 300, 200), false);
  assert.equal(lacks([{ mime: "image/webp", width: 300 }], 300, 200), true);
  // Header order vs display order: stored 1000x700, shown turned (700 wide, 1000 tall), the sizes are 480 wide.
  const turned = (widths) => full(...widths).map((v) => ({ ...v, height: Math.round((v.width * 1000) / 700) }));
  // 700 wide is between two steps, so its own width is wanted too (#159).
  assert.equal(lacks(turned([480]), 1000, 700), true, "the turned picture's own width is missing");
  assert.equal(lacks(turned([480, 700]), 1000, 700), false, "complete for the turned width");
  assert.equal(lacks(turned([480, 700, 960]), 1000, 700), false, "extra sizes are fine");
  const straight = (widths) => full(...widths).map((v) => ({ ...v, height: Math.round((v.width * 700) / 1000) }));
  assert.equal(lacks(straight([480]), 1000, 700), true, "a straight picture also needs 960");
  assert.equal(lacks(straight([480, 960]), 1000, 700), false);
});

test("only pictures that lack sizes are the work", () => {
  const { todo, notYours } = m.planBackfill([pic(1, 2, full(480, 960)), pic(2, 2, []), pic(3, 2), pic(4, 2, full(480))], writer);
  assert.deepEqual(todo.map((x) => x.id), [2, 3, 4]);
  assert.equal(notYours, 0);
});

test("a writer's work is their own uploads; the rest is counted as not theirs; the owner may do any", () => {
  const items = [pic(1, 2), pic(2, 1), pic(3, null), pic(4, 3), pic(5, 1, full(480, 960))];
  const w = m.planBackfill(items, writer);
  assert.deepEqual(w.todo.map((x) => x.id), [1]);
  assert.equal(w.notYours, 3, "an owner's, a deleted user's and another writer's; the one with sizes is not counted");
  const o = m.planBackfill(items, owner);
  assert.deepEqual(o.todo.map((x) => x.id), [1, 2, 3, 4]);
  assert.equal(o.notYours, 0);
  assert.deepEqual(m.planBackfill([], owner), { todo: [], notYours: 0 });
});

test("an API error ends the whole run only when the session is gone or the blog is unreachable", () => {
  assert.equal(m.haltOf({ code: "auth.unauthenticated" }), "session");
  assert.equal(m.haltOf({ code: "network" }), "offline");
  assert.equal(m.haltOf({ code: "outdated" }), "outdated", "a deploy renamed the picture code: every further picture would fail too");
  assert.equal(m.haltOfStep("halt_outdated"), "outdated");
  for (const code of ["auth.forbidden", "store.not_found", "internal", "bad_response"]) assert.equal(m.haltOf({ code }), null, code);
});

test("the daily upload cap ends the run with its own reason: every further size would be refused", () => {
  assert.equal(m.haltOf({ code: "media.daily_quota" }), "daily_quota");
  assert.equal(m.haltOf({ code: "store.daily_limit" }), "db_limit", "D1 refuses every query until 00:00 UTC: stop the run");
  assert.equal(m.haltOfStep("halt_db_limit"), "db_limit");
  assert.equal(m.haltOf({ code: "api.rate_limited" }), null, "a minute's limit is retried by the client, then only that picture fails");
  assert.equal(m.isHaltStep("halt_daily_quota"), true);
  assert.equal(m.haltOfStep("halt_daily_quota"), "daily_quota");
  assert.equal(m.haltOfStep("halt_session"), "session");
  // A limit of 0 is uploads turned off: its own reason, which promises no reset time.
  assert.equal(m.haltOf({ code: "media.daily_quota", limit_bytes: 0 }), "uploads_off");
  assert.equal(m.haltOf({ code: "media.daily_quota", limit_bytes: 1 }), "daily_quota");
  assert.equal(m.haltOfStep("halt_uploads_off"), "uploads_off");
  for (const step of ["done", "refused", "store", "toString"]) assert.equal(m.isHaltStep(step), false, step);
});

test("a picture is done when a size is stored, else it fails for a reason a person can read", () => {
  const ok = { storeFailed: false, made: 6, skipped: [] };
  assert.equal(m.backfillOutcome(ok), "done");
  assert.equal(m.backfillOutcome({ ...ok, made: 3, skipped: [{ reason: "x", mime: "image/avif" }] }), "done", "no AVIF is still sizes");
  assert.equal(m.backfillOutcome({ storeFailed: true, made: 2, skipped: [] }), "store");
  assert.equal(m.backfillOutcome({ storeFailed: false, made: 0, skipped: [{ reason: "too_large" }] }), "big");
  assert.equal(m.backfillOutcome({ storeFailed: false, made: 0, skipped: [{ reason: "timeout" }] }), "slow");
  assert.equal(m.backfillOutcome({ storeFailed: false, made: 0, skipped: [{ reason: "decode_failed" }] }), "unreadable");
  assert.equal(m.backfillOutcome({ storeFailed: false, made: 0, skipped: [{ reason: "encoder_unavailable" }] }), "none");
});

// The rule lives in Rust (crates/model/src/sizes.rs); the browser keeps a copy. The same cases run
// against both, so a change to one without the other fails here or in `cargo test -p plumblog-model`.
const shared = JSON.parse(readFileSync(new URL("crates/model/tests/sizes-cases.json", root), "utf8"));

test("the widths equal the Rust ones", () => {
  assert.deepEqual([...WIDTHS], shared.widths);
});

for (const c of shared.cases) {
  test(`shared case: ${c.name}`, () => {
    assert.deepEqual(pickWidths(c.width), c.expected_widths);
    assert.equal(m.lacksSizes({ kind: "picture", width: c.width, height: c.height, variants: c.variants }), c.lacks);
  });
}
