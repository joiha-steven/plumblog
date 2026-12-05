// A failing assert on happy-dom values must fail fast with a short message and little memory
// (see setup.mjs). The failing test runs in a child so this file stays green.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const here = fileURLToPath(new URL(".", import.meta.url));
const happyDom = fileURLToPath(new URL("../node_modules/happy-dom/lib/index.js", import.meta.url));

const FAILING = `
import assert from "node:assert/strict";
import { test } from "node:test";
import { Window } from ${JSON.stringify(happyDom)};
const win = new Window({ url: "http://localhost/" });
const d = win.document;
d.body.innerHTML = "<input id=f>";
for (let i = 0; i < 300; i++) d.body.appendChild(d.createElement("section")).innerHTML = "<ul><li>a</li></ul>".repeat(5);
test("same element", () => { assert.equal(d.activeElement, d.getElementById("f")); });
test("same window", () => { assert.equal(win, d); });
test("deep with element", () => { assert.deepEqual({ el: d.body }, { el: d.getElementById("f") }); });
test("same element passes", () => { assert.equal(d.getElementById("f"), d.getElementById("f")); });
`;

test("a failed assert on DOM values is short, quick and small", () => {
  const dir = mkdtempSync(join(tmpdir(), "assert-guard-"));
  const file = join(dir, "fail.test.mjs");
  writeFileSync(file, FAILING);
  const t0 = Date.now();
  // /usr/bin/time -l prints the child tree's peak RSS (bytes on macOS, KB on Linux).
  const timed = process.platform === "darwin" ? ["/usr/bin/time", ["-l"]] : ["/usr/bin/time", ["-v"]];
  const r = spawnSync(timed[0], [...timed[1], process.execPath, "--max-old-space-size=1024", "--import", join(here, "setup.mjs"), "--test", file], {
    encoding: "utf8",
    env: Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith("NODE_TEST"))),
    timeout: 20000,
    maxBuffer: 4 << 20,
  });
  const out = r.stdout + r.stderr;
  assert.ok(Date.now() - t0 < 10000, "ran longer than 10 s");
  assert.match(out, /# fail 3/, "the three bad asserts fail and the good one passes");
  assert.match(out, /# pass 1/);
  assert.ok(out.length < 12000, `message is ${out.length} bytes`);
  const m = /(\d+)\s+maximum resident set size/.exec(out) ?? /Maximum resident set size \(kbytes\): (\d+)/.exec(out);
  if (m) {
    const mb = process.platform === "darwin" ? Number(m[1]) / 1048576 : Number(m[1]) / 1024;
    assert.ok(mb < 500, `peak ${Math.round(mb)} MB`);
  }
});
