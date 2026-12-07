// The preload (setup.mjs) keeps stack frames of a `data:` module short: each frame used to carry
// the whole bundle, and shard 1's log grew to 50 MB (2026-12-07).
import assert from "node:assert/strict";
import { test } from "node:test";

test("an error thrown in a data: module has a short stack that still names the line", async () => {
  const pad = `// ${"x".repeat(200_000)}\n`;
  const src = `${pad}export function boom() {\n  throw new Error("boom");\n}\n`;
  const m = await import(`data:text/javascript;base64,${Buffer.from(src).toString("base64")}`);
  let err;
  try {
    m.boom();
  } catch (e) {
    err = e;
  }
  assert.ok(err.stack.length < 2000, `stack is ${err.stack.length} chars`);
  assert.match(err.stack, /^Error: boom\n {4}at (Module\.)?boom \(data:<\d+ KB module>:3:9\)/);
});
