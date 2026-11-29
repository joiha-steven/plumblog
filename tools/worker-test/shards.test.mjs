// The CI shards (shards.mjs) run every test file exactly once between them, and
// shards.json names only files that exist.
import assert from "node:assert/strict";
import { readdirSync } from "node:fs";
import { dirname } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { listed, parseShard, SHARD_COUNT, shardOf } from "./shards.mjs";

const files = readdirSync(dirname(fileURLToPath(import.meta.url))).filter((f) => f.endsWith(".test.mjs"));

test("every test file is in exactly one shard", () => {
  const count = new Map(files.map((f) => [f, 0]));
  for (let k = 1; k <= SHARD_COUNT; k++) for (const f of files) if (shardOf(f) === k) count.set(f, count.get(f) + 1);
  const bad = [...count].filter(([, n]) => n !== 1);
  assert.deepEqual(bad, [], "files in no shard or in two");
});

test("shards.json lists each file once and only files that exist", () => {
  const l = listed();
  assert.deepEqual(l.filter((f, i) => l.indexOf(f) !== i), [], "listed twice");
  assert.deepEqual(l.filter((f) => !files.includes(f)), [], "listed but missing: remove from shards.json");
});

test("an unlisted file gets a stable shard in range", () => {
  const k = shardOf("brand-new-file.test.mjs");
  assert.ok(k >= 1 && k <= SHARD_COUNT);
  assert.equal(shardOf("brand-new-file.test.mjs"), k);
});

test("WORKER_TEST_SHARD is parsed strictly", () => {
  assert.equal(parseShard(undefined), undefined);
  const n = SHARD_COUNT;
  assert.equal(parseShard(`${n}/${n}`), n);
  for (const bad of [`0/${n}`, `${n + 1}/${n}`, `1/${n + 1}`, "x", "1"]) assert.throws(() => parseShard(bad), /WORKER_TEST_SHARD/, bad);
});
