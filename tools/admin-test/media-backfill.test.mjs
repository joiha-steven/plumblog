// The "Make sizes" backfill's pure parts (web/admin/src/media/logic.ts): which pictures are the
// work, which are someone else's, and how one picture's run ends.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url);
const out = await build({ entryPoints: [new URL("web/admin/src/media/logic.ts", root).pathname], bundle: true, write: false, format: "esm", logLevel: "silent" });
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const pic = (id, uploaded_by, variants) => ({ id, uploaded_by, ...(variants ? { variants } : {}) });
const writer = { id: 2, role: "writer" };
const owner = { id: 1, role: "owner" };

test("only pictures with no sizes are the work; an absent or empty list counts as none", () => {
  assert.equal(m.lacksSizes({ variants: [] }), true);
  assert.equal(m.lacksSizes({}), true);
  assert.equal(m.lacksSizes({ variants: [{ width: 480 }] }), false);
  const { todo, notYours } = m.planBackfill([pic(1, 2, [{}]), pic(2, 2, []), pic(3, 2)], writer);
  assert.deepEqual(todo.map((x) => x.id), [2, 3]);
  assert.equal(notYours, 0);
});

test("a writer's work is their own uploads; the rest is counted as not theirs; the owner may do any", () => {
  const items = [pic(1, 2), pic(2, 1), pic(3, null), pic(4, 3), pic(5, 1, [{}])];
  const w = m.planBackfill(items, writer);
  assert.deepEqual(w.todo.map((x) => x.id), [1]);
  assert.equal(w.notYours, 3, "an owner's, a deleted user's and another writer's; the one with sizes is not counted");
  const o = m.planBackfill(items, owner);
  assert.deepEqual(o.todo.map((x) => x.id), [1, 2, 3, 4]);
  assert.equal(o.notYours, 0);
  assert.deepEqual(m.planBackfill([], owner), { todo: [], notYours: 0 });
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
