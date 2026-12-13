import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { pathToFileURL } from "node:url";
import { INDEX, moduleList, partsProblem } from "../modules.mjs";
import { fakeD1 } from "./fake-d1.mjs";

const fixture = JSON.parse(readFileSync(new URL("../fixtures/modules.json", import.meta.url), "utf8"));

test("the module list matches the shared fixture", () => {
  assert.deepEqual(moduleList("<runtime.mjs>", fixture.parts), fixture.modules);
});

test("no part gives the index and the runtime, as the CLI's runtime-only upload", () => {
  assert.deepEqual(moduleList("<runtime.mjs>", []), fixture.empty_modules);
});

test("the list does not depend on the order parts and files come in", () => {
  const shuffled = [...fixture.parts].reverse().map((p) => ({ ...p, files: [...p.files].reverse() }));
  assert.deepEqual(moduleList("<runtime.mjs>", shuffled), fixture.modules);
});

test("parts that cannot be uploaded are refused with a code", () => {
  const ok = { name: "a", version: "1", hosts: [], entry: "server/index.mjs", files: [{ path: "server/index.mjs", content: "" }] };
  assert.equal(partsProblem([ok]), null);
  const cases = [
    [[ok, ok], "plugin.bundle_name:a"],
    [[{ ...ok, name: "A" }], "plugin.bundle_name:A"],
    [[{ ...ok, entry: "server/main.mjs" }], "plugin.bundle_entry:a"],
    [[{ ...ok, files: [...ok.files, { path: "partials/x.mjs", content: "" }] }], "plugin.bundle_path:a"],
    [[{ ...ok, files: [...ok.files, { path: "server/../x.mjs", content: "" }] }], "plugin.bundle_path:a"],
    [[{ ...ok, files: [...ok.files, { path: "server/data.json", content: "" }] }], "plugin.bundle_path:a"],
  ];
  for (const [parts, code] of cases) {
    assert.equal(partsProblem(parts), code);
    assert.throws(() => moduleList("", parts), { message: code });
  }
});

test("the uploaded modules load and run as one Worker", async () => {
  const dir = mkdtempSync(join(tmpdir(), "plugin-worker-"));
  try {
    const runtime = readFileSync(new URL("../runtime.mjs", import.meta.url), "utf8");
    const parts = fixture.parts.map((p) => ({ ...p, files: p.files.map((f) => ({ ...f })) }));
    // A part that keeps the global fetch at its top level, before any event runs.
    parts.push({
      name: "keeps-fetch", version: "1.0.0", hosts: [], entry: "server/index.mjs",
      files: [{ path: "server/index.mjs", content: "const f = globalThis.fetch;\nexport default async () => { await f(\"https://example.com/\"); };\n" }],
    });
    for (const m of moduleList(runtime, parts)) {
      const path = join(dir, m.name);
      mkdirSync(dirname(path), { recursive: true });
      // Node has no `cloudflare:workers`; a stand-in base class takes its place.
      const content = m.name === INDEX ? m.content.replace('"cloudflare:workers"', '"./cf.mjs"') : m.content;
      writeFileSync(path, content);
    }
    writeFileSync(join(dir, "cf.mjs"), "export class WorkerEntrypoint { constructor(ctx, env) { this.env = env; } }\n");
    const saved = globalThis.fetch;
    try {
      const { default: Worker } = await import(pathToFileURL(join(dir, INDEX)).href);
      const w = new Worker({}, { DB: fakeD1() });
      const info = await w.info();
      assert.deepEqual(info.plugins.map((p) => p.name), ["a-b", "keeps-fetch", "social-responses"]);
      const ev = (plugin) => ({ v: 1, id: "1", plugin, at: 0, site: { url: "u", lang: "en" }, kind: "daily" });
      const call = { call: async () => ({ result: "done" }) };
      assert.equal((await w.dispatch(ev("social-responses"), call)).outcome, "ok");
      // An event handler Cloudflare accepts the upload for; it answers nothing.
      assert.equal((await w.fetch(new Request("https://x/"))).status, 404);
      assert.deepEqual(await w.dispatch(ev("keeps-fetch"), call), { outcome: "failed", fetches: 0, calls: 0, code: "plugin.global_fetch" });
    } finally {
      globalThis.fetch = saved;
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
