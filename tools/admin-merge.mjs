// Folds the admin shell's static chunks into app.js, so the first load is one script request, not
// twelve (Lighthouse mobile on HTTP/1.1 runs 6 at a time: each wave costs a round trip, #229).
//   node tools/admin-merge.mjs <out dir> <esbuild metafile> <preload file>
// esbuild splits code shared by the shell and a lazy chunk into hashed chunks. Each chunk file stays
// where it is but becomes a shim that re-exports from app.js, so a lazy chunk imports the one copy of
// the shared code that app.js runs (module state is never duplicated). Lazy chunks stay separate.
// Not for the mock build: its top-level `await import(mock)` would wait on app.js, which waits on it.
import { build } from "./node_modules/esbuild/lib/main.js";
import fs from "node:fs";
import path from "node:path";

const [out, metaFile, preloadFile] = process.argv.slice(2).map((p) => path.resolve(p));
const outputs = JSON.parse(fs.readFileSync(metaFile, "utf8")).outputs;
const byAbs = new Map(Object.entries(outputs).map(([k, v]) => [path.resolve(k), v]));
const app = path.join(out, "app.js");
if (!byAbs.has(app)) throw new Error(`admin-merge: ${app} is not in the metafile`);

// The shell: app.js and every chunk it imports statically.
const shell = new Set();
const todo = [app];
while (todo.length) {
  const f = todo.pop();
  if (shell.has(f)) continue;
  shell.add(f);
  for (const i of byAbs.get(f).imports) if (i.kind === "import-statement") todo.push(path.resolve(i.path));
}
const chunks = [...shell].filter((f) => f !== app).sort();

// Named from the chunk's hashed file name, which esbuild derives from its content and its imports: the same name always
// means the same exports. A position in the sorted list would shift when an unrelated shell chunk came or went, and a
// lazy chunk keeps its file name (cached `immutable` for a year) while its text would change under it.
const alias = (file, name) => `c${path.basename(file, ".js").replace(/^chunk-/, "").replace(/[^A-Za-z0-9]/g, "")}_${name}`;
let stub = `import ${JSON.stringify(app)};\n`;
chunks.forEach((f) => {
  const names = byAbs.get(f).exports;
  if (names.length) stub += `export {${names.map((n) => `${n} as ${alias(f, n)}`).join(",")}} from ${JSON.stringify(f)};\n`;
});

const rel = (from, to) => {
  const r = path.relative(path.dirname(from), to).split(path.sep).join("/");
  return r.startsWith(".") ? r : `./${r}`;
};
const result = await build({
  stdin: { contents: stub, resolveDir: out, loader: "js" },
  bundle: true, minify: true, format: "esm", target: "es2022", charset: "utf8", legalComments: "none",
  write: false, outfile: app, logLevel: "warning",
  plugins: [{
    name: "shell-only",
    setup(b) {
      b.onResolve({ filter: /^\./ }, (a) => {
        const abs = path.resolve(a.resolveDir, a.path);
        if (shell.has(abs)) return { path: abs };
        // A lazy chunk: stays a separate file, named from where app.js now sits.
        return { path: rel(app, abs), external: true };
      });
    },
  }],
});
if (result.outputFiles.length !== 1) throw new Error("admin-merge: expected one output file");

for (const f of chunks) {
  const names = byAbs.get(f).exports;
  const from = rel(f, app);
  fs.writeFileSync(f, names.length ? `export{${names.map((n) => `${alias(f, n)} as ${n}`).join(",")}}from${JSON.stringify(from)};\n` : `import${JSON.stringify(from)};\n`);
}
fs.writeFileSync(app, result.outputFiles[0].contents);

// Lazy chunks read the shared code straight from app.js: through a shim they would first fetch it (a round
// trip on the editor's first paint, whose frame imports four of these chunks).
const index = new Set(chunks.map((f) => path.basename(f)));
const names = [...index].map((n) => n.replace(/[.]/g, "\\.")).join("|");
const named = new RegExp(`(import|export)\\{([^}]*)\\}from"\\./(${names})"`, "g");
const bare = new RegExp(`import"\\./(${names})"`, "g");
const left = new Set();
const lazy = [...byAbs.keys()].filter((f) => !shell.has(f) && fs.existsSync(f) && f.endsWith(".js"));
for (const f of lazy) {
  const to = rel(f, app);
  let src = fs.readFileSync(f, "utf8");
  src = src.replace(named, (_, kind, list, file) => {
    const items = list.split(",").map((it) => {
      const [n, local] = it.split(" as ");
      return `${alias(file, n)} as ${local ?? n}`;
    });
    return `${kind}{${items.join(",")}}from${JSON.stringify(to)}`;
  });
  src = src.replace(bare, () => `import${JSON.stringify(to)}`);
  for (const m of src.matchAll(new RegExp(`\\./(${names})`, "g"))) left.add(m[1]);
  fs.writeFileSync(f, src);
}
// A shim nobody names any more is deleted; one still named (a dynamic import, a namespace import) stays.
for (const f of chunks) if (!left.has(path.basename(f))) fs.rmSync(f);
if (left.size) console.log(`admin-merge: kept ${left.size} shim(s): ${[...left].join(", ")}`);
// Nothing else is needed before app.js runs, so the Worker's HTML preloads nothing.
fs.writeFileSync(preloadFile, "");
console.log(`admin-merge: ${chunks.length} shell chunks folded into app.js`);
