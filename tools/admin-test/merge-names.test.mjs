// tools/admin-merge.mjs rewrites lazy chunks but keeps their hashed file names, and those are cached `immutable`
// for a year. A lazy chunk's text must therefore be a function of its name: after an unrelated shell change, the same
// file name has to mean byte-identical content, or an old cached chunk meets a new app.js with other export names.
//
// Two real builds of a small project through esbuild splitting and the merge step, in temp dirs.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url).pathname;
const tmp = mkdtempSync(join(tmpdir(), "admin-merge-"));
after(() => rmSync(tmp, { recursive: true, force: true }));

// Shared code the shell and lazy screens both use; `extra` adds more of it (an unrelated shell change).
async function buildMerged(name, extra) {
  const dir = join(tmp, name);
  mkdirSync(join(dir, "src"), { recursive: true });
  const w = (f, s) => writeFileSync(join(dir, "src", f), s);
  w("a.js", "export const a = () => 'a1';\nexport const a2 = () => 'a2';");
  w("c.js", "export const c = () => 'c1';");
  w("lazy1.js", "import { a } from './a.js';\nexport default () => a();");
  w("lazy2.js", "import { a2 } from './a.js';\nimport { c } from './c.js';\nexport default () => a2() + c();");
  let main = "import { a, a2 } from './a.js';\nimport { c } from './c.js';\nconsole.log(a(), a2(), c());\nimport('./lazy1.js');\nimport('./lazy2.js');\n";
  extra.forEach((x, i) => {
    w(`x${i}.js`, `export const x${i} = () => '${x}';`);
    w(`lazyx${i}.js`, `import { x${i} } from './x${i}.js';\nexport default () => x${i}();`);
    main += `import { x${i} } from './x${i}.js';\nconsole.log(x${i}());\nimport('./lazyx${i}.js');\n`;
  });
  w("main.js", main);
  await build({
    absWorkingDir: dir, entryPoints: ["src/main.js"], bundle: true, splitting: true, format: "esm", minify: true, outdir: "out",
    entryNames: "app", chunkNames: "chunks/[name]-[hash]", metafile: true, write: true, logLevel: "silent",
  }).then((r) => writeFileSync(join(dir, "meta.json"), JSON.stringify(r.metafile)));
  execFileSync("node", [join(root, "tools/admin-merge.mjs"), "out", "meta.json", "preload"], { cwd: dir, stdio: "pipe" });
  const files = {};
  for (const f of readdirSync(join(dir, "out/chunks"))) files[f] = readFileSync(join(dir, "out/chunks", f), "utf8");
  return files;
}

test("a lazy chunk with the same file name has the same content after an unrelated shell change", async () => {
  const one = await buildMerged("one", []);
  const two = await buildMerged("two", ["x", "y", "z"]);
  const same = Object.keys(one).filter((f) => f in two && /^lazy[12]-/.test(f));
  assert.ok(same.length >= 1, "a lazy chunk kept its name across the two builds");
  for (const f of same) assert.equal(two[f], one[f], `${f}: same name, other content`);
  assert.ok(Object.values(one).some((s) => s.includes('from"../app.js"')), "the lazy chunks import from app.js");
});
