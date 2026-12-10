// Gives each page sheet of the admin (`OUT/css/<name>.css`, built by scripts/admin-build) a
// content hash in its name (`<name>-<hash>.css`) and prints `{name: hash}` as JSON, which the
// build embeds in the shell (`SHEET_HASHES`, web/admin/src/sheet.ts): a tab open across a deploy
// asks for the sheet its own code was built with, and the files can be cached for good.
// Used as `node tools/admin-sheets.mjs OUT/css`.
import { createHash } from "node:crypto";
import { readdirSync, readFileSync, renameSync } from "node:fs";
import { join } from "node:path";

const dir = process.argv[2];
const hashes = {};
for (const file of readdirSync(dir).sort()) {
  const m = /^(\w+)\.css$/.exec(file);
  if (!m) throw new Error(`${dir}/${file}: not a sheet`);
  const hash = createHash("sha256").update(readFileSync(join(dir, file))).digest("hex").slice(0, 8);
  renameSync(join(dir, file), join(dir, `${m[1]}-${hash}.css`));
  hashes[m[1]] = hash;
}
console.log(JSON.stringify(hashes));
